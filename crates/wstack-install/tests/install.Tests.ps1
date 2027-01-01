# The functions of the module. They register and delete real tasks, so never on a computer that
# matters; the whole is in real-install.ps1.
BeforeAll {
    Import-Module (Join-Path $PSScriptRoot '..\scripts\Wstack.Install.psm1') -Force
    $me = "$env:COMPUTERNAME\$env:USERNAME"

    # An application that is described so, with the folder of a bundle and a root of its own.
    function New-App([string]$More = '', [string]$Programs = "@{ Task = 'server'; Exe = 'a.exe' }") {
        $folder = Join-Path $TestDrive ([guid]::NewGuid())
        New-Item -ItemType Directory $folder | Out-Null
        Set-Content (Join-Path $folder 'app.ps1') "@{ Name = 'wstack-test'; Programs = @($Programs); Port = @{ File = 'config.toml'; Default = 8000 }`n$More }"
        Read-App $folder (Join-Path $TestDrive ([guid]::NewGuid())) $me
    }
    function Add-Version($App, [string]$Version) {
        $source = Join-Path $TestDrive 'source'
        New-Item -ItemType Directory -Force $source | Out-Null
        Set-Content (Join-Path $source 'a.exe') 'x'
        Copy-Version $App $source $Version
        Complete-Install $App $Version
    }
    function Get-Rights([string]$Path) {
        $rules = (Get-Acl $Path).GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
        $rules | ForEach-Object { "$($_.IdentityReference) $($_.FileSystemRights)" } | Sort-Object -Unique
    }
}

AfterAll {
    Get-ScheduledTask -TaskPath '\wstack-test\' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
    Get-NetFirewallRule -Group 'wstack-test' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
}

Describe 'Read-App' {
    It 'refuses one that is a program with a task and one of the others' {
        { New-App "Others = @('a.exe')" } | Should -Throw '*has a task*'
    }
    It 'fills in what is not said' {
        $app = New-App
        $app.WaitS | Should -Be 60
        $app.Programs[0].Always | Should -BeTrue
        $app.Programs[0].GraceS | Should -Be 0
        $app.Port.Key | Should -Be 'port'
    }
    It 'refuses a word that it does not know, and a missing one' {
        { New-App 'Folder2 = 1' } | Should -Throw "*unknown 'Folder2'*"
        { New-App -Programs "@{ Task = 'x'; Exe = 'x.exe'; Allways = `$true }" } | Should -Throw "*unknown 'Allways'*"
        { New-App -Programs "@{ Task = 'x' }" } | Should -Throw "*has no 'Exe'*"
        { New-App -Programs "@{ Task = 'update'; Exe = 'x.exe' }" } | Should -Throw '*one of ours*'
        { New-App -Programs "@{ Task = 'x'; Exe = 'x.exe'; Place = 'x'; Stays = `$true }" } | Should -Throw '*one place*'
    }
    It 'gives who is asked to end the time for it' {
        (New-App -Programs "@{ Task = 'x'; Exe = 'x.exe'; End = '--end' }").Programs[0].GraceS | Should -Be 5
    }
}

Describe 'Get-Port' {
    It 'is the key before the first section, or the usual one' {
        $app = New-App
        Get-Port $app | Should -Be 8000
        New-Item -ItemType Directory $app.Root | Out-Null
        $file = Join-Path $app.Root 'config.toml'
        Set-Content $file "fps = 50`nport = 9000 # ours"
        Get-Port $app | Should -Be 9000
        Set-Content $file "[ndi]`nport = 9000"
        Get-Port $app | Should -Be 8000
        $app.Port.Section = 'ndi'
        Get-Port $app | Should -Be 9000
    }
}

