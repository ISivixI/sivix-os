# Sivix OS: Linux alongside Windows (WSL2). Started hidden by Sivix OS setup, which shows
# progress from the status file ("state|percent|message").
param([string]$Mode = 'full', [string]$Status, [string]$Exe, [switch]$Elevated)
$ErrorActionPreference = 'Continue'
$last = -1
function Set-Status([string]$state, [int]$pct, [string]$msg) {
  if ($state -eq 'run' -and $pct -eq $script:last) { return }
  $script:last = $pct
  $tmp = "$Status.tmp"
  "$state|$pct|$msg" | Set-Content -Encoding ASCII $tmp
  Move-Item -Force $tmp $Status
}
if (-not $Elevated) {
  try {
    Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -ErrorAction Stop -ArgumentList @(
      '-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Hidden', '-File', "`"$PSCommandPath`"",
      '-Mode', $Mode, '-Status', "`"$Status`"", '-Exe', "`"$Exe`"", '-Elevated')
  } catch {
    Set-Status 'error' 0 'The administrator prompt was declined, so Linux was not installed.'
  }
  exit
}
$log = Join-Path (Split-Path $Status) 'linux-setup.log'
Start-Transcript -Path $log -Force | Out-Null
Remove-Item (Join-Path (Split-Path $Status) 'linux-steps.log') -Force -ErrorAction SilentlyContinue
$steps = Join-Path (Split-Path $Status) 'linux-steps.log'
function Log([string]$m) { Add-Content -Path $steps -Value ("[{0}] {1}" -f (Get-Date -Format 'HH:mm:ss'), $m) }
function Clean($t) { (($t | Out-String) -replace "`0", '').Trim() }
# Ubuntu 24.04 LTS: its GNOME still has an X11 session, which xrdp needs. (Ubuntu 26.04's
# GNOME 50 is Wayland-only, so GNOME can't start through xrdp there.)
$Distro = 'Ubuntu-24.04'
function Has-Ubuntu { (Clean (wsl -l -q 2>$null)) -match [regex]::Escape($Distro) }
function Fail([string]$msg) {
  Log "ERROR: $msg"
  Set-Status 'error' $script:last $msg
  Stop-Transcript | Out-Null
  exit
}
# Windows says a restart is waiting (an update or the WSL features just turned on).
function Restart-Pending {
  $keys = @(
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending',
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired')
  foreach ($k in $keys) { if (Test-Path $k) { Log "restart flag set: $k"; return $true } }
  $false
}
# Starts Ubuntu once, as root. Returns $true when Linux answers.
function Linux-Works {
  for ($i = 0; $i -lt 3; $i++) {
    $o = Clean (wsl -d $Distro -u root -- echo sivix-ok 2>&1)
    Log "probe $($i + 1): exit $LASTEXITCODE, output: $o"
    if ($LASTEXITCODE -eq 0 -and $o -match 'sivix-ok') { return $true }
    Start-Sleep -Seconds 4
  }
  $false
}
function Need-Restart {
  # A restart that was already done once and didn't help is a real error, not a loop.
  if (Test-Path $marker) {
    Remove-Item $marker -Force -ErrorAction SilentlyContinue
    Fail 'Linux still would not start after a restart. See linux-steps.log for details.'
  }
  Set-Content $marker 'restarted'
  Log 'Windows needs a restart before Linux can start.'
  Set-Status 'restart' $script:last 'Windows needs a restart to finish turning on Linux. Restart to finish.'
  Stop-Transcript | Out-Null
  exit
}
$marker = Join-Path (Split-Path $Status) 'linux-restart-requested.txt'

Log "Mode $Mode, user $env:USERNAME"
Set-Status 'run' 3 'Getting the Windows Subsystem for Linux'
Log ('wsl --update: ' + (Clean (wsl --update 2>&1)) + " (exit $LASTEXITCODE)")
Log ('wsl --set-default-version 2: ' + (Clean (wsl --set-default-version 2 2>&1)) + " (exit $LASTEXITCODE)")
$installExit = 0
if (-not (Has-Ubuntu)) {
  Set-Status 'run' 12 'Downloading Ubuntu'
  Log ('wsl --install: ' + (Clean (wsl --install -d $Distro --no-launch 2>&1)))
  $installExit = $LASTEXITCODE
  Log "wsl --install exit $installExit"
  if (-not (Has-Ubuntu)) {
    $exe = Get-Command ubuntu2404.exe -ErrorAction SilentlyContinue
    if ($exe) { Log ('ubuntu2404.exe install: ' + (Clean (& $exe.Source install --root 2>&1))) }
  }
  if (-not (Has-Ubuntu)) { Need-Restart }
}
if ($installExit -eq 3010 -or (Restart-Pending)) {
  # Windows wants a restart; only trust Linux if it can actually start.
  if (-not (Linux-Works)) { Need-Restart }
} elseif (-not (Linux-Works)) {
  Need-Restart
}
Remove-Item $marker -Force -ErrorAction SilentlyContinue

Set-Status 'run' 30 'Setting up your Linux account'
$name = ($env:USERNAME.ToLower() -replace '[^a-z0-9_-]', '')
if ($name -notmatch '^[a-z]') { $name = 'user' + $name }
$pw = -join ((48..57) + (65..90) + (97..122) | Get-Random -Count 20 | ForEach-Object { [char]$_ })
$acct = @"
set -e
U=`$(awk -F: '`$3>=1000 && `$3<60000 {print `$1; exit}' /etc/passwd)
NEW=0
if [ -z "`$U" ]; then U=$name; useradd -m -s /bin/bash -G sudo `$U; echo "`$U:$pw" | chpasswd; NEW=1; fi
echo "`$U ALL=(ALL) NOPASSWD:ALL" > /etc/sudoers.d/90-sivix
chmod 440 /etc/sudoers.d/90-sivix
printf '[boot]\nsystemd=true\n[user]\ndefault=%s\n' `$U > /etc/wsl.conf
echo "`$U `$NEW"
"@ -replace "`r", ''
$raw = $acct | wsl -d $Distro -u root bash -s 2>&1
Log ("account step exit $LASTEXITCODE, output: " + (Clean $raw))
$out = (Clean $raw) -split "`n" | Select-Object -Last 1
if ($LASTEXITCODE -ne 0 -or "$out".Trim() -notmatch '^[a-z_][a-z0-9_-]*\s[01]$') {
  Fail 'Linux was installed, but its account could not be set up. See linux-steps.log.'
}
$user, $isNew = "$out".Trim() -split ' '

