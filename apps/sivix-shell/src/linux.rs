//! The Linux desktop (Ubuntu + GNOME in WSL2), shown full screen through Remote Desktop,
//! and the one-click switch between it and Windows.
//!
//! Opening it needs nothing from the user: every launch starts xrdp inside Linux and
//! gives the Linux account a fresh random password saved for Remote Desktop, so there's
//! no sign-in box. It also gives xrdp a certificate made for "localhost" and saves its
//! fingerprint where Remote Desktop remembers trusted computers, so there's no
//! certificate warning. Remote Desktop is started with `/v:` rather than an
//! .rdp file, which Windows now warns about every time.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use sivix_core::log;
use sivix_platform::sys::{self, Hwnd};

const NO_WINDOW: u32 = 0x0800_0000;
const PORT: u16 = 3390;
/// Ubuntu 24.04 LTS: its GNOME still has an X11 session, which xrdp needs.
const DISTRO: &str = "Ubuntu-24.04";
const TITLE_KEY: &str = "localhost:3390";

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
        .join("SivixOS")
        .join("linux")
}

/// The GNOME desktop was installed by Sivix OS setup.
pub fn installed() -> bool {
    let d = dir();
    d.join("desktop").exists() || d.join("Linux Desktop.cmd").exists()
}

/// Remote Desktop titles its window after the host it connected to ("localhost"), with
/// no port, whatever the command line said.
fn is_linux_title(t: &str) -> bool {
    t.to_lowercase().starts_with("localhost")
}

/// The Remote Desktop window showing Linux, if it's open.
pub fn window() -> Option<Hwnd> {
    sys::list_app_windows().into_iter().find(|w| is_linux_win(&w.exe, &w.title)).map(|w| w.hwnd)
}

/// WSLg mode: GNOME runs nested inside Windows' own Linux GUI layer, which composites it
/// on the GPU, instead of being drawn by the CPU and sent through Remote Desktop.
static WSLG: AtomicBool = AtomicBool::new(false);

pub fn set_wslg(on: bool) {
    WSLG.store(on, Ordering::SeqCst);
}

pub fn wslg() -> bool {
    WSLG.load(Ordering::SeqCst)
}

/// WSLg puts "(Ubuntu-24.04)" after the Linux window's own title.
fn is_linux_win(exe: &str, title: &str) -> bool {
    let exe = exe.to_lowercase();
    if wslg() {
        exe.ends_with("msrdc.exe") && title.contains(&format!("({DISTRO})"))
    } else {
        exe.ends_with("mstsc.exe") && is_linux_title(title)
    }
}

/// Bring Linux to the front, starting it if needed. Returns true if it had to be started
/// (it takes a few seconds; `done` runs on the worker thread when it's up or has failed).
pub fn open(done: impl FnOnce(bool) + Send + 'static) -> bool {
    if let Some(h) = window() {
        sys::activate(h);
        done(true);
        return false;
    }
    let _ = std::thread::Builder::new()
        .name("sivix-linux-open".into())
        .spawn(move || done(start(true)));
    true
}

// ----------------------------------------------------------------------------------
// Pause / start (the Linux menu). Only `wsl --list --running`, which just reads state,
// is used to check on Linux, so looking never wakes the VM.
// ----------------------------------------------------------------------------------

static ERROR: Mutex<String> = Mutex::new(String::new());

pub fn set_error(e: &str) {
    if let Ok(mut g) = ERROR.lock() {
        *g = e.to_string();
    }
}

/// The last pause/start problem, as a short sentence (cleared when read).
pub fn take_error() -> String {
    ERROR.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
}

/// Runs wsl.exe hidden; its output is UTF-16. Err if WSL can't even be launched.
fn wsl(args: &[&str]) -> Result<(bool, String), String> {
    let out = Command::new("wsl.exe")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|_| "WSL isn't installed.".to_string())?;
    let b = &out.stdout;
    let text = if b.len() >= 2 && b[1] == 0 {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    Ok((out.status.success(), text.replace('\u{feff}', "")))
}