Describe 'Versions side by side' {
    BeforeEach { $app = New-App }
    It 'keeps the current one and the one before it' {
        '0.1.9', '0.2.0', '0.10.0' | ForEach-Object { Add-Version $app $_ }
        Get-InstalledVersions $app | Should -Be @('0.2.0', '0.10.0')
        Get-CurrentVersion $app | Should -Be '0.10.0'
    }
    It 'keeps the one it came from after going back by hand' {
        '0.1.0', '0.2.0' | ForEach-Object { Add-Version $app $_ }
        Copy-Version $app (Get-VersionFolder $app '0.1.0') '0.1.0'
        Complete-Install $app '0.1.0'
        Get-InstalledVersions $app | Should -Be @('0.1.0', '0.2.0')
        Get-CurrentVersion $app | Should -Be '0.1.0'
        Join-Path (Get-VersionFolder $app '0.1.0') 'a.exe' | Should -Exist
    }
    It 'keeps the way back when the same version is installed again' {
        '0.1.0', '0.2.0', '0.2.0' | ForEach-Object { Add-Version $app $_ }
        Get-InstalledVersions $app | Should -Be @('0.1.0', '0.2.0')
    }
    It 'does not keep a newer one that did not work as the way back' {
        '0.1.0', '0.2.0' | ForEach-Object { Add-Version $app $_ }
        New-Item -ItemType Directory (Get-VersionFolder $app '0.3.0') | Out-Null
        Add-Version $app '0.2.0'
        Get-InstalledVersions $app | Should -Be @('0.1.0', '0.2.0')
    }
    It 'works also when an old one cannot be removed' {
        '0.1.0', '0.2.0' | ForEach-Object { Add-Version $app $_ }
        $held = [IO.File]::Open((Join-Path (Get-VersionFolder $app '0.1.0') 'a.exe'), 'Open', 'Read', 'None')
        try { Add-Version $app '0.3.0' } finally { $held.Close() }
        Get-CurrentVersion $app | Should -Be '0.3.0'
        Get-Content (Join-Path $app.Root 'logs\install.log') -Raw | Should -Match 'not everything old could be removed'
    }
    It 'keeps one of which something still runs' {
        '0.1.0', '0.2.0' | ForEach-Object { Add-Version $app $_ }
        Mock -ModuleName Wstack.Install Get-Ours { [pscustomobject]@{ Path = $global:runs; Name = 'a.exe' } }
        $global:runs = Join-Path (Get-VersionFolder $app '0.1.0') 'a.exe'
        Add-Version $app '0.3.0'
        Get-InstalledVersions $app | Should -Be @('0.1.0', '0.2.0', '0.3.0')
    }
    It 'takes a damaged note for none' {
        Add-Version $app '0.1.0'
        foreach ($bytes in @(), (New-Object byte[] 6)) {
            [IO.File]::WriteAllBytes((Join-Path $app.Root 'current.txt'), [byte[]]$bytes)
            Get-CurrentVersion $app | Should -Be ''
        }
    }
    It 'takes folders in a bundle along, and leaves what is the same' {
        $source = Join-Path $TestDrive 'deep'
        New-Item -ItemType Directory (Join-Path $source 'one\two') | Out-Null
        Set-Content (Join-Path $source 'one\two\three.txt') '3'
        Copy-Version $app $source '1.0.0'
        $file = Join-Path (Get-VersionFolder $app '1.0.0') 'one\two\three.txt'
        Get-Content $file | Should -Be '3'
        # As of a program that runs.
        $held = [IO.File]::Open($file, 'Open', 'Read', 'Read')
        try { Copy-Version $app $source '1.0.0' } finally { $held.Close() }
    }
}

