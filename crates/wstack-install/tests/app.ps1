# The small application of the tests: see examples/program.rs.
@{
    Name = 'wstack-sample'
    Folder = 'WstackSample'
    Programs = @(
        @{ Task = 'server'; Exe = 'sample.exe'; Arguments = '--root "{root}"'; Listens = 'LocalSubnet'; GraceS = 15 }
        @{ Task = 'placed'; Exe = 'sample-placed.exe'; Place = 'placed'; Listens = 'LocalSubnet' }
        @{ Task = 'stays'; Exe = 'sample-stays.exe'; Stays = $true; Listens = 'Any' }
        @{ Task = 'icon'; Exe = 'sample-icon.exe'; Always = $false; End = '--end' }
    )
    Others = @('sample-record.exe')
    Folders = @{ 'logs' = 'Users'; 'wall' = 'Users'; 'placed\state' = 'Users'; 'tls' = 'User'; 'config.toml' = 'Users' }
    Files = @{ 'config.toml' = 'config.default.toml'; 'wall' = 'scenes' }
    Port = @{ File = 'config.toml'; Default = 8999 }
    Update = @{ Release = 'http://127.0.0.1:8099/latest.json'; File = 'sample-{version}.zip'; Hours = 0, 24 }
    WaitS = 20
    BeforeStop = { param($App) Invoke-RestMethod (Get-Address $App '/api/stop') -Method Post -TimeoutSec 3 }
    Prepare = { param($App) Set-Content (Join-Path $App.Root 'prepared.txt') $App.User }
    Works = { param($App, $Status) if ($Status.state -ne 'on') { "state $($Status.state)" } }
}
