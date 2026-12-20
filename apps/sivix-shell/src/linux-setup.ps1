# Sivix OS: Linux alongside Windows (WSL2). Started hidden by Sivix OS setup, which shows
# progress from the status file ("state|percent|message").
param([string]$Mode = 'full', [string]$Status, [switch]$Elevated)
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
      '-Mode', $Mode, '-Status', "`"$Status`"", '-Elevated')
  } catch {
    Set-Status 'error' 0 'The administrator prompt was declined, so Linux was not installed.'
  }
  exit
}
$log = Join-Path (Split-Path $Status) 'linux-setup.log'
Start-Transcript -Path $log -Force | Out-Null
function Has-Ubuntu { ((wsl -l -q 2>$null) -join ' ' -replace "`0", '') -match 'Ubuntu' }

Set-Status 'run' 3 'Getting the Windows Subsystem for Linux'
wsl --update 2>&1 | Out-Null
wsl --set-default-version 2 2>&1 | Out-Null
if (-not (Has-Ubuntu)) {
  Set-Status 'run' 12 'Downloading Ubuntu'
  wsl --install -d Ubuntu --no-launch 2>&1 | Out-Null
  if (-not (Has-Ubuntu)) {
    $exe = Get-Command ubuntu.exe -ErrorAction SilentlyContinue
    if ($exe) { & $exe.Source install --root 2>&1 | Out-Null }
  }
  if (-not (Has-Ubuntu)) {
    Set-Status 'restart' 12 'Windows needs a restart to finish turning on Linux. Restart to finish.'
    exit
  }
}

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
$out = ($acct | wsl -d Ubuntu -u root bash -s 2>$null | Select-Object -Last 1)
$user, $isNew = "$out".Trim() -split ' '
if (-not $user) {
  Set-Status 'error' 30 'Linux was installed, but its account could not be set up. See linux-setup.log.'
  exit
}

if ($Mode -eq 'full') {
  Set-Status 'run' 36 'Updating Linux'
  $inner = @'
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -o APT::Status-Fd=1 ubuntu-desktop-minimal xrdp dbus-x11
sed -i 's/port=3389/port=3390/' /etc/xrdp/xrdp.ini
adduser xrdp ssl-cert || true
'@ -replace "`r", ''
  $inner | wsl -d Ubuntu -u root bash -s 2>&1 | ForEach-Object {
    $l = "$_"
    if ($l -match '^dlstatus:[^:]*:([\d.]+):') { Set-Status 'run' (40 + [int]([double]$Matches[1] * 0.25)) 'Downloading the GNOME desktop' }
    elseif ($l -match '^pmstatus:([^:]*):([\d.]+):') { Set-Status 'run' (65 + [int]([double]$Matches[2] * 0.28)) 'Installing the GNOME desktop' }
  }
  Set-Status 'run' 94 'Adding Linux Desktop to your apps'
  $xs = "printf 'export GNOME_SHELL_SESSION_MODE=ubuntu\nexport XDG_CURRENT_DESKTOP=ubuntu:GNOME\nexport XDG_SESSION_TYPE=x11\nexec /usr/bin/gnome-session\n' > /home/$user/.xsession; chown ${user}:$user /home/$user/.xsession; systemctl enable xrdp"
  wsl -d Ubuntu -u root bash -c $xs 2>&1 | Out-Null
  wsl --shutdown
  $dir = "$env:LOCALAPPDATA\SivixOS\linux"; New-Item -ItemType Directory -Force $dir | Out-Null
  "full address:s:localhost:3390`r`nscreen mode id:i:2`r`nauthentication level:i:0`r`nprompt for credentials:i:0`r`nusername:s:$user`r`n" | Set-Content "$dir\Linux Desktop.rdp" -Encoding ASCII
  "@echo off`r`nwsl -d Ubuntu -u root -- systemctl start xrdp`r`ntimeout /t 2 >nul`r`nstart `"`" mstsc `"%~dp0Linux Desktop.rdp`"`r`n" | Set-Content "$dir\Linux Desktop.cmd" -Encoding ASCII
  if ($isNew -eq '1') { cmdkey /generic:TERMSRV/localhost /user:$user /pass:$pw | Out-Null }
  $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Linux Desktop.lnk")
  $lnk.TargetPath = "$dir\Linux Desktop.cmd"; $lnk.WindowStyle = 7
  $lnk.IconLocation = "$env:SystemRoot\System32\mstsc.exe,0"; $lnk.Save()
  Set-Status 'done' 100 'Linux is ready. Open Linux Desktop from the app grid.'
} else {
  wsl --shutdown
  Set-Status 'done' 100 'Linux is ready. Open Ubuntu from the app grid.'
}
Stop-Transcript | Out-Null