Describe 'Files that belong to people' {
    BeforeEach {
        $app = New-App "Files = @{ 'config.toml' = 'default.toml'; 'wall' = 'scenes' }; Folders = @{ 'logs' = 'Users' }"
        New-Item -ItemType Directory (Join-Path $app.Root 'app') | Out-Null
        function New-Files([string]$Text, [string[]]$Scenes) {
            $folder = Join-Path $TestDrive ([guid]::NewGuid())
            New-Item -ItemType Directory (Join-Path $folder 'scenes') | Out-Null
            Set-Content (Join-Path $folder 'default.toml') $Text
            foreach ($scene in $Scenes) { Set-Content (Join-Path $folder "scenes\$scene") $Text }
            $folder
        }
        function Read-File([string]$Name) { Get-Content (Join-Path $app.Root $Name) }
    }
    It 'are laid down, and follow the versions while nobody changes them' {
        Install-Files $app (New-Files 'one' 'a.toml')
        Install-Files $app (New-Files 'two' 'a.toml', 'b.toml')
        'config.toml', 'wall\a.toml', 'wall\b.toml' | ForEach-Object { Read-File $_ | Should -Be 'two' }
        Get-ChildItem $app.Root -Filter '*.new' -Recurse | Should -BeNullOrEmpty
    }
    It 'stay when somebody has changed them, and the new one lies beside, once' {
        Install-Files $app (New-Files 'one' 'a.toml')
        Set-Content (Join-Path $app.Root 'wall\a.toml') 'mine'
        $second = New-Files 'two' 'a.toml'
        Install-Files $app $second
        Read-File 'wall\a.toml' | Should -Be 'mine'
        Read-File 'wall\a.toml.new' | Should -Be 'two'
        Read-File 'logs\install.log' | Should -Match 'a\.toml was changed here'
        Remove-Item (Join-Path $app.Root 'wall\a.toml.new')
        Install-Files $app $second
        Join-Path $app.Root 'wall\a.toml.new' | Should -Not -Exist
    }
    It 'follow again when somebody has taken the new one over' {
        Install-Files $app (New-Files 'one' 'a.toml')
        Set-Content (Join-Path $app.Root 'wall\a.toml') 'mine'
        Install-Files $app (New-Files 'two' 'a.toml')
        Move-Item (Join-Path $app.Root 'wall\a.toml.new') (Join-Path $app.Root 'wall\a.toml') -Force
        Install-Files $app (New-Files 'two' 'a.toml')
        Install-Files $app (New-Files 'three' 'a.toml')
        Read-File 'wall\a.toml' | Should -Be 'three'
    }
    It 'follow when another installer has laid down the same' {
        Set-Content (Join-Path $app.Root 'config.toml') 'one'
        Install-Files $app (New-Files 'one' 'a.toml')
        Install-Files $app (New-Files 'two' 'a.toml')
        Read-File 'config.toml' | Should -Be 'two'
    }
    It 'are known by their names in every language' {
        $name = "$([char]0x017E)al$([char]0x013E).toml"
        Install-Files $app (New-Files 'one' $name)
        Install-Files $app (New-Files 'two' $name)
        Read-File "wall\$name" | Should -Be 'two'
    }
    It 'go back as well when one of them could not be written' {
        $first = New-Files 'one' 'a.toml', 'c.toml'
        Install-Files $app $first
        $app.Brought.Clear()
        $held = [IO.File]::Open((Join-Path $app.Root 'wall\c.toml'), 'Open', 'Read', 'Read')
        try { { Install-Files $app (New-Files 'two' 'a.toml', 'b.toml', 'c.toml') } | Should -Throw } finally { $held.Close() }
        Remove-Brought $app
        Install-Files $app $first
        'a.toml', 'c.toml' | ForEach-Object { Read-File "wall\$_" | Should -Be 'one' }
        Join-Path $app.Root 'wall\b.toml' | Should -Not -Exist
        Get-ChildItem $app.Root -Filter '*.new' -Recurse | Should -BeNullOrEmpty
    }
    It 'stay when they were there before the first installation' {
        Set-Content (Join-Path $app.Root 'config.toml') 'old'
        Install-Files $app (New-Files 'one' 'a.toml')
        Read-File 'config.toml' | Should -Be 'old'
        Read-File 'config.toml.new' | Should -Be 'one'
    }
    It 'keep their notes when the disk is full' {
        Install-Files $app (New-Files 'one' 'a.toml')
        Mock -ModuleName Wstack.Install Set-Content { [IO.File]::WriteAllText("$Path", ''); throw 'the disk is full' }
        { Install-Files $app (New-Files 'one' 'a.toml') } | Should -Throw 'the disk is full'
        (Get-FileNotes $app).Count | Should -Be 2
    }
    It 'stay when the notes are damaged' {
        Install-Files $app (New-Files 'one' 'a.toml')
        Set-Content (Join-Path $app.Root 'app\files.json') '{ "wall'
        Install-Files $app (New-Files 'two' 'a.toml')
        Read-File 'wall\a.toml' | Should -Be 'one'
    }
    It 'go again when the version that brought them does not work, but not what somebody has changed' {
        $first = New-Files 'one' 'a.toml'
        Install-Files $app $first
        $app.Brought.Clear()
        Install-Files $app (New-Files 'two' 'a.toml', 'b.toml', 'c.toml')
        Set-Content (Join-Path $app.Root 'wall\c.toml') 'mine'
        Remove-Brought $app
        Install-Files $app $first
        Join-Path $app.Root 'wall\b.toml' | Should -Not -Exist
        Read-File 'wall\a.toml' | Should -Be 'one'
        Read-File 'wall\c.toml' | Should -Be 'mine'
    }
}