fn running_distros() -> Result<Vec<String>, String> {
    let (ok, text) = wsl(&["--list", "--running", "--quiet"])?;
    if !ok {
        return Err("WSL isn't available.".into());
    }
    Ok(text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// Is the Linux distro running right now? None if WSL can't be asked.
pub fn is_running() -> Option<bool> {
    match running_distros() {
        Ok(v) => Some(v.iter().any(|d| d.eq_ignore_ascii_case(DISTRO))),
        Err(e) => {
            set_error(&e);
            None
        }
    }
}

/// Stops Linux so its memory goes back to Windows: the distro is terminated, and the
/// whole WSL VM is shut down too when nothing else is running in it.
pub fn pause() -> Result<(), String> {
    // Close the Remote Desktop window first, so it doesn't complain about the dropped link.
    if let Some(h) = window() {
        let pid = sys::window_pid(h).to_string();
        let _ = Command::new("taskkill.exe").args(["/PID", &pid, "/F"]).creation_flags(NO_WINDOW).status();
    }
    let (ok, _) = wsl(&["--terminate", DISTRO])?;
    if !ok {
        return Err("Linux couldn't be paused.".into());
    }
    if running_distros().map(|v| v.is_empty()).unwrap_or(false) {
        let _ = wsl(&["--shutdown"]);
    }
    log::line("linux: paused");
    Ok(())
}

/// Boots Linux and its desktop in the background, without switching to it.
pub fn resume() -> Result<(), String> {
    take_error();
    if start(false) {
        Ok(())
    } else {
        let e = take_error();
        Err(if e.is_empty() { "Linux didn't start.".into() } else { e })
    }
}

/// Remote Desktop's own defaults file, which `mstsc /v:` reads without the warnings a
/// .rdp file gets: a LAN connection (no bandwidth probing), no connection bar, no
/// redirected printers/drives, and a session no bigger than 2560 wide that is scaled up
/// to the screen. Software-rendered GNOME is much quicker at that size than at 3440x1440.
fn tune_rdp() {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    let docs = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None)
            .ok()
            .and_then(|p| p.to_string().ok())
    };
    let Some(docs) = docs else { return };
    let path = PathBuf::from(docs).join("Default.rdp");
    let bytes = std::fs::read(&path).unwrap_or_default();
    let text = if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let (w, h) = screen_size(Some(2560));
    let (w, h) = (w.to_string(), h.to_string());
    let wanted: [(&str, &str); 20] = [
        ("screen mode id:i", "2"), ("use multimon:i", "0"), ("desktopwidth:i", &w), ("desktopheight:i", &h),
        ("smart sizing:i", "1"), ("session bpp:i", "32"), ("connection type:i", "6"),
        ("networkautodetect:i", "0"), ("bandwidthautodetect:i", "0"), ("displayconnectionbar:i", "0"),
        ("keyboardhook:i", "2"), ("autoreconnection enabled:i", "1"), ("videoplaybackmode:i", "1"),
        ("bitmapcachepersistenable:i", "1"), ("redirectprinters:i", "0"), ("redirectcomports:i", "0"),
        ("redirectsmartcards:i", "0"), ("redirectdrives:i", "0"), ("redirectposdevices:i", "0"),
        ("disable wallpaper:i", "1"),
    ];
    let (merged, changed) = merge_rdp(&text, &wanted);
    if !changed {
        return;
    }
    let mut out: Vec<u8> = vec![0xff, 0xfe];
    out.extend(merged.encode_utf16().flat_map(|u| u.to_le_bytes()));
    // Default.rdp is a hidden file: it has to be opened as it is, not re-created.
    let res = if path.exists() {
        std::fs::OpenOptions::new().write(true).truncate(true).open(&path).and_then(|mut f| f.write_all(&out))
    } else {
        std::fs::write(&path, &out)
    };
    match res {
        Ok(()) => log::line("linux: updated Default.rdp (LAN, no connection bar, scaled session)"),
        Err(e) => log::line(&format!("linux: couldn't update Default.rdp: {e}")),
    }
}

/// Sets `key:type:value` lines in an .rdp file's text, keeping every other line.
fn merge_rdp(text: &str, wanted: &[(&str, &str)]) -> (String, bool) {
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end_matches('\r').to_string()).filter(|l| !l.is_empty()).collect();
    let mut changed = false;
    for (key, val) in wanted {
        let want = format!("{key}:{val}");
        match lines.iter().position(|l| l.to_lowercase().starts_with(&format!("{}:", key.to_lowercase()))) {
            Some(i) if lines[i] == want => {}
            Some(i) => {
                lines[i] = want;
                changed = true;
            }
            None => {
                lines.push(want);
                changed = true;
            }
        }
    }
    (lines.join("\r\n") + "\r\n", changed)
}

/// While Linux is full screen, the computer is Linux's: the High performance power plan,
/// Remote Desktop at high CPU priority, and Linux's own processes first in line. Leaving
/// puts the power plan back and lets Windows have the CPU again.
pub fn boost(on: bool, renice: bool) {
    let _ = std::thread::Builder::new().name("sivix-linux-boost".into()).spawn(move || {
        let power = |args: &[&str]| {
            Command::new("powercfg.exe").args(args).creation_flags(NO_WINDOW).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        if on {
            if let Ok(mut prev) = PREV_PLAN.lock() {
                if prev.is_none() {
                    let cur = power(&["/getactivescheme"]).unwrap_or_default();
                    *prev = cur.split_whitespace().find(|t| t.len() == 36 && t.matches('-').count() == 4).map(str::to_string);
                }
            }
            power(&["/setactive", "SCHEME_MIN"]);
            if let Some(h) = window() {
                set_priority(sys::window_pid(h), true);
            }
        } else {
            if let Some(id) = PREV_PLAN.lock().ok().and_then(|mut p| p.take()) {
                power(&["/setactive", &id]);
            }
            if let Some(h) = window() {
                set_priority(sys::window_pid(h), false);
            }
        }
        // Only ever touch Linux if it is already up: this must never wake or restart it.
        if renice && is_running() == Some(true) {
            let n = if on { "-5" } else { "10" };
            let script = format!("renice -n {n} -u $(id -nu 1000) >/dev/null 2>&1");
            let _ = Command::new("wsl.exe").args(["-d", DISTRO, "-u", "root", "--", "bash", "-c", &script]).creation_flags(NO_WINDOW).status();
        }
    });
}

static PREV_PLAN: Mutex<Option<String>> = Mutex::new(None);

fn set_priority(pid: u32, high: bool) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, SetPriorityClass, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_SET_INFORMATION};
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) {
            let _ = SetPriorityClass(p, if high { HIGH_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
            let _ = CloseHandle(p);
        }
    }
}

