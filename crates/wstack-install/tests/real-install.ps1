<#
.SYNOPSIS
  Installs the small application of examples/program.rs with real tasks, and changes its version in
  every way there is. For a computer that is thrown away afterwards, such as a CI runner.
.PARAMETER Program
  The example `program`, built.
.PARAMETER Writer
  The example `bundle`, built: it writes the scripts as an application does.
#>
param([Parameter(Mandatory)] [string]$Program, [Parameter(Mandatory)] [string]$Writer)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = Join-Path $env:ProgramData 'WstackSample'
if (Test-Path $root) { throw "$root is there already" }
$user = "$env:COMPUTERNAME\$env:USERNAME"
$work = Join-Path $env:TEMP 'wstack install test'
Import-Module (Join-Path $PSScriptRoot '..\scripts\Wstack.Install.psm1') -Force

function Assert([bool]$Is, [string]$What) {
    if (-not $Is) { throw "NOT TRUE: $What" }
    Write-Host "ok: $What"
}
function Wait-Until([string]$What, [scriptblock]$Is, [int]$Seconds = 30) {
    $end = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Is)) {
        if ((Get-Date) -ge $end) { throw "waited in vain: $What" }
        Start-Sleep -Milliseconds 300
    }
    Write-Host "ok: $What"
}

function New-Bundle([string]$Version) {
    $folder = Join-Path $work "bundle $Version"
    New-Item -ItemType Directory -Force (Join-Path $folder 'scenes') | Out-Null
    foreach ($name in 'sample', 'sample-placed', 'sample-stays', 'sample-icon', 'sample-record', 'sample-old') { Copy-Item $Program "$folder\$name.exe" }
    Copy-Item (Join-Path $PSScriptRoot 'app.ps1') $folder
    Set-Content "$folder\config.default.toml" 'port = 8999'
    Set-Content "$folder\scenes\first.toml" "of $Version"
    & $Writer $folder $Version
    if ($LASTEXITCODE -ne 0) { throw 'the scripts are not written' }
    $folder
}
# In a process of its own, as people do it. What it says goes to the screen.
function Invoke-Script([string]$File, [string[]]$Arguments) {
    & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $File $Arguments | Out-Host
    $LASTEXITCODE
}
function Install([string]$Folder) { Invoke-Script "$Folder\install.ps1" '-User', $user }
function Get-Status { try { Invoke-RestMethod 'http://127.0.0.1:8999/api/status' -TimeoutSec 3 } catch { $null } }
function Get-One([string]$Name) {
    $all = @(Get-Ours $app "$Name.exe")
    if ($all.Count -gt 1) { throw "$($all.Count) of $Name run" }
    $all | Select-Object -First 1
}
function Get-Rules { @(Get-NetFirewallRule -Group 'wstack-sample' -ErrorAction SilentlyContinue | Get-NetFirewallApplicationFilter | ForEach-Object Program | Sort-Object) }