Describe 'Rights' {
    BeforeAll {
        $app = New-App "Folders = @{ 'logs' = 'Users'; 'tls' = 'User'; 'placed\state' = 'Users'; 'placed\deep\state' = 'Users'; 'config.toml' = 'Users' }; Files = @{ 'config.toml' = 'default.toml' }" `
            "@{ Task = 'placed'; Exe = 'p.exe'; Place = 'placed' }"
        # As a folder in ProgramData is: its rights go on to everything in it.
        New-Item -ItemType Directory $app.Root | Out-Null
        & icacls.exe $app.Root /grant '*S-1-5-32-545:(OI)(CI)M' /Q | Out-Null
        Protect-Programs $app
        Grant-Folders $app
        $closed = 'S-1-5-18 FullControl', 'S-1-5-32-544 FullControl'
        $mine = ([Security.Principal.NTAccount]$me).Translate([Security.Principal.SecurityIdentifier]).Value
    }
    It 'lets users run the programs and write nothing beside them' {
        foreach ($name in 'app', 'placed') {
            Get-Rights (Join-Path $app.Root $name) | Should -Be ($closed + 'S-1-5-32-545 ReadAndExecute, Synchronize')
        }
    }
    It 'lets them write where the application says' {
        foreach ($name in 'logs', 'placed\state') {
            Get-Rights (Join-Path $app.Root $name) | Should -Contain 'S-1-5-32-545 Modify, Synchronize'
        }
    }
    It 'leaves a folder to one user' {
        $file = Join-Path $app.Root 'tls\token'
        Set-Content $file 'sealed'
        foreach ($path in $file, (Split-Path $file)) {
            Get-Rights $path | Should -Be ($closed + "$mine Modify, Synchronize" | Sort-Object)
        }
    }
    It 'makes no folder of a file, and lets them write it when it is there' {
        $file = Join-Path $app.Root 'config.toml'
        $file | Should -Not -Exist
        & icacls.exe $app.Root /remove:g '*S-1-5-32-545' /Q | Out-Null
        Set-Content $file 'x'
        Grant-Folders $app
        Get-Rights $file | Should -Contain 'S-1-5-32-545 Modify, Synchronize'
    }
    It 'lets them write the new one beside it as well, which a program may use to save its settings' {
        $file = Join-Path $app.Root 'config.toml.new'
        Set-Content $file 'x'
        & icacls.exe $file /inheritance:r /grant:r '*S-1-5-32-544:F' /Q | Out-Null
        Grant-Folders $app
        Get-Rights $file | Should -Contain 'S-1-5-32-545 Modify, Synchronize'
    }
    It 'takes a file of one user from whoever made it, also the new one beside it' {
        $one = New-App "Folders = @{ 'token.txt' = 'User' }; Files = @{ 'token.txt' = 'token.txt' }"
        New-Item -ItemType Directory $one.Root | Out-Null
        foreach ($name in 'token.txt', 'token.txt.new') {
            Set-Content (Join-Path $one.Root $name) 'x'
            & icacls.exe (Join-Path $one.Root $name) /setowner '*S-1-5-32-545' /Q | Out-Null
        }
        Grant-Folders $one
        foreach ($name in 'token.txt', 'token.txt.new') {
            $file = Join-Path $one.Root $name
            (Get-Acl $file).GetOwner([Security.Principal.SecurityIdentifier]).Value | Should -Be 'S-1-5-32-544'
            Get-Rights $file | Should -Be ($closed + "$mine Modify, Synchronize" | Sort-Object)
        }
    }
    It 'makes no folder of the new one when a program moves it away meanwhile' {
        $one = New-App "Folders = @{ 'config.toml' = 'Users' }; Files = @{ 'config.toml' = 'default.toml' }"
        New-Item -ItemType Directory $one.Root | Out-Null
        'config.toml', 'config.toml.new' | ForEach-Object { Set-Content (Join-Path $one.Root $_) 'x' }
        $global:beside = Join-Path $one.Root 'config.toml.new'
        Mock -ModuleName Wstack.Install Invoke-Icacls { Remove-Item $global:beside -ErrorAction SilentlyContinue }
        Grant-Folders $one
        $global:beside | Should -Not -Exist
    }
    It 'refuses a file that leads elsewhere' {
        $one = New-App "Folders = @{ 'config.toml' = 'Users' }"
        New-Item -ItemType Directory $one.Root | Out-Null
        $other = Join-Path $TestDrive 'other.txt'
        Set-Content $other 'x'
        New-Item -ItemType SymbolicLink -Path (Join-Path $one.Root 'config.toml') -Target $other | Out-Null
        { Grant-Folders $one } | Should -Throw '*is a link'
    }
    It 'takes what lay there from whoever made it, but not where they may write' {
        foreach ($name in 'app\9.9.9\update.ps1', 'placed\deep\lib.dll', 'placed\state\mine.txt', 'placed\deep\state\mine.txt') {
            $file = Join-Path $app.Root $name
            New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
            Set-Content $file 'x'
            & icacls.exe $file /grant '*S-1-5-32-545:F' /Q | Out-Null
            & icacls.exe $file /setowner '*S-1-5-32-545' /Q | Out-Null
        }
        Protect-Programs $app
        foreach ($name in 'app\9.9.9\update.ps1', 'placed\deep\lib.dll') {
            $file = Join-Path $app.Root $name
            Get-Rights $file | Should -Be ($closed + 'S-1-5-32-545 ReadAndExecute, Synchronize')
            (Get-Acl $file).GetOwner([Security.Principal.SecurityIdentifier]).Value | Should -Be 'S-1-5-32-544'
        }
        foreach ($name in 'placed\state\mine.txt', 'placed\deep\state\mine.txt') {
            Get-Rights (Join-Path $app.Root $name) | Should -Contain 'S-1-5-32-545 FullControl'
        }
    }
    It 'refuses a folder that leads elsewhere' {
        $link = Join-Path $TestDrive 'link'
        New-Item -ItemType Junction $link -Target (Join-Path $app.Root 'app') | Out-Null
        { Protect-Folder $link } | Should -Throw '*is a link*'
    }
}

Describe 'Files from elsewhere' {
    BeforeEach {
        $sum = '2C26B46B68FFC68FF99B453C1D30413413422D706483BFA0F98A5E886266E7AE'
        $app = New-App "Fetch = @(@{ File = 'tool.exe'; Url = 'https://x/tool'; Size = 3; Sha256 = '$($sum.ToLower())' })"
        New-Item -ItemType Directory (Join-Path $app.Root 'fetched') | Out-Null
        $file = Join-Path $app.Root 'fetched\tool.exe'
    }
    It 'are fetched once' {
        Mock -ModuleName Wstack.Install Save-Url { [IO.File]::WriteAllText($File, 'foo') }
        Receive-Files $app
        $file | Should -Not -Exist
        Complete-Files $app
        Get-Content $file | Should -Be 'foo'
        Receive-Files $app
        Should -Invoke -ModuleName Wstack.Install Save-Url -Times 1 -Exactly
    }
    It 'are there for the way back without the network' {
        Mock -ModuleName Wstack.Install Save-Url { [IO.File]::WriteAllText($File, 'foo') }
        [IO.File]::WriteAllText($file, 'bar')
        $old = New-App "Fetch = @(@{ File = 'tool.exe'; Url = 'https://x/gone'; Size = 3; Sha256 = '$((Get-FileHash $file).Hash)' })"
        $old.Root = $app.Root
        Receive-Files $app
        Complete-Files $app
        Get-Content $file | Should -Be 'foo'
        Receive-Files $old
        Complete-Files $old
        Get-Content $file | Should -Be 'bar'
        Should -Invoke -ModuleName Wstack.Install Save-Url -Times 1 -Exactly
        Remove-Leftovers $old '1.0.0' ''
        (Get-ChildItem (Join-Path $app.Root 'fetched')).Name | Should -Be 'tool.exe'
    }
    It 'are refused when they are something else' {
        Mock -ModuleName Wstack.Install Save-Url { [IO.File]::WriteAllText($File, 'bar') }
        { Receive-Files $app } | Should -Throw '*not the file that is wanted*'
        Get-ChildItem (Join-Path $app.Root 'fetched') | Should -BeNullOrEmpty
    }
}

Describe 'Tasks and firewall' {
    BeforeAll {
        $app = New-App "Update = @{ Release = 'https://x'; File = 'x-{version}.zip' }" `
            "@{ Task = 'server'; Exe = 'a.exe'; Arguments = '--root `"{root}`"'; Listens = 'LocalSubnet' }, @{ Task = 'placed'; Exe = 'p.exe'; Place = 'placed' }, @{ Task = 'icon'; Exe = 'i.exe'; Always = `$false }"
        foreach ($version in '1.2.3', '1.2.4') {
            New-Item -ItemType Directory (Get-VersionFolder $app $version) | Out-Null
            Set-Content (Join-Path (Get-VersionFolder $app $version) 'Wstack.Install.psm1') ''
        }
        Register-Version $app '1.2.3'
        function Get-Task([string]$Name) { Get-ScheduledTask -TaskPath '\wstack-test\' -TaskName $Name }
    }
    It 'runs a program at the logon of the user, without rights it does not need and without a time limit' {
        $task = Get-Task 'server'
        $task.Actions[0].Execute | Should -Be (Join-Path $app.Root 'app\1.2.3\a.exe')
        $task.Actions[0].Arguments | Should -Be "--root `"$($app.Root)`""
        $task.Triggers[0].CimClass.CimClassName | Should -Be 'MSFT_TaskLogonTrigger'
        "$($task.Principal.LogonType) $($task.Principal.RunLevel)" | Should -Be 'Interactive Limited'
        $task.Settings.ExecutionTimeLimit | Should -Be 'PT0S'
        $task.Settings.Priority | Should -Be 4
    }
    It 'brings it back within a minute, and starts nothing while it runs' {
        foreach ($name in 'server', 'placed') {
            $task = Get-Task $name
            @($task.Triggers).Count | Should -Be 2
            $task.Triggers[1].Repetition.Interval | Should -Be 'PT1M'
            $task.Triggers[1].Repetition.Duration | Should -BeNullOrEmpty
            "$($task.Settings.MultipleInstances)" | Should -Be 'IgnoreNew'
        }
        @((Get-Task 'icon').Triggers).Count | Should -Be 1
    }
    It 'runs one with a place of its own from there' {
        (Get-Task 'placed').Actions[0].Execute | Should -Be (Join-Path $app.Root 'placed\p.exe')
    }
    It 'looks for an update every hour, as the system' {
        $task = Get-Task 'update'
        $task.Actions[0].Arguments | Should -Match ([regex]::Escape("`"$($app.Root)\app\1.2.3\update.ps1`" -Root `"$($app.Root)`" -User `"$me`""))
        $task.Triggers[0].Repetition.Interval | Should -Be 'PT1H'
        $task.Principal.UserId | Should -Match 'SYSTEM|S-1-5-18'
    }
    It 'lets in only who it says, and only to one version' {
        Register-Version $app '1.2.4'
        $rule = @(Get-NetFirewallRule -Group 'wstack-test')
        $rule.Count | Should -Be 1
        ($rule | Get-NetFirewallAddressFilter).RemoteAddress | Should -Be 'LocalSubnet'
        ($rule | Get-NetFirewallApplicationFilter).Program | Should -Be (Join-Path $app.Root 'app\1.2.4\a.exe')
        "$($rule[0].Direction) $($rule[0].Action)" | Should -Be 'Inbound Allow'
    }
    It 'takes tasks away that are of another version or another installer' {
        $action = New-ScheduledTaskAction -Execute 'powershell.exe'
        Register-ScheduledTask -TaskPath '\wstack-test\' -TaskName 'watchdog' -Action $action | Out-Null
        Register-Version $app '1.2.3'
        @(Get-ScheduledTask -TaskPath '\wstack-test\').TaskName | Sort-Object | Should -Be @('icon', 'placed', 'server', 'update')
    }
    It 'takes one from before this part without the programs that it lacks, and without an update' {
        $folder = New-Item -ItemType Directory (Get-VersionFolder $app '1.0.0')
        Set-Content (Join-Path $folder 'a.exe') 'x'
        Register-Version (Read-Installed $app '1.0.0') '1.0.0'
        @(Get-ScheduledTask -TaskPath '\wstack-test\').TaskName | Should -Be 'server'
    }
}

Describe 'Wait-App' {
    BeforeAll {
        # Global, because the mocks run for the module.
        $global:answers = New-Object Collections.Queue
        Mock -ModuleName Wstack.Install Start-Sleep {}
        Mock -ModuleName Wstack.Install Invoke-RestMethod { $global:answers.Dequeue() }
    }
    It 'waits for this version, and for what the application says' {
        $app = New-App 'Works = { param($App, $Status) if ($Status.state -ne "on") { "state $($Status.state)" } }'
        foreach ($said in @('1.0.0', 'on'), @('1.0.1', 'starting'), @('1.0.1', 'on')) {
            $global:answers.Enqueue([pscustomobject]@{ version = $said[0]; state = $said[1] })
        }
        (Wait-App $app '1.0.1').state | Should -Be 'on'
        $global:answers.Count | Should -Be 0
    }
    It 'says why it waited in vain' {
        $app = New-App 'WaitS = 1; Works = { "it is dark" }'
        Mock -ModuleName Wstack.Install Invoke-RestMethod { [pscustomobject]@{ version = '1.0.1' } }
        { Wait-App $app '1.0.1' } | Should -Throw '*does not work after 1 s: it is dark'
    }
}

Describe 'Install-App' {
    BeforeEach {
        $app = New-App
        $bundle = Join-Path $TestDrive ([guid]::NewGuid())
        New-Item -ItemType Directory $bundle | Out-Null
        Copy-Item (Join-Path $PSScriptRoot '..\scripts\*') $bundle
        Set-Content (Join-Path $bundle 'app.ps1') "@{ Name = 'wstack-test'; Programs = @(@{ Task = 'server'; Exe = 'a.exe' }); Port = @{ Default = 8000 } }"
        Set-Content (Join-Path $bundle 'version.txt') '0.2.0'
        function Add-Exe { Set-Content (Join-Path $bundle 'a.exe') 'new' }
    }
    It 'refuses a bundle that lacks something before it touches anything' {
        { Install-App $bundle $app.Root $me } | Should -Throw '*has no a.exe*'
        $app.Root | Should -Not -Exist
    }
    It 'copies a new version while the one before still works, and the same one after the stop' {
        Add-Exe
        $global:order = New-Object Collections.Generic.List[string]
        Mock -ModuleName Wstack.Install Copy-Version { $global:order.Add('copy') }
        Mock -ModuleName Wstack.Install Stop-App { $global:order.Add('stop') }
        foreach ($name in 'Use-Version', 'Start-App', 'Wait-App') { Mock -ModuleName Wstack.Install $name {} }
        Install-App $bundle $app.Root $me
        Install-App $bundle $app.Root $me
        $global:order | Should -Be @('copy', 'stop', 'stop', 'copy')
    }
    It 'stops nothing when the new version cannot be copied' {
        Add-Exe
        Mock -ModuleName Wstack.Install Copy-Version { throw 'the disk is full' }
        Mock -ModuleName Wstack.Install Stop-App {}
        { Install-App $bundle $app.Root $me } | Should -Throw 'the disk is full'
        Should -Invoke -ModuleName Wstack.Install Stop-App -Times 0 -Exactly
        Get-Content (Join-Path $app.Root 'logs\install.log') -Raw | Should -Match 'nothing was stopped: the disk is full'
    }
    It 'refuses another build of the same version while one of the others runs from it' {
        Add-Exe
        Set-Content (Join-Path $bundle 'rec.exe') 'one'
        Set-Content (Join-Path $bundle 'app.ps1') "@{ Name = 'wstack-test'; Programs = @(@{ Task = 'server'; Exe = 'a.exe' }); Others = @('rec.exe'); Port = @{ Default = 8000 } }"
        foreach ($name in 'Use-Version', 'Start-App', 'Wait-App', 'Stop-App') { Mock -ModuleName Wstack.Install $name {} }
        Install-App $bundle $app.Root $me
        $global:recorder = Join-Path (Get-VersionFolder $app (Get-CurrentVersion $app)) 'rec.exe'
        Mock -ModuleName Wstack.Install Get-Ours { [pscustomobject]@{ Path = $global:recorder; Name = 'rec.exe'; Process = $null } }
        Install-App $bundle $app.Root $me
        Should -Invoke -ModuleName Wstack.Install Stop-App -Times 2 -Exactly
        Set-Content (Join-Path $bundle 'rec.exe') 'two'
        { Install-App $bundle $app.Root $me } | Should -Throw 'rec.exe*runs and is another one here*'
        Should -Invoke -ModuleName Wstack.Install Stop-App -Times 2 -Exactly
        Get-Content $global:recorder | Should -Be 'one'
    }
    It 'takes one of the others also out of what is fetched' {
        $with = New-App "Others = @('tool.exe', 'rec.exe'); Fetch = @(@{ File = 'tool.exe'; Url = 'https://x/tool'; Size = 3; Sha256 = 'aa' })"
        Add-Exe
        { Test-Bundle $with $bundle } | Should -Throw '*has no rec.exe*'
    }
    It 'starts what was stopped when even the way back fails' {
        Add-Exe
        Add-Version $app '0.1.0'
        Mock -ModuleName Wstack.Install Stop-App { throw 'it does not end' }
        Mock -ModuleName Wstack.Install Start-App {}
        { Install-App $bundle $app.Root $me } | Should -Throw 'it does not end'
        Should -Invoke -ModuleName Wstack.Install Start-App -Times 1 -Exactly
    }
    It 'starts everything again when it cannot even write its log' {
        Add-Exe
        Mock -ModuleName Wstack.Install Add-Content { throw 'the disk is full' }
        Mock -ModuleName Wstack.Install Stop-App { throw 'it does not end' }
        Mock -ModuleName Wstack.Install Start-App {}
        { Install-App $bundle $app.Root $me } | Should -Throw 'it does not end'
        Should -Invoke -ModuleName Wstack.Install Start-App -Times 1 -Exactly
    }
    It 'starts everything again when somebody breaks it off' {
        Add-Exe
        Mock -ModuleName Wstack.Install Stop-App {}
        Mock -ModuleName Wstack.Install Start-App {}
        # As with Ctrl+C, no catch sees it.
        Set-Content (Join-Path $bundle 'app.ps1') "@{ Name = 'wstack-test'; Programs = @(@{ Task = 'server'; Exe = 'a.exe' }); Port = @{ Default = 8000 }; Prepare = { break } }"
        $isOver = $false
        foreach ($once in 1) { Install-App $bundle $app.Root $me; $isOver = $true }
        $isOver | Should -BeFalse
        Should -Invoke -ModuleName Wstack.Install Start-App -Times 1 -Exactly
        Get-CurrentVersion $app | Should -Be ''
        Get-ScheduledTask -TaskPath '\wstack-test\' -TaskName 'resume' -ErrorAction SilentlyContinue | Should -BeNullOrEmpty
    }
    It 'does not blame a version when the one before does not work either' {
        Add-Exe
        Add-Version $app '0.1.0'
        Mock -ModuleName Wstack.Install Stop-App {}
        Mock -ModuleName Wstack.Install Start-App {}
        Mock -ModuleName Wstack.Install Wait-App { throw 'nobody is logged on' }
        { Install-App $bundle $app.Root $me } | Should -Throw 'nobody is logged on'
        Get-CurrentVersion $app | Should -Be '0.1.0'
        Join-Path $app.Root 'skip.txt' | Should -Not -Exist
    }
    Context 'an application that compares itself with how it was' {
        BeforeEach {
            Add-Exe
            Add-Version $app '0.1.0'
            $described = "@{ Name = 'wstack-test'; Programs = @(@{ Task = 'server'; Exe = 'a.exe' }); Port = @{ Default = 8000 }; WaitS = 1
                BeforeStop = { @{ heard = Test-Heard } }
                Works = { param(`$App, `$Status) if (`$App.Before -and `$App.Before.heard -and -not `$Status.heard) { 'it is not heard' } } }"
            foreach ($folder in $bundle, (Get-VersionFolder $app '0.1.0')) { Set-Content (Join-Path $folder 'app.ps1') $described }
            $global:runs = '0.1.0'
            $global:notHeard = @()
            function global:Test-Heard { $global:runs -notin $global:notHeard }
            foreach ($name in 'Protect-Programs', 'Grant-Folders', 'Register-Resume', 'Unregister-Own', 'Start-App') {
                Mock -ModuleName Wstack.Install $name {}
            }
            Mock -ModuleName Wstack.Install Use-Version { $global:runs = $Version }
            Mock -ModuleName Wstack.Install Get-Ours {
                $process = [pscustomobject]@{ Id = 1 } | Add-Member -PassThru ScriptMethod WaitForExit { $true }
                [pscustomobject]@{ Path = 'a.exe'; Name = 'a.exe'; Process = $process }
            }
            Mock -ModuleName Wstack.Install Invoke-RestMethod { [pscustomobject]@{ version = $global:runs; heard = Test-Heard } }
        }
        AfterEach { Remove-Item function:global:Test-Heard }
        It 'does not blame a version for what the one before cannot do any more either' {
            # Something outside of both went away meanwhile.
            Mock -ModuleName Wstack.Install Use-Version { $global:runs = $Version; $global:notHeard = '0.1.0', '0.2.0' }
            { Install-App $bundle $app.Root $me } | Should -Throw '*0.2.0*it is not heard'
            $log = Get-Content (Join-Path $app.Root 'logs/install.log') -Raw
            $log | Should -Match 'nor does the one before: .*0\.1\.0 .*it is not heard'
            $log | Should -Not -Match 'works again'
            Join-Path $app.Root 'skip.txt' | Should -Not -Exist
        }
        It 'skips one that cannot do what the one before can' {
            $global:notHeard = @('0.2.0')
            { Install-App $bundle $app.Root $me } | Should -Throw '*0.2.0*it is not heard'
            Get-Content (Join-Path $app.Root 'logs/install.log') -Raw | Should -Match '0\.1\.0 works again'
            Get-NotedVersion $app 'skip.txt' | Should -Be '0.2.0'
        }
    }
}