/// `[wsl2] vmIdleTimeout` and `[experimental] autoMemoryReclaim=gradual` in .wslconfig,
/// merged into whatever is there. Takes effect the next time the WSL VM starts.
fn tune_wslconfig(wslg: bool) {
    let path = PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".wslconfig");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (merged, changed) = merge_wslconfig(&text, &[("wsl2", "vmIdleTimeout", "10000"), ("experimental", "autoMemoryReclaim", "gradual"),
        // WSLg is Windows' own Linux GUI layer: needed for the nested desktop, dead weight without it.
        ("wsl2", "guiApplications", if wslg { "true" } else { "false" })]);
    if changed {
        match std::fs::write(&path, merged) {
            Ok(()) => {
                log::line("linux: updated .wslconfig; restarting the Linux machine so it takes effect");
                // .wslconfig is only read when the machine starts.
                let _ = wsl(&["--shutdown"]);
            }
            Err(e) => log::line(&format!("linux: couldn't update .wslconfig: {e}")),
        }
    }
}

/// Sets `key=value` in `[section]`, keeping every other line, section and comment.
fn merge_wslconfig(text: &str, wanted: &[(&str, &str, &str)]) -> (String, bool) {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut changed = false;
    for (sec, key, val) in wanted {
        let header = |l: &str| l.trim().strip_prefix('[').and_then(|r| r.strip_suffix(']')).map(|n| n.trim().to_lowercase());
        let start = lines.iter().position(|l| header(l).as_deref() == Some(*sec));
        let Some(start) = start else {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{sec}]"));
            lines.push(format!("{key}={val}"));
            changed = true;
            continue;
        };
        let end = lines[start + 1..].iter().position(|l| header(l).is_some()).map_or(lines.len(), |i| start + 1 + i);
        let found = (start + 1..end).find(|&i| {
            lines[i].split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        });
        match found {
            Some(i) => {
                let cur = lines[i].split_once('=').map(|(_, v)| v.trim().to_string()).unwrap_or_default();
                if !cur.eq_ignore_ascii_case(val) {
                    lines[i] = format!("{key}={val}");
                    changed = true;
                }
            }
            None => {
                lines.insert(start + 1, format!("{key}={val}"));
                changed = true;
            }
        }
    }
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    (out, changed)
}

/// Back to Windows: Linux keeps running, minimized.
pub fn hide() {
    if let Some(h) = window() {
        sys::minimize(h);
    }
}

/// Ask the shell to open Linux as soon as it is next up (used when the mode changes).
pub fn open_next() {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("open-next"), "now");
}

/// Once per Windows sign-in: true the first time it's asked after a restart or sign-in.
/// (Also marks this sign-in as done.)
pub fn first_open_this_session() -> bool {
    // Setup just finished installing Linux: open it as soon as the shell is up.
    if std::fs::remove_file(dir().join("open-next")).is_ok() {
        let _ = std::fs::write(dir().join("opened-session"), session_id());
        return true;
    }
    let id = session_id();
    let marker = dir().join("opened-session");
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(id.as_str()) {
        return false;
    }
    let _ = std::fs::write(&marker, id);
    true
}

pub const SESSION_ENV: &str = "SIVIX_SIGNIN_ID";

fn session_id() -> String {
    if let Ok(id) = std::env::var(SESSION_ENV) {
        return id;
    }
    use windows::Win32::System::SystemInformation::GetTickCount64;
    let up = unsafe { GetTickCount64() } / 1000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Boot time, rounded so a few seconds of clock drift don't change it.
    format!("{}", (now - up) / 60)
}

fn password() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    const CHARS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut out = String::new();
    while out.len() < 24 {
        let mut h = RandomState::new().build_hasher();
        h.write_usize(out.len());
        let mut v = h.finish();
        for _ in 0..8 {
            out.push(CHARS[(v % CHARS.len() as u64) as usize] as char);
            v /= CHARS.len() as u64;
        }
    }
    out.truncate(24);
    out
}

