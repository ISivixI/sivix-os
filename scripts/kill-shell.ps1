# Simulates a shell crash: kills the `--shell` process but leaves the watchdog running,
# so you can watch the taskbar come back and the shell restart.
Get-CimInstance Win32_Process -Filter "Name='SivixOS.exe'" |
    Where-Object { $_.CommandLine -match '--shell' } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force; Write-Host "killed shell pid $($_.ProcessId)" }