try {
    $first = New-Bundle '1.0.0'
    $app = Read-App $first '' $user
    Assert ($app.Root -eq $root) 'the folder has the name that the application gives'

    Write-Host '=== The first installation'
    Assert ((Install $first) -eq 0) 'it is installed'
    Assert ((Get-Status).version -eq '1.0.0') 'it answers'
    Assert ((Get-CurrentVersion $app) -eq '1.0.0') 'the version is noted'
    Wait-Until 'all four run' { (Get-One 'sample') -and (Get-One 'sample-placed') -and (Get-One 'sample-stays') -and (Get-One 'sample-icon') }
    Assert ("$((Get-One 'sample').Process.PriorityClass)" -eq 'Normal') 'with the normal priority'
    Assert ((Get-One 'sample-placed').Path -eq "$root\placed\sample-placed.exe") 'one of them at its own place'
    Assert ((Get-Content "$root\prepared.txt") -eq $user) 'the step of the application was done'
    Assert ((Get-Rules) -join '|' -eq "$root\app\1.0.0\sample.exe|$root\app\1.0.0\sample-stays.exe|$root\placed\sample-placed.exe") 'those that listen are let in'

    Write-Host '=== A program that ends is started again, and one that runs is not'
    Stop-Process -InputObject (Get-One 'sample').Process -Force
    Wait-Until 'it is back' { Get-Status } 90
    $before = (Get-One 'sample').Process.Id
    Start-Sleep -Seconds 65
    Assert ((Get-One 'sample').Process.Id -eq $before) 'a minute later it is the same'

    Write-Host '=== A new version'
    Set-Content "$root\config.toml" "port = 8999`n# mine"
    $stays = (Get-One 'sample-stays').Process.Id
    # Somebody has started these by hand, and the application names only the first.
    $record = Start-Process "$root\app\1.0.0\sample-record.exe" -PassThru
    Start-Process "$root\app\1.0.0\sample-old.exe"
    Wait-Until 'both run' { (Get-One 'sample-record') -and (Get-One 'sample-old') }
    Remove-Item "$root\logs\stopped.log", "$root\logs\icon.log" -ErrorAction SilentlyContinue
    Assert ((Install (New-Bundle '1.1.0')) -eq 0) 'it is installed'
    Assert ((Get-Status).version -eq '1.1.0') 'it answers'
    Assert (Test-Path "$root\logs\stopped.log") 'the one before was asked to end'
    Assert (Test-Path "$root\logs\icon.log") 'and so was its icon'
    Assert ((Get-Content "$root\logs\install.log" -Raw) -notmatch 'stopping sample(-icon)?\.exe') 'neither was killed'
    Assert ((Get-One 'sample-icon').Path -eq "$root\app\1.1.0\sample-icon.exe") 'the new icon runs'
    Assert ((Get-One 'sample-stays').Process.Id -eq $stays) 'what stays goes on'
    Assert ((Get-Rules) -contains "$root\app\1.0.0\sample-stays.exe") 'and is still let in'
    Assert (-not $record.HasExited) 'the recording goes on'
    Assert (-not (Get-One 'sample-old')) 'what nobody has named is ended'
    Assert ((Get-Content "$root\logs\install.log" -Raw) -match 'stopping sample-old\.exe') 'and the log says so'
    Assert ((Get-Content "$root\wall\first.toml") -eq 'of 1.1.0') 'a scene that nobody changed is the new one'
    Assert ((Get-Content "$root\config.toml" -Raw) -match 'mine') 'the settings stay'
    Stop-Process -InputObject (Get-One 'sample-stays').Process -Force
    Wait-Until 'its next start is the new version' { $one = Get-One 'sample-stays'; $one -and $one.Path -like "$root\app\1.1.0\*" } 90

    Write-Host '=== A version that does not work'
    $broken = New-Bundle '1.2.0'
    Set-Content "$broken\broken" ''
    Set-Content "$broken\scenes\second.toml" 'new'
    Assert ((Install $broken) -ne 0) 'it is refused'
    Assert ((Get-Status).version -eq '1.1.0') 'the one before runs'
    Assert ((Get-CurrentVersion $app) -eq '1.1.0') 'and is the current one'
    Assert ((Get-Content "$root\skip.txt") -eq '1.2.0') 'it is noted that this one is no good'
    Assert (-not (Test-Path "$root\wall\second.toml")) 'the scene that it brought is gone'
    Assert ((Get-Content "$root\wall\first.toml") -eq 'of 1.1.0') 'and the other is the one from before'
    Assert (-not $record.HasExited) 'the recording goes on, also through the way back'
    Stop-Process -InputObject $record -Force

    Write-Host '=== An installation that never came to its end'
    Register-Resume $app
    Stop-App $app
    Assert (-not (Get-Status)) 'nothing answers'
    Start-ScheduledTask -TaskPath '\wstack-sample\' -TaskName 'resume'
    Wait-Until 'it runs again after the next start of the computer' { Get-Status } 60
    Wait-Until 'with its icon' { Get-One 'sample-icon' }
    Wait-Until 'and the task for it is gone' { -not (Get-ScheduledTask -TaskPath '\wstack-sample\' -TaskName 'resume' -ErrorAction SilentlyContinue) }

    Write-Host '=== A release'
    $web = Join-Path $work 'web'
    New-Item -ItemType Directory $web | Out-Null
    $name = 'sample-1.3.0.zip'
    Compress-Archive (Join-Path (New-Bundle '1.3.0') '*') "$web\$name"
    $files = foreach ($file in $name, 'SHA256SUMS') { @{ name = $file; browser_download_url = "http://127.0.0.1:8099/$file" } }
    @{ tag_name = 'v1.3.0'; assets = @($files) } | ConvertTo-Json -Depth 4 | Set-Content "$web\latest.json"
    $python = Start-Process python -ArgumentList '-m', 'http.server', '8099', '--bind', '127.0.0.1', '--directory', "`"$web`"" -PassThru
    $update = '-Root', $root, '-User', $user, '-Release', 'http://127.0.0.1:8099/latest.json', '-Now'
    try {
        Wait-Until 'the release can be fetched' {
            try { (Invoke-WebRequest 'http://127.0.0.1:8099/latest.json' -UseBasicParsing -TimeoutSec 3).StatusCode -eq 200 } catch { $false }
        }
        Set-Content "$web\SHA256SUMS" "$('0' * 64)  $name"
        Assert ((Invoke-Script "$root\app\1.1.0\update.ps1" $update) -ne 0) 'a file that is not what the release says is refused'
        Assert ((Get-Content "$root\logs\install.log" -Tail 1) -match 'is not what the release says') 'for that reason'
        Assert ((Get-Status).version -eq '1.1.0') 'and nothing changed'
        Set-Content "$web\SHA256SUMS" "$((Get-FileHash "$web\$name").Hash.ToLower())  $name"
        Set-Content "$root\update.off" ''
        Assert ((Invoke-Script "$root\app\1.1.0\update.ps1" $update) -eq 0) 'while it is turned off, nothing is done'
        Assert ((Get-Status).version -eq '1.1.0') 'really'
        Remove-Item "$root\update.off"
        # As in the night: by the task, which runs as the system.
        $asked = Start-Job {
            $last = Get-Date
            $longest = 0
            while ($true) {
                try {
                    Invoke-RestMethod 'http://127.0.0.1:8999/api/status' -TimeoutSec 1 | Out-Null
                    $longest = [Math]::Max($longest, ((Get-Date) - $last).TotalSeconds)
                    $last = Get-Date
                    $longest
                } catch { }
                Start-Sleep -Milliseconds 100
            }
        }
        Start-ScheduledTask -TaskPath '\wstack-sample\' -TaskName 'update'
        Wait-Until 'the right one is installed by the task of the system' {
            (Get-Content "$root\logs\install.log" -Tail 1) -match '1\.3\.0 is installed'
        } 180
        Wait-Until 'and the task ends well' {
            (Get-ScheduledTask -TaskPath '\wstack-sample\' -TaskName 'update').State -eq 'Ready' -and
                (Get-ScheduledTaskInfo -TaskPath '\wstack-sample\' -TaskName 'update').LastTaskResult -eq 0
        } 60
        Stop-Job $asked
        Write-Host "the page was away for $(Receive-Job $asked | Select-Object -Last 1) s"
    } finally {
        Stop-Process -Id $python.Id -Force
    }
    Assert ((Get-Status).version -eq '1.3.0') 'it answers'
    Assert (-not (Test-Path "$root\skip.txt")) 'nothing is noted as failed any more'
    Assert (@(Get-ChildItem "$root\downloads").Count -eq 0) 'nothing of the download is left'
    Assert ((Get-InstalledVersions $app) -join ' ' -eq '1.1.0 1.3.0') 'it and the one before are kept'

    Write-Host '=== Going back by hand'
    Assert ((Install "$root\app\1.1.0") -eq 0) 'the one before is installed from its folder'
    Assert ((Get-Status).version -eq '1.1.0') 'it answers'
    Assert ((Get-InstalledVersions $app) -join ' ' -eq '1.1.0 1.3.0') 'and the newer one is kept'
    Assert ((Get-Reason $app '1.3.0') -match 'gone back') 'no update takes that back'

    Write-Host '=== Away'
    Assert ((Invoke-Script "$root\app\1.1.0\uninstall.ps1" @()) -eq 0) 'it is removed'
    Assert (-not (Get-Ours $app)) 'nothing runs any more'
    Assert (-not (Get-ScheduledTask -TaskPath '\wstack-sample\' -ErrorAction SilentlyContinue)) 'the tasks are gone'
    Assert (-not (Get-Rules)) 'the rules are gone'
    Assert (Test-Path "$root\config.toml") 'the settings stay'
    Write-Host '=== All is well'
} catch {
    Get-ScheduledTask -TaskPath '\wstack-sample\' -ErrorAction SilentlyContinue | Get-ScheduledTaskInfo |
        Format-Table TaskName, LastRunTime, LastTaskResult | Out-Host
    Get-Content "$root\logs\install.log" -ErrorAction SilentlyContinue | Out-Host
    throw
}