/// WSL shuts its virtual machine down a few seconds after the last `wsl.exe` process
/// ends, taking xrdp and the whole desktop session with it. One quiet `wsl.exe` that
/// just sleeps keeps it up; a lock makes a second copy exit at once.
fn keep_alive() {
    let _ = Command::new("wsl.exe")
        .args(["-d", DISTRO, "-u", "root", "--", "bash", "-c", "exec 9>/run/sivix-keepalive.lock; flock -n 9 || exit 0; exec sleep infinity"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn();
}

/// Starts xrdp in Linux, saves the credentials, opens Remote Desktop. With `show` false
/// the window is minimized as soon as it exists, so Linux boots without taking over.
fn start(show: bool) -> bool {
    if wslg() {
        if start_wslg(show) {
            return true;
        }
        // Nesting GNOME inside WSLg doesn't work on this GNOME: its compositor asks the
        // X server for a graphics device that WSLg doesn't hand out. Rather than leave
        // Linux unopenable, the session falls back to the desktop that does work.
        log::line("linux: wslg didn't start the desktop; falling back to remote desktop");
        set_wslg(false);
        let mut cfg = sivix_core::config::Config::load();
        if cfg.linux_wslg {
            cfg.linux_wslg = false;
            cfg.save();
        }
        tune_wslconfig(false);
        let ok = start_rdp(show);
        if ok {
            set_error("");
        }
        return ok;
    }
    start_rdp(show)
}

/// The GNOME desktop as a nested session inside WSLg: Windows composites it on the GPU,
/// so there are no frames to encode and send. The window is made borderless full screen
/// here, because WSLg's own windows have no full-screen button.
fn start_wslg(show: bool) -> bool {
    tune_wslconfig(true);
    keep_alive();
    let setup = r#"U=$(awk -F: '$3>=1000 && $3<60000 {print $1; exit}' /etc/passwd)
[ -n "$U" ] || { echo FAIL=no-linux-user; exit 0; }
command -v gnome-session >/dev/null || { echo FAIL=no-gnome; exit 0; }
systemctl mask gdm3 gdm >/dev/null 2>&1
# WSLg keeps its X and Wayland sockets in /mnt/wslg; GNOME looks for them in /tmp.
cat > /etc/systemd/system/wslg-fix.service <<'UNIT'
[Unit]
Description=Sivix OS: point /tmp/.X11-unix at WSLg's socket
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=-/usr/bin/umount /tmp/.X11-unix
ExecStart=-/usr/bin/rm -rf /tmp/.X11-unix
ExecStart=/usr/bin/mkdir -p /tmp/.X11-unix
ExecStart=/usr/bin/chmod 1777 /tmp/.X11-unix
ExecStart=-/usr/bin/ln -s /mnt/wslg/.X11-unix/X0 /tmp/.X11-unix/X0
ExecStart=-/usr/bin/chmod 0777 /mnt/wslg/runtime-dir
ExecStart=-/usr/bin/chmod 0666 /mnt/wslg/runtime-dir/wayland-0.lock
[Install]
WantedBy=multi-user.target
UNIT
# GNOME Shell has to run nested in WSLg's compositor, not take over a display.
mkdir -p /etc/systemd/user/org.gnome.Shell@wayland.service.d
printf '[Service]
ExecStart=
ExecStart=/usr/bin/gnome-shell --nested
' > /etc/systemd/user/org.gnome.Shell@wayland.service.d/override.conf
systemctl daemon-reload >/dev/null 2>&1
systemctl enable --now wslg-fix.service >/dev/null 2>&1
# A runtime directory of the user's own: WSLg's is world-writable, which D-Bus refuses.
install -d -o "$U" -g "$U" -m 700 /run/user/$(id -u "$U")
ln -sf /mnt/wslg/runtime-dir/wayland-0 /run/user/$(id -u "$U")/wayland-0
[ -S /mnt/wslg/runtime-dir/wayland-0 ] || echo WARN=no-wslg
ls -la /mnt/wslg 2>&1 | head -20
pgrep -u "$U" -f gnome-shell >/dev/null && echo RUNNING=1
echo USER=$U
echo READY
"#;
    let (text, _) = run_root(setup);
    let field = |k: &str| text.lines().find_map(|l| l.trim().strip_prefix(k).map(|v| v.trim().to_string()));
    if !text.lines().any(|l| l.trim() == "READY") {
        let why = field("FAIL=").unwrap_or_else(|| "no answer from Linux".into());
        log::line(&format!("linux (wslg): couldn't prepare the session ({why})"));
        set_error("Linux didn't start. See linux-launch.log.");
        return false;
    }
    if text.contains("WARN=no-wslg") {
        log::line("linux (wslg): WSLg's Wayland socket is missing; is WSL up to date?");
        set_error("WSLg isn't available in this WSL.");
        return false;
    }
    let user = field("USER=").unwrap_or_default();
    // The nested desktop's size is fixed when it starts, and the WSLg window follows it,
    // so it is made the size of the screen it will cover.
    let (w, h) = screen_size(None);
    // `wsl -u` gives a bare shell with none of WSLg's own variables, so the session is
    // told where WSLg's sockets are. GNOME's nested mode runs on WSLg's X server, which
    // hands out the GPU through /usr/lib/wsl/lib: without that path Mesa can't open the
    // device and the session dies. GNOME Shell runs nested
    // in it; the full gnome-session wants a systemd login session, which this isn't.
    let cmd = format!(
        "exec env XDG_RUNTIME_DIR=/run/user/1000 DISPLAY=:0 WAYLAND_DISPLAY=/mnt/wslg/runtime-dir/wayland-0 DESKTOP_SESSION=ubuntu GNOME_SHELL_SESSION_MODE=ubuntu XDG_CURRENT_DESKTOP=ubuntu:GNOME XDG_SESSION_TYPE=wayland XDG_DATA_DIRS=/usr/share/ubuntu:/usr/local/share:/usr/share:/var/lib/snapd/desktop MUTTER_DEBUG_DUMMY_MODE_SPECS={w}x{h} LD_LIBRARY_PATH=/usr/lib/wsl/lib GALLIUM_DRIVER=d3d12 LIBGL_ALWAYS_SOFTWARE=0 dbus-run-session -- gnome-shell --nested --wayland > /tmp/sivix-wslg.log 2>&1"
    );
    let spawned = Command::new("wsl.exe")
        .args(["-d", DISTRO, "-u", &user, "--", "bash", "-lc", &cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn()
        .is_ok();
    if !spawned {
        set_error("Linux didn't start.");
        return false;
    }
    // GNOME takes a few seconds; its window appears when the desktop is actually there.
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if let Some(h) = window() {
            fullscreen(h);
            if show {
                sys::activate(h);
            } else {
                sys::minimize(h);
            }
            // The nested desktop can put its window up and then die seconds later, so it
            // only counts as open once it is still there.
            for _ in 0..12 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if window().is_none() {
                    log::line("linux (wslg): the desktop closed itself right after opening");
                    set_error("Linux didn't stay open.");
                    return false;
                }
            }
            log::line("linux (wslg): desktop opened");
            return true;
        }
    }
    let (why, _) = run_root("tail -n 25 /tmp/sivix-wslg.log 2>&1\necho READY\n");
    let why: Vec<&str> = why.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "READY").collect();
    log::line(&format!("linux (wslg): the desktop window never appeared. Linux said: {}", why.join(" | ")));
    set_error("Linux didn't finish starting.");
    false
}

/// Fills the screen it is on: no title bar, no border, no Windows behind it.
fn fullscreen(h: Hwnd) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOZORDER, SWP_SHOWWINDOW, WS_CAPTION, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE,
        WS_EX_WINDOWEDGE, WS_THICKFRAME,
    };
    let Some(mon) = monitor_of(h) else { return };
    let wh = sys::hwnd(h);
    unsafe {
        let style = GetWindowLongPtrW(wh, GWL_STYLE) as u32 & !(WS_CAPTION.0 | WS_THICKFRAME.0);
        SetWindowLongPtrW(wh, GWL_STYLE, style as isize);
        let ex = GetWindowLongPtrW(wh, GWL_EXSTYLE) as u32
            & !(WS_EX_DLGMODALFRAME.0 | WS_EX_WINDOWEDGE.0 | WS_EX_CLIENTEDGE.0 | WS_EX_STATICEDGE.0);
        SetWindowLongPtrW(wh, GWL_EXSTYLE, ex as isize);
        let _ = SetWindowPos(
            wh,
            Some(HWND(std::ptr::null_mut())),
            mon[0],
            mon[1],
            mon[2] - mon[0],
            mon[3] - mon[1],
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_SHOWWINDOW,
        );
    }
}