Describe 'Update' {
    BeforeAll { $app = New-App "Update = @{ Release = 'https://x'; File = 'x-{version}.zip'; Hours = 3, 5 }" }
    It 'goes only to a newer version that has not failed here' {
        Get-Reason $app '0.0.1' | Should -Be ''
        Add-Version $app '1.9.0'
        Get-Reason $app '1.10.0' | Should -Be ''
        Get-Reason $app '1.9.0' | Should -Match 'not older'
        Get-Reason $app '1.8.9' | Should -Match 'not older'
        Get-Reason $app 'latest' | Should -Match 'no version'
        Set-Skipped $app '1.10.0'
        Set-Skipped $app '1.9.5'
        Get-Reason $app '1.10.0' | Should -Match 'did not work'
        Get-Reason $app '1.10.1' | Should -Be ''
    }
    It 'does not take back that somebody has gone back by hand' {
        $app = New-App
        '1.0.0', '1.1.0', '1.0.0', '1.0.0' | ForEach-Object { Add-Version $app $_ }
        Get-Reason $app '1.1.0' | Should -Match 'gone back'
        Add-Version $app '1.1.0'
        Join-Path $app.Root 'skip.txt' | Should -Not -Exist
    }
    It 'has its hours' {
        2, 3, 4, 5 | ForEach-Object { Test-IsTime $app.Update $_ } | Should -Be @($false, $true, $true, $false)
        $app.Update.Hours = 23, 2
        22, 23, 1, 2 | ForEach-Object { Test-IsTime $app.Update $_ } | Should -Be @($false, $true, $true, $false)
    }
    It 'finds the sum of a file' {
        Get-Sum "aa  x.zip`r`nbb *y.zip`n" 'y.zip' | Should -Be 'bb'
        { Get-Sum 'aa  x.zip' 'z.zip' } | Should -Throw '*no sum for z.zip*'
    }
}
