# Builds sivix-shell in release mode, stages it with its font (and optionally Mirage)
# under %LOCALAPPDATA%\SivixOS, and starts it under the watchdog.
#   .\scripts\run-dev.ps1                      # Sivix OS top bar + Dash
#   .\scripts\run-dev.ps1 -Mirage .\mirage.exe # also stage Mirage for provider = "mirage"
param([string]$Mirage = "")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    # Files and Settings first: SivixOS.exe embeds them from dist\.
    cargo build --release -p sivix-files
    Copy-Item "target\release\SivixFiles.exe" "dist\SivixFiles.exe" -Force
    cargo build --release -p sivix-settings
    Copy-Item "target\release\SivixSettings.exe" "dist\SivixSettings.exe" -Force
    cargo build --release -p sivix-shell
    $dest = Join-Path $env:LOCALAPPDATA "SivixOS"
    New-Item -ItemType Directory -Force -Path "$dest\fonts" | Out-Null
    # Stop a running copy first (it restores the taskbar as it quits).
    $exe = Join-Path $dest "SivixOS.exe"
    if (Test-Path $exe) { & $exe --quit; Start-Sleep -Milliseconds 300 }
    Copy-Item "target\release\SivixOS.exe" $dest -Force
    Copy-Item "assets\fonts\*" "$dest\fonts" -Force
    if ($Mirage) {
        New-Item -ItemType Directory -Force -Path "$dest\mirage" | Out-Null
        Copy-Item $Mirage "$dest\mirage\mirage.exe" -Force
        $want = (Get-Content "dist\mirage.sha256").Trim()
        $got = (Get-FileHash "$dest\mirage\mirage.exe" -Algorithm SHA256).Hash.ToLower()
        if ($got -ne $want) { Write-Warning "mirage.exe hash $got doesn't match dist\mirage.sha256 ($want): Sivix OS will refuse to start it." }
    }
    $size = (Get-Item $exe).Length / 1MB
    Write-Host ("SivixOS.exe: {0:N2} MB" -f $size)
    Start-Process $exe
    Write-Host "Started. Ctrl+Alt+Shift+F12 = frame overlay. '$exe --restore' puts everything back."
} finally { Pop-Location }