fn monitor_of(h: Hwnd) -> Option<[i32; 4]> {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let hm = unsafe { MonitorFromWindow(sys::hwnd(h), MONITOR_DEFAULTTONEAREST).0 as isize };
    let all = sivix_platform::monitors::all();
    all.iter()
        .find(|m| m.handle == hm)
        .or_else(|| all.iter().find(|m| m.primary))
        .map(|m| m.rect)
}

/// The screen Linux will cover, in pixels, optionally capped to `max` wide.
fn screen_size(max: Option<i32>) -> (i32, i32) {
    let Some(m) = sivix_platform::monitors::all().into_iter().find(|m| m.primary) else {
        return (1920, 1080);
    };
    let (mw, mh) = (m.width().max(1), m.height().max(1));
    let w = max.map_or(mw, |c| mw.min(c));
    (w, (w as i64 * mh as i64 / mw as i64) as i32 & !1)
}

/// Runs a script as root in Linux, hidden, and returns (stdout, stderr).
fn run_root(script: &str) -> (String, String) {
    let out = Command::new("wsl.exe")
        .args(["-d", DISTRO, "-u", "root", "--", "bash", "-s"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()
        .and_then(|mut c| {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(script.as_bytes());
            }
            c.wait_with_output()
        });
    let (text, err) = match out {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).replace('\0', ""),
            String::from_utf8_lossy(&o.stderr).replace('\0', ""),
        ),
        Err(e) => (String::new(), format!("couldn't run wsl.exe: {e}")),
    };
    let _ = std::fs::write(dir().with_file_name("linux-launch.log"), format!("{text}\n{err}"));
    (text, err)
}

