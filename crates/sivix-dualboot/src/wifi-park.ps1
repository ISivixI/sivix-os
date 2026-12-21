# Lets go of the Wi-Fi card before Windows hibernates. A card Windows still holds can be
# invisible to Linux. No double quotes in this file: it is passed with -Command.
$ErrorActionPreference = 'Stop'
$cards = @(Get-NetAdapter -Physical |
    Where-Object { $_.PhysicalMediaType -match '802\.11' -and $_.PnPDeviceID -like 'PCI\*' } |
    ForEach-Object { Get-PnpDevice -InstanceId $_.PnPDeviceID } |
    Where-Object { $_.Status -eq 'OK' })
if ($cards.Count -eq 0) { Write-Output 'no enabled PCI Wi-Fi card'; exit 0 }

# The way back is set up first: a disabled device stays disabled across restarts.
$ids = ($cards | ForEach-Object { [char]39 + $_.InstanceId.Replace([string][char]39, [string][char]39 * 2) + [char]39 }) -join ','
$restore = @'
$left = @(__IDS__)
foreach ($try in 1..6) {
    $left = @($left | Where-Object {
        try { Enable-PnpDevice -InstanceId $_ -Confirm:$false -ErrorAction Stop; $false } catch { $true }
    })
    if ($left.Count -eq 0) {
        Unregister-ScheduledTask -TaskName 'Sivix Wi-Fi restore' -Confirm:$false
        break
    }
    Start-Sleep -Seconds 5
}
'@.Replace('__IDS__', $ids)
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($restore))
$action = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -Argument ('-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand ' + $encoded)

# On resume from hibernation, and also after a cold start or sign-in in case it never resumes.
$class = Get-CimClass -ClassName MSFT_TaskEventTrigger -Namespace Root/Microsoft/Windows/TaskScheduler
$resume = New-CimInstance -CimClass $class -ClientOnly
$resume.Enabled = $true
$resume.Subscription = '<QueryList><Query Id=''0'' Path=''System''><Select Path=''System''>*[System[Provider[@Name=''Microsoft-Windows-Power-Troubleshooter''] and EventID=1]]</Select></Query></QueryList>'
$triggers = @($resume, (New-ScheduledTaskTrigger -AtStartup), (New-ScheduledTaskTrigger -AtLogOn))
$principal = New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
Register-ScheduledTask -TaskName 'Sivix Wi-Fi restore' -Action $action -Trigger $triggers -Principal $principal -Settings $settings -Force | Out-Null

foreach ($card in $cards) {
    Disable-PnpDevice -InstanceId $card.InstanceId -Confirm:$false
    Write-Output ('disabled ' + $card.FriendlyName)
}