if ($Mode -eq 'full') {
  Set-Status 'run' 36 'Updating Linux'
  $inner = @'
export DEBIAN_FRONTEND=noninteractive
apt-get update -q || { echo SIVIX_FAIL=update; exit 0; }
apt-get install -y -o APT::Status-Fd=1 ubuntu-desktop-minimal xrdp dbus-x11 mesa-utils || { echo SIVIX_FAIL=install; exit 0; }
sed -i 's/port=3389/port=3390/' /etc/xrdp/xrdp.ini
adduser xrdp ssl-cert || true
dpkg -s ubuntu-desktop-minimal xrdp >/dev/null 2>&1 && echo SIVIX_OK || echo SIVIX_FAIL=verify
'@ -replace "`r", ''
  $gnomeOk = $false
  $failed = ''
  $inner | wsl -d $Distro -u root bash -s 2>&1 | ForEach-Object {
    $l = ("$_" -replace "`0", '')
    if ($l -match '^SIVIX_OK') { $gnomeOk = $true }
    elseif ($l -match '^SIVIX_FAIL=(.*)') { $failed = $Matches[1] }
    if ($l -notmatch '^(dlstatus|pmstatus):') { Log "gnome: $l" }
    if ($l -match '^dlstatus:[^:]*:([\d.]+):') { Set-Status 'run' (40 + [int]([double]$Matches[1] * 0.25)) 'Downloading the GNOME desktop' }
    elseif ($l -match '^pmstatus:([^:]*):([\d.]+):') { Set-Status 'run' (65 + [int]([double]$Matches[2] * 0.28)) 'Installing the GNOME desktop' }
  }
  if (-not $gnomeOk) {
    if ($failed) { Log "GNOME step failed: $failed" }
    Fail 'The GNOME desktop could not be installed. See linux-steps.log.'
  }
  Set-Status 'run' 94 'Adding Linux Desktop to your apps'
  # GNOME session for Remote Desktop. Its start-up check can't find the display this early
  # (so GNOME never appears: just a black screen), so that check is stood in for.
  $xs = @'
U=$(awk -F: '$3>=1000 && $3<60000 {print $1; exit}' /etc/passwd)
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
systemctl enable xrdp >/dev/null 2>&1
echo SIVIX_END
'@ -replace "`r", ''
  $xs | wsl -d $Distro -u root bash -s 2>&1 | Out-Null
  # Remote Desktop checks the Linux machine's certificate. Give xrdp one made for
  # "localhost" (not a CA, so it can't vouch for anything else) and have Windows trust
  # it, so there's never a certificate warning.
  Set-Status 'run' 96 'Securing the Linux connection'
  $certSh = @'
C=/etc/xrdp/sivix-cert.pem; K=/etc/xrdp/sivix-key.pem
if [ ! -s "$C" ] || ! openssl x509 -in "$C" -noout -checkend 2592000 >/dev/null 2>&1; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=localhost/O=Sivix OS Linux" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" -addext "basicConstraints=critical,CA:FALSE" -addext "keyUsage=critical,digitalSignature,keyEncipherment" -addext "extendedKeyUsage=serverAuth" -keyout "$K" -out "$C" >/dev/null 2>&1 || echo SIVIX_FAIL=openssl
fi
chown root:xrdp "$K"; chmod 640 "$K"; chmod 644 "$C"
grep -q "^certificate=$C" /etc/xrdp/xrdp.ini || sed -i "s|^certificate=.*|certificate=$C|; s|^key_file=.*|key_file=$K|" /etc/xrdp/xrdp.ini
cat "$C"
echo SIVIX_END
'@ -replace "`r", ''
  $pem = Clean ($certSh | wsl -d $Distro -u root bash -s 2>&1)
  if ($pem -match '(?s)-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----') {
    $tmp = Join-Path $env:TEMP 'sivix-linux-rdp.cer'
    Set-Content $tmp $Matches[0] -Encoding ASCII
    $new = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 $tmp
    Get-ChildItem Cert:\LocalMachine\Root | Where-Object { $_.Subject -like '*O=Sivix OS Linux*' -and $_.Thumbprint -ne $new.Thumbprint } | Remove-Item -ErrorAction SilentlyContinue
    try {
      $c = Import-Certificate -FilePath $tmp -CertStoreLocation Cert:\LocalMachine\Root -ErrorAction Stop
      Log "certificate trusted: $($c.Thumbprint)"
    } catch { Log "certificate import failed: $_" }
    Remove-Item $tmp -Force -ErrorAction SilentlyContinue
  } else {
    Log "certificate step failed: $pem"
  }
  wsl --shutdown
  $dir = "$env:LOCALAPPDATA\SivixOS\linux"; New-Item -ItemType Directory -Force $dir | Out-Null
  # Sivix OS opens the desktop itself (SivixOS.exe --linux): it starts xrdp, signs in
  # and trusts the certificate on every launch, so nothing here needs saving.
  Remove-Item "$dir\Linux Desktop.rdp" -Force -ErrorAction SilentlyContinue
  "@echo off`r`nstart `"`" `"$Exe`" --linux`r`n" | Set-Content "$dir\Linux Desktop.cmd" -Encoding ASCII
  'gnome' | Set-Content "$dir\desktop" -Encoding ASCII
  $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Linux Desktop.lnk")
  if ($Exe) { $lnk.TargetPath = $Exe; $lnk.Arguments = '--linux' } else { $lnk.TargetPath = "$dir\Linux Desktop.cmd"; $lnk.WindowStyle = 7 }
  $lnk.IconLocation = "$env:SystemRoot\System32\mstsc.exe,0"; $lnk.Save()
  'now' | Set-Content "$dir\open-next" -Encoding ASCII
  Set-Status 'done' 100 'Linux is ready. It opens as soon as you reach the desktop.'
} else {
  wsl --shutdown
  Set-Status 'done' 100 'Linux is ready. Linux apps are ready.'
}
Stop-Transcript | Out-Null