/// GNOME through Remote Desktop: xrdp draws the desktop and sends it as a video.
fn start_rdp(show: bool) -> bool {
    tune_wslconfig(false);
    tune_rdp();
    keep_alive();
    let pw = password();
    let script = format!(
        r#"U=$(awk -F: '$3>=1000 && $3<60000 {{print $1; exit}}' /etc/passwd)
[ -n "$U" ] || {{ echo FAIL=no-linux-user; exit 0; }}
usermod -p "$(openssl passwd -6 '{pw}')" "$U" || echo WARN=password
command -v xrdp >/dev/null || {{ echo FAIL=xrdp-not-installed; exit 0; }}
grep -q '^port={PORT}' /etc/xrdp/xrdp.ini || sed -i 's/^port=3389/port={PORT}/' /etc/xrdp/xrdp.ini
H=$(getent passwd "$U" | cut -d: -f6)
cat > "$H/.xsession" <<'XS'
export GNOME_SHELL_SESSION_MODE=ubuntu
export XDG_CURRENT_DESKTOP=ubuntu:GNOME
export XDG_SESSION_TYPE=x11
export XAUTHORITY="$HOME/.Xauthority"
for i in $(seq 1 60); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.25; done
# GNOME itself is drawn by the CPU: its compositor needs a graphics device that this X
# server can't hand out. Apps can still use the real GPU with the sivix-gpu command.
export GALLIUM_DRIVER=llvmpipe
export LIBGL_ALWAYS_SOFTWARE=1
# Which renderer the session actually got, for Sivix OS to report.
command -v glxinfo >/dev/null 2>&1 && glxinfo -B > "$HOME/.sivix-gl.log" 2>&1
gsettings set org.gnome.desktop.interface enable-animations false >/dev/null 2>&1
exec /usr/bin/gnome-session --session=ubuntu
XS
chown "$U:$U" "$H/.xsession"
# GNOME's start-up check can't see the display this early, which leaves a black screen.
F=/usr/libexec/gnome-session-check-accelerated
if [ -f $F ] && [ ! -f $F.real ]; then
  dpkg-divert --local --rename --divert $F.real --add $F >/dev/null 2>&1
  printf '#!/bin/sh\nexit 0\n' > $F; chmod 755 $F
fi
systemctl mask gdm3 >/dev/null 2>&1
# "sivix-gpu <app>" runs an app on the real GPU: Windows exposes it through a DirectX 12
# bridge whose libraries live in /usr/lib/wsl/lib, which Mesa's d3d12 driver uses.
cat > /usr/local/bin/sivix-gpu <<'GPU'
#!/bin/sh
if [ -n "$LD_LIBRARY_PATH" ]; then
  LD_LIBRARY_PATH="/usr/lib/wsl/lib:$LD_LIBRARY_PATH"
else
  LD_LIBRARY_PATH=/usr/lib/wsl/lib
fi
export LD_LIBRARY_PATH
export GALLIUM_DRIVER=d3d12
export LIBGL_ALWAYS_SOFTWARE=0
exec "$@"
GPU
chmod 755 /usr/local/bin/sivix-gpu
# The file indexer chews CPU in the background for nothing here.
systemctl --global mask tracker-miner-fs-3.service tracker-extract-3.service >/dev/null 2>&1
# No "software updater" pop-ups on a desktop that's meant to just open.
mkdir -p /etc/xdg/autostart
for A in update-notifier gnome-software-service; do
  F=/etc/xdg/autostart/$A.desktop
  if [ -f $F ] && ! grep -q '^Hidden=true' $F; then echo 'Hidden=true' >> $F; fi
done
# GNOME over Remote Desktop otherwise asks for a password to set up colour profiles.
mkdir -p /etc/polkit-1/rules.d
cat > /etc/polkit-1/rules.d/45-sivix-remote-desktop.rules <<'RULE'
polkit.addRule(function(action, subject) {{
  if (action.id.indexOf("org.freedesktop.color-manager.") == 0 || action.id == "org.freedesktop.packagekit.system-sources-refresh") {{ return polkit.Result.YES; }}
}});
RULE
timeout 25 systemctl is-system-running --wait >/dev/null 2>&1
# A certificate made for "localhost", so Remote Desktop's name check passes; its
# fingerprint is saved on the Windows side below so there is no trust warning either.
C=/etc/xrdp/sivix-cert.pem; K=/etc/xrdp/sivix-key.pem; CHANGED=0
if [ ! -s "$C" ] || ! openssl x509 -in "$C" -noout -checkend 2592000 >/dev/null 2>&1; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=localhost/O=Sivix OS Linux" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -addext "basicConstraints=critical,CA:FALSE" -addext "keyUsage=critical,digitalSignature,keyEncipherment" -addext "extendedKeyUsage=serverAuth" -keyout "$K" -out "$C" >/dev/null 2>&1 || echo WARN=openssl
  CHANGED=1
fi
chown root:xrdp "$K"; chmod 640 "$K"; chmod 644 "$C"
grep -q "^certificate=$C" /etc/xrdp/xrdp.ini || {{ sed -i "s|^certificate=.*|certificate=$C|; s|^key_file=.*|key_file=$K|" /etc/xrdp/xrdp.ini; CHANGED=1; }}
[ "$CHANGED" = 1 ] && systemctl restart xrdp 2>/dev/null
systemctl start xrdp-sesman xrdp
for i in $(seq 1 60); do ss -ltn | grep -q ':{PORT} ' && break; sleep 0.5; done
if ! ss -ltn | grep -q ':{PORT} '; then
  echo FAIL=xrdp-not-listening
  systemctl status xrdp xrdp-sesman --no-pager
  journalctl -u xrdp -u xrdp-sesman -n 40 --no-pager
  exit 0
fi
echo USER=$U
# What drew the last session: the real GPU through d3d12, or llvmpipe (the CPU).
echo GL=$(sed -n 's/^OpenGL renderer string: //p' "$H/.sivix-gl.log" 2>/dev/null | head -1)
echo CERT=$(openssl x509 -in "$C" -noout -fingerprint -sha1 2>/dev/null | sed 's/.*=//; s/://g')
echo READY
"#
    );
    let out = Command::new("wsl.exe")
        .args(["-d", DISTRO, "-u", "root", "--", "bash", "-s"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()
        .and_then(|mut c| {
            if let Some(mut i) = c.stdin.take() {
                let _ = i.write_all(script.as_bytes());
            }
            c.wait_with_output()
        });
    let (text, err) = match out {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).replace('\0', ""),
            String::from_utf8_lossy(&o.stderr).replace('\0', ""),
        ),
        Err(e) => (String::new(), format!("couldn't run wsl.exe: {e}")),
    };
    let report = dir().with_file_name("linux-launch.log");
    let _ = std::fs::write(&report, format!("{text}\n{err}"));
    let field = |k: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(k).map(|v| v.trim().to_string()))
    };
    if !text.lines().any(|l| l.trim() == "READY") {
        log::line(&format!(
            "linux: couldn't start the desktop ({}); see linux-launch.log",
            field("FAIL=").unwrap_or_else(|| "no answer from Linux".into())
        ));
        set_error("Linux didn't start. See linux-launch.log.");
        if show {
            sys::message(
                "Linux didn't start",
                "Sivix OS couldn't start the Linux desktop. The details are in %LOCALAPPDATA%\\SivixOS\\linux-launch.log.",
            );
        }
        return false;
    }
    let user = field("USER=").unwrap_or_default();
    if let Some(gl) = field("GL=").filter(|g| !g.is_empty()) {
        log::line(&format!("linux: last session drawn by {gl}"));
    }
    let run = |exe: &str, args: &[&str]| {
        let _ = Command::new(exe).args(args).creation_flags(NO_WINDOW).status();
    };
    // Saved credentials: Remote Desktop signs in without asking.
    run("cmdkey.exe", &["/generic:TERMSRV/localhost", &format!("/user:{user}"), &format!("/pass:{pw}")]);
    let started = Command::new("mstsc.exe")
        .args([format!("/v:{TITLE_KEY}"), "/f".to_string()])
        .spawn()
        .is_ok();
    log::line(&format!("linux: desktop {}", if started { "opened" } else { "failed to open Remote Desktop" }));
    if started {
        // Remote Desktop doesn't always take the foreground when it connects: make sure
        // the Linux desktop is what the person sees, as soon as its window exists.
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if let Some(h) = window() {
                if show {
                    sys::activate(h);
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    sys::activate(h);
                } else {
                    sys::minimize(h);
                }
                break;
            }
        }
    }
    started
}

/// Hides Remote Desktop's own connection bar (it slides down from the top when the
/// pointer touches the edge), so Linux looks like the whole computer.
pub fn hide_connection_bar() {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible, ShowWindow, SW_HIDE};
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> BOOL {
        let mut buf = [0u16; 8];
        let n = GetWindowTextW(h, &mut buf);
        if n == 4 && String::from_utf16_lossy(&buf[..4]) == "BBar" && IsWindowVisible(h).as_bool()
            && sys::process_exe(sys::window_pid(sys::raw(h))).to_lowercase().ends_with("mstsc.exe")
        {
            let _ = ShowWindow(h, SW_HIDE);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(0));
    }
}

/// Which monitor the Linux window is on (its HMONITOR as an integer).
pub fn monitor() -> Option<isize> {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let h = window()?;
    Some(unsafe { MonitorFromWindow(sys::hwnd(h), MONITOR_DEFAULTTONEAREST).0 as isize })
}

/// Black screens over every other monitor while Linux is full screen, so no Windows
/// shows anywhere.
#[allow(dead_code)] // held only to keep the windows alive
pub struct Cover(Vec<(Surface, Layer)>);

impl Cover {
    pub fn new(gpu: &Gpu, mons: &[MonitorInfo], skip: Option<isize>) -> Self {
        let mut v = Vec::new();
        for m in mons.iter().filter(|m| Some(m.handle) != skip) {
            let Ok(surf) = Surface::create(gpu, "Sivix OS Linux Cover", Kind::NoActivate, m.rect, m.scale) else { continue };
            let mut layer = child(gpu, &surf.target.root);
            let (w, h) = ((m.rect[2] - m.rect[0]) as f32 / m.scale, (m.rect[3] - m.rect[1]) as f32 / m.scale);
            let _ = layer.draw(gpu, surf.w() as u32, surf.h() as u32, m.scale, |p| p.fill_rect(0.0, 0.0, w, h, Color::BLACK));
            surf.show(false);
            v.push((surf, layer));
        }
        Cover(v)
    }
}

/// Is `h` the Linux desktop window? Cheap enough for the 700 ms foreground poll.
pub fn is_linux_window(h: Hwnd) -> bool {
    h != 0 && is_linux_win(&sys::process_exe(sys::window_pid(h)), &sys::window_title(h))
}

// ----------------------------------------------------------------------------------
// The switch button: floats over the Linux desktop (bottom-right) so one click goes
// back to Windows, and says "Starting Linux…" while Linux boots.
// ----------------------------------------------------------------------------------

use sivix_compositor::{Align, Gpu, Layer, Weight};
use sivix_platform::monitors::MonitorInfo;
use sivix_theme::Color;

use crate::ui::child;
use crate::win::{Kind, Surface};

const PW: f32 = 206.0;
const PH: f32 = 44.0;
const MARGIN: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PillMode {
    Hidden,
    Starting,
    ToWindows,
}

pub struct Pill {
    pub surf: Surface,
    content: Layer,
    pub mode: PillMode,
    pub since: f64,
    hover: bool,
}

impl Pill {
    pub fn new(gpu: &Gpu, mon: &MonitorInfo) -> windows::core::Result<Self> {
        let s = mon.scale;
        let (w, h) = ((PW * s) as i32, (PH * s) as i32);
        let x = mon.rect[2] - w - (MARGIN * s) as i32;
        let y = mon.rect[3] - h - (MARGIN * s) as i32;
        let surf = Surface::create(gpu, "Sivix OS Linux Switch", Kind::NoActivate, [x, y, x + w, y + h], s)?;
        let content = child(gpu, &surf.target.root);
        Ok(Self { surf, content, mode: PillMode::Hidden, since: 0.0, hover: false })
    }

    fn draw(&mut self, gpu: &Gpu) {
        let s = self.surf.scale;
        let (text, icon) = match self.mode {
            PillMode::Starting => ("Starting Linux…", "computer"),
            _ => ("Switch to Windows", "go-previous"),
        };
        let bg = if self.hover { Color::hex(0x3a3a3a).with_alpha(0.96) } else { Color::hex(0x242424).with_alpha(0.92) };
        let _ = self.content.draw(gpu, self.surf.w() as u32, self.surf.h() as u32, s, |p| {
            p.fill_rrect(0.0, 0.0, PW, PH, PH / 2.0, bg);
            p.stroke_rrect(0.5, 0.5, PW - 1.0, PH - 1.0, PH / 2.0 - 0.5, Color::WHITE.with_alpha(0.14), 1.0);
            p.icon(icon, 16.0, (PH - 16.0) / 2.0, 16.0, Color::WHITE);
            p.text(text, 40.0, 0.0, PW - 52.0, PH, 14.0, Weight::Bold, Align::Leading, Color::WHITE);
        });
    }

    /// Show/hide and redraw for `mode`. Re-asserts topmost while shown, because the
    /// full-screen Remote Desktop window raises itself.
    pub fn set(&mut self, gpu: &Gpu, mode: PillMode, now: f64) {
        if mode != self.mode {
            self.mode = mode;
            self.since = now;
            self.hover = false;
            if mode != PillMode::Hidden {
                self.draw(gpu);
            }
        }
        if mode == PillMode::Hidden {
            if self.surf.visible() {
                self.surf.hide();
            }
        } else {
            self.surf.show(false);
        }
    }

    pub fn set_hover(&mut self, gpu: &Gpu, on: bool) {
        if on != self.hover && self.mode != PillMode::Hidden {
            self.hover = on;
            if on {
                self.surf.track_leave();
            }
            self.draw(gpu);
        }
    }
}
