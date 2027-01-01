# What install.ps1, uninstall.ps1 and update.ps1 do. app.ps1 beside them says for which application:
# see the README of wstack. Windows PowerShell 5.1, ASCII only.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# The groups that are in every Windows: the system, the administrators, the users.
$script:System = '*S-1-5-18'
$script:Admins = '*S-1-5-32-544'
$script:Users = '*S-1-5-32-545'
# The tasks that are ours and no program of the application.
$script:UpdateTask = 'update'
$script:EndTask = 'end'
$script:ResumeTask = 'resume'

# ---- The description ----

# A table with the keys of $Known alone: a word that is written wrongly must not be passed over.
function Read-Table($Table, [hashtable]$Known, [string]$Of) {
    if ($Table -isnot [Collections.IDictionary]) { throw "$Of is no table" }
    foreach ($key in $Table.Keys) {
        if (-not $Known.ContainsKey($key)) { throw "$Of has an unknown '$key'" }
    }
    $read = @{}
    foreach ($key in $Known.Keys) {
        $read[$key] = if ($Table.Contains($key)) { $Table[$key] } else { $Known[$key] }
        if ("$($read[$key])" -eq '!') { throw "$Of has no '$key'" }
    }
    [pscustomobject]$read
}

# The application that app.ps1 in $Folder describes. '!' is what it has to say itself.
function Read-App([string]$Folder, [string]$Root = '', [string]$User = '') {
    $app = Read-Table (& (Join-Path $Folder 'app.ps1')) -Of 'app.ps1' -Known @{
        Name = '!'; Folder = ''; Programs = '!'; Others = @(); Port = '!'; Folders = @{}; Files = @{}; Fetch = @()
        Update = $null; WaitS = 60; BeforeStop = $null; Prepare = $null; Works = $null
    }
    $app.Programs = @(foreach ($program in $app.Programs) {
        Read-Table $program -Of 'a program' -Known @{
            Task = '!'; Exe = '!'; Arguments = ''; Listens = ''; Place = ''; Stays = $false
            Always = $true; End = ''; GraceS = 0
        }
    })
    foreach ($program in $app.Programs) {
        if ($program.Task -in $script:UpdateTask, $script:EndTask, $script:ResumeTask) { throw "the task '$($program.Task)' is one of ours" }
        # Who is asked to end gets the time for it.
        if ($program.Stays -and $program.Place) { throw "$($program.Exe) cannot be replaced at its one place while it stays" }
        if ($program.End -and -not $program.GraceS) { $program.GraceS = 5 }
        if ($program.Exe -in $app.Others) { throw "$($program.Exe) has a task, so it is none of the Others" }
    }
    $app.Port = Read-Table $app.Port -Of 'Port' -Known @{ File = ''; Section = ''; Key = 'port'; Default = '!' }
    $app.Fetch = @(foreach ($file in $app.Fetch) {
        Read-Table $file -Of 'a file to fetch' -Known @{ File = '!'; Url = '!'; Size = '!'; Sha256 = '!' }
    })
    if ($app.Update) {
        $app.Update = Read-Table $app.Update -Of 'Update' -Known @{ Release = '!'; File = '!'; Hours = @(3, 5) }
    }
    if (-not $Root) { $Root = Join-Path $env:ProgramData $(if ($app.Folder) { $app.Folder } else { $app.Name }) }
    $app | Add-Member Root $Root.TrimEnd('\')
    $app | Add-Member User $User
    # What BeforeStop has said of the version that ran until now.
    $app | Add-Member Before $null
    # The files that an installation has laid down where there was none.
    $app | Add-Member Brought (New-Object Collections.Generic.List[string])
    $app
}

# As a version that is installed describes itself. One from before this part has no app.ps1: then it
# is this one's, without the programs that it lacks.
function Read-Installed($App, [string]$Version) {
    $folder = Get-VersionFolder $App $Version
    if (Test-Path (Join-Path $folder 'app.ps1')) { return Read-App $folder $App.Root $App.User }
    $old = $App.PSObject.Copy()
    $old.Programs = @($App.Programs | Where-Object { Test-Path (Join-Path $folder $_.Exe) })
    $old
}

# ---- Versions ----

# It never fails: with a full disk the way back is more important than the word about it.
function Write-InstallLog($App, [string]$Message) {
    $line = '{0:yyyy-MM-ddTHH:mm:ss} {1}' -f (Get-Date), $Message
    Write-Host $line
    try {
        $logs = Join-Path $App.Root 'logs'
        New-Item -ItemType Directory -Force $logs | Out-Null
        Add-Content -Path (Join-Path $logs 'install.log') -Value $line
    } catch {
        Write-Warning "that could not be written down: $($_.Exception.Message)"
    }
}

# A note of ours, whole or not at all: one that is cut off by a full disk would be worse than an old one.
function Set-Note($App, [string]$Name, [string]$Text) {
    $file = Join-Path $App.Root $Name
    Set-Content "$file.part" $Text -NoNewline -Encoding UTF8
    Move-Item "$file.part" $file -Force
}

function Get-VersionFolder($App, [string]$Version) { Join-Path $App.Root "app\$Version" }

# Whether a file of this version may be in use.
function Test-InUse($App, [string]$Version) {
    $under = "$(Get-VersionFolder $App $Version)\"
    (Get-CurrentVersion $App) -eq $Version -or
        @(Get-Ours $App | Where-Object { $_.Path.StartsWith($under, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0
}

function Get-BundleVersion([string]$Folder) {
    $version = "$(Get-Content (Join-Path $Folder 'version.txt') -Raw)".Trim()
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "'$version' in $Folder is no version" }
    $version
}

# A version that is noted in a file; '' when there is none, and when the note was damaged, as by a
# loss of power.
function Get-NotedVersion($App, [string]$Name) {
    $file = Join-Path $App.Root $Name
    $version = if (Test-Path $file) { "$(Get-Content $file -Raw -Encoding UTF8)".Trim() } else { '' }
    if ($version -match '^\d+\.\d+\.\d+$') { $version } else { '' }
}

function Get-CurrentVersion($App) { Get-NotedVersion $App 'current.txt' }

function Get-InstalledVersions($App) {
    $folders = Get-ChildItem (Join-Path $App.Root 'app') -Directory -ErrorAction SilentlyContinue
    @($folders | ForEach-Object Name | Where-Object { $_ -match '^\d+\.\d+\.\d+$' } | Sort-Object { [version]$_ })
}

# The version to go back to from $Version: the one that ran until now, or the newest one below it when
# the same version is installed again. A newer one that lies there did not work.
function Get-WayBack($App, [string]$Version) {
    $previous = Get-CurrentVersion $App
    if ($previous -and $previous -ne $Version) { return $previous }
    $others = @(Get-InstalledVersions $App | Where-Object { $_ -ne $Version })
    $below = @($others | Where-Object { [version]$_ -lt [version]$Version })
    "$(@(if ($below) { $below } else { $others }) | Select-Object -Last 1)"
}

# No update goes to a version up to the one in skip.txt: it did not work here, or somebody has gone
# back from it by hand.
function Set-Skipped($App, [string]$Version) {
    $until = Get-NotedVersion $App 'skip.txt'
    if (-not $until -or [version]$Version -gt [version]$until) {
        Set-Note $App 'skip.txt' $Version
    }
}

# After a successful start: this version is the current one.
function Complete-Install($App, [string]$Version) {
    $previous = Get-CurrentVersion $App
    $back = Get-WayBack $App $Version
    Set-Note $App 'current.txt' $Version
    if ($previous -and [version]$previous -gt [version]$Version) { Set-Skipped $App $previous }
    $until = Get-NotedVersion $App 'skip.txt'
    if ($until -and [version]$Version -ge [version]$until) { Remove-Item (Join-Path $App.Root 'skip.txt') }
    try {
        Remove-Leftovers $App $Version $back
    } catch {
        # It works, and the next installation tries again.
        Write-InstallLog $App "not everything old could be removed: $($_.Exception.Message)"
    }
}

# Removes the versions nobody needs: not these two, and nothing of them runs. And what was fetched for
# another version.
function Remove-Leftovers($App, [string]$Version, [string]$Back) {
    $running = @(Get-Ours $App | ForEach-Object { $_.Path })
    foreach ($old in Get-InstalledVersions $App | Where-Object { $_ -ne $Version -and $_ -ne $Back }) {
        $folder = Get-VersionFolder $App $old
        if ($running -like "$([Management.Automation.WildcardPattern]::Escape($folder))\*") { continue }
        Remove-Item $folder -Recurse -Force
        Write-InstallLog $App "removed the old version $old"
    }
    $names = @($App.Fetch | ForEach-Object File)
    Get-ChildItem (Join-Path $App.Root 'fetched') -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notin $names } | Remove-Item -Force
}

# ---- Files and rights ----

function Invoke-Icacls([string]$Path, [string[]]$Change) {
    $said = & icacls.exe $Path $Change /Q
    if ($LASTEXITCODE -ne 0) { throw "icacls ended with $LASTEXITCODE for ${Path}: $said" }
}

function New-OwnFolder([string]$Folder) {
    New-Item -ItemType Directory -Force $Folder | Out-Null
    # One that leads elsewhere would give that place away.
    if ((Get-Item $Folder -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "$Folder is a link" }
}

# Gives $Folder to the system and the administrators, and to $Others besides, whatever the folder
# above it allows.
function Protect-Folder([string]$Folder, [string[]]$Others = @()) {
    New-OwnFolder $Folder
    Invoke-Icacls $Folder '/setowner', $script:Admins
    Invoke-Icacls $Folder (@('/inheritance:r', '/grant:r', "$($script:System):(OI)(CI)F", "$($script:Admins):(OI)(CI)F") + $Others)
}

function Get-Sid([string]$User) {
    (New-Object Security.Principal.NTAccount $User).Translate([Security.Principal.SecurityIdentifier]).Value
}

# Takes what is in $Folder already from whoever made it: the owner of a file may always change its
# rights, whatever its folder allows. Not what is in $Except, where others may write.
function Reset-Content([string]$Folder, [string[]]$Except = @()) {
    foreach ($one in Get-ChildItem $Folder -Force | Where-Object { $_.FullName -notin $Except }) {
        $links = @($one) + @(if ($one.PSIsContainer) { Get-ChildItem $one.FullName -Recurse -Force }) |
            Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }
        if ($links) { throw "$($links[0].FullName) is a link" }
        # One with such a place further down is gone through by hand.
        $isAbove = @($Except | Where-Object { $_.StartsWith("$($one.FullName)\", [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0
        $deep = @(if (-not $isAbove) { '/T' })
        Invoke-Icacls $one.FullName (@('/setowner', $script:Admins) + $deep)
        Invoke-Icacls $one.FullName (@('/reset') + $deep)
        if ($isAbove) { Reset-Content $one.FullName $Except }
    }
}

# Where the programs lie, only administrators write: a task of the system runs what is there, and a
# library beside a program would be loaded with it. Users may run them.
function Protect-Programs($App) {
    $run = "$($script:Users):(OI)(CI)RX"
    # Nobody may rename what is in it: it has the rights that ProgramData gives, and no others.
    New-OwnFolder $App.Root
    Invoke-Icacls $App.Root '/setowner', $script:Admins
    Invoke-Icacls $App.Root '/reset'
    $open = @($App.Folders.Keys | ForEach-Object { Join-Path $App.Root $_ })
    $places = @($App.Programs | ForEach-Object Place | Where-Object { $_ } | Sort-Object -Unique)
    foreach ($name in @('app') + @(if ($App.Fetch) { 'fetched' }) + $places) {
        $folder = Join-Path $App.Root $name
        Protect-Folder $folder $run
        Reset-Content $folder $open
    }
}

# The programs run without the rights of an administrator, but the installer makes what they write.
# 'Users' lets every user of the computer write there, and 'User' the one of the desktop, and then
# nobody else may look into it.
function Grant-Folders($App) {
    # And the one that Install-Files lays beside a file: programs save through such a name themselves.
    $beside = @($App.Folders.Keys | Where-Object { -not $App.Folders.Contains("$_.new") -and (Test-Path (Join-Path $App.Root "$_.new") -PathType Leaf) } | ForEach-Object { "$_.new" })
    foreach ($name in @($App.Folders.Keys) + $beside) {
        $path = Join-Path $App.Root $name
        $isFile = Test-Path $path -PathType Leaf
        # A file that does not exist yet is laid down later, and this runs again. And a program that
        # saves just now has moved the one beside it away.
        if (-not $isFile -and ($name -in $beside -or (Test-IsFile $App $name))) { continue }
        if ($isFile -and ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "$path is a link" }
        $deep = if ($isFile) { '' } else { '(OI)(CI)' }
        switch ($App.Folders[$(if ($name -in $beside) { $name -replace '\.new$', '' } else { $name })]) {
            'Users' {
                if (-not $isFile) { New-OwnFolder $path }
                Invoke-Icacls $path '/grant', "$($script:Users):${deep}M"
            }
            'User' {
                $own = "*$(Get-Sid $App.User):${deep}M"
                if ($isFile) {
                    # Who owns a file may always open it again.
                    Invoke-Icacls $path '/setowner', $script:Admins
                    Invoke-Icacls $path '/inheritance:r', '/grant:r', "$($script:System):F", "$($script:Admins):F", $own
                } else {
                    Protect-Folder $path $own
                }
            }
            default { throw "'$_' for $name is neither 'Users' nor 'User'" }
        }
    }
}

# Whether $Name is a single file that comes with a version. It has an ending there.
function Test-IsFile($App, [string]$Name) { $App.Files.Contains($Name) -and [IO.Path]::GetExtension($Name) -ne '' }

function Get-Hash([string]$File) { (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash }

# Refuses the same version with other contents while one of its programs runs that is not stopped: the
# copy would end in the middle, between two builds.
function Test-Replaceable($App, [string]$Source, [string]$Version) {
    $names = @($App.Programs | Where-Object Stays | ForEach-Object Exe) + @($App.Others)
    $folder = Get-VersionFolder $App $Version
    foreach ($one in Get-Ours $App | Where-Object { $_.Name -in $names }) {
        $new = Join-Path $Source $one.Name
        if ($one.Path -ne (Join-Path $folder $one.Name) -or -not (Test-Path $new)) { continue }
        if ((Get-Hash $one.Path) -ne (Get-Hash $new)) {
            throw "$($one.Name) of $Version runs and is another one here; end it, or raise the version"
        }
    }
}

# Every version has a folder of its own, so the one before stays whole for the way back. A file that
# is there already may be in use and stays.
function Copy-Version($App, [string]$Source, [string]$Version) {
    $to = Get-VersionFolder $App $Version
    New-Item -ItemType Directory -Force $to | Out-Null
    $Source = (Resolve-Path $Source).Path.TrimEnd('\')
    # Going back by hand installs from there itself.
    if ($Source -eq (Resolve-Path $to).Path) { return }
    foreach ($file in Get-ChildItem $Source -File -Recurse) {
        $target = Join-Path $to $file.FullName.Substring($Source.Length + 1)
        if ((Test-Path -LiteralPath $target) -and (Get-Hash $target) -eq (Get-Hash $file.FullName)) { continue }
        New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
        Copy-Item -LiteralPath $file.FullName $target -Force
    }
}

# A program with a place of its own has the same path in every version.
function Copy-Placed($App, [string]$Version) {
    foreach ($program in $App.Programs | Where-Object Place) {
        $from = Join-Path (Get-VersionFolder $App $Version) $program.Exe
        $to = Get-ProgramPath $App $program $Version
        if ((Test-Path $to) -and (Get-Hash $to) -eq (Get-Hash $from)) { continue }
        Copy-Item $from $to -Force
    }
}

function Get-ProgramPath($App, $Program, [string]$Version) {
    $folder = if ($Program.Place) { Join-Path $App.Root $Program.Place } else { Get-VersionFolder $App $Version }
    Join-Path $folder $Program.Exe
}

# What we know of each file that belongs to people: 'laid', as we wrote it, and 'seen', what the last
# version brought. By their paths under the root.
function Get-FileNotes($App) {
    $notes = @{}
    $file = Join-Path $App.Root 'app\files.json'
    if (Test-Path $file) {
        try {
            $read = Get-Content $file -Raw -Encoding UTF8 | ConvertFrom-Json
            foreach ($one in $read.PSObject.Properties) { $notes[$one.Name] = @{ laid = "$($one.Value.laid)"; seen = "$($one.Value.seen)" } }
        } catch {
            # Without it every file counts as somebody's own, and none is lost.
            Write-InstallLog $App "the notes of the files cannot be read: $($_.Exception.Message)"
            $notes = @{}
        }
    }
    $notes
}

function Set-FileNotes($App, [hashtable]$Notes) {
    Set-Note $App 'app\files.json' ($Notes | ConvertTo-Json)
}

# The files that come with a version and belong to people afterwards, as pairs of the path under the
# root and the one they come from.
function Get-FilesOf($App, [string]$Folder) {
    foreach ($name in $App.Files.Keys) {
        $from = Join-Path $Folder $App.Files[$name]
        if (Test-Path $from -PathType Leaf) {
            [pscustomobject]@{ Name = $name; From = $from }
        } elseif (Test-Path $from) {
            $from = (Resolve-Path $from).Path.TrimEnd('\')
            foreach ($file in Get-ChildItem $from -File -Recurse) {
                [pscustomobject]@{ Name = Join-Path $name $file.FullName.Substring($from.Length + 1); From = $file.FullName }
            }
        }
    }
}

# The whole file or nothing of it, also with a full disk.
function Copy-Whole([string]$From, [string]$To) {
    New-Item -ItemType Directory -Force (Split-Path $To) | Out-Null
    Copy-Item -LiteralPath $From "$To.part" -Force
    Move-Item -LiteralPath "$To.part" $To -Force
}

# Lays one down where there is none, and where it is as we wrote it. What somebody has changed stays,
# and the new one lies beside it, once.
function Install-Files($App, [string]$Folder) {
    $notes = Get-FileNotes $App
    try {
        foreach ($file in @(Get-FilesOf $App $Folder)) {
            $to = Join-Path $App.Root $file.Name
            $new = Get-Hash $file.From
            $note = if ($notes.ContainsKey($file.Name)) { $notes[$file.Name] } else { @{ laid = ''; seen = '' } }
            $is = if (Test-Path -LiteralPath $to) { Get-Hash $to } else { '' }
            if ($is -eq $new) {
                $note.laid = $new
            } elseif (-not $is -or $is -eq $note.laid) {
                Copy-Whole $file.From $to
                $note.laid = $new
                if (-not $is) { $App.Brought.Add($file.Name) }
            } elseif ($note.seen -ne $new) {
                Copy-Whole $file.From "$to.new"
                Write-InstallLog $App "$($file.Name) was changed here and stays; the one of this version is $($file.Name).new"
            }
            $note.seen = $new
            $notes[$file.Name] = $note
        }
    } finally {
        # Also of those that were laid down before one that could not be.
        Set-FileNotes $App $notes
    }
}

# Takes away those that only a version that did not work has brought: the one before may not know
# them.
function Remove-Brought($App) {
    if (-not $App.Brought.Count) { return }
    $notes = Get-FileNotes $App
    foreach ($name in $App.Brought | Where-Object { $notes.ContainsKey($_) }) {
        $file = Join-Path $App.Root $name
        if ((Test-Path -LiteralPath $file) -and (Get-Hash $file) -eq $notes[$name].laid) {
            Remove-Item -LiteralPath $file
            $notes.Remove($name)
        }
    }
    Set-FileNotes $App $notes
}

# ---- Files from elsewhere ----

function Save-Url([string]$Url, [string]$File) {
    # Slowly: the sound or the picture of somebody may come over the same network card.
    & curl.exe --fail --silent --show-error --location --limit-rate 4M --max-time 1200 --output $File $Url
    if ($LASTEXITCODE -ne 0) { throw "$Url could not be fetched: curl ended with $LASTEXITCODE" }
}

function Test-Fetched($File, [string]$Path) {
    (Test-Path $Path) -and (Get-Item $Path).Length -eq $File.Size -and (Get-Hash $Path) -eq $File.Sha256
}

# Under its name with the sum behind it lies a file that waits for its version, or that the version
# before had.
function Get-Waiting([string]$To, [string]$Sum) { "$To.$($Sum.ToLower())" }

# Fetches what is not there yet. Nothing has to stop for it: a file that is in use is replaced later.
function Receive-Files($App) {
    foreach ($file in $App.Fetch) {
        $to = Join-Path $App.Root "fetched\$($file.File)"
        $waiting = Get-Waiting $to $file.Sha256
        if ((Test-Fetched $file $to) -or (Test-Fetched $file $waiting)) { continue }
        Write-InstallLog $App "fetching $($file.Url)"
        Save-Url $file.Url $waiting
        if (-not (Test-Fetched $file $waiting)) {
            Remove-Item $waiting -Force
            throw "$($file.Url) is not the file that is wanted"
        }
    }
}

# The one that was there is kept until the new version works: the way back needs no network.
function Complete-Files($App) {
    foreach ($file in $App.Fetch) {
        $to = Join-Path $App.Root "fetched\$($file.File)"
        if (Test-Fetched $file $to) { continue }
        if (Test-Path $to) { Move-Item $to (Get-Waiting $to (Get-Hash $to)) -Force }
        Move-Item (Get-Waiting $to $file.Sha256) $to -Force
    }
}

# ---- Programs ----

function Get-TaskPath($App) { "\$($App.Name)\" }

# Our processes: whatever lies under our folder, of any version. One that ends has no path any more,
# so each is looked at once.
function Get-Ours($App, [string]$Exe = '') {
    $under = "$($App.Root)\"
    foreach ($process in Get-Process) {
        $path = try { "$($process.Path)" } catch { '' }
        if (-not $path.StartsWith($under, [StringComparison]::OrdinalIgnoreCase)) { continue }
        if ($Exe -and (Split-Path $path -Leaf) -ne $Exe) { continue }
        [pscustomobject]@{ Path = $path; Name = Split-Path $path -Leaf; Process = $process }
    }
}

# A task in the session of the desktop user, because the graphics card, the sound and the windows
# belong to it, and without the rights of an administrator.
function Register-UserTask($App, [string]$Name, [string]$Exe, [string]$Arguments, $Triggers) {
    $what = @{ Execute = $Exe; WorkingDirectory = Split-Path $Exe }
    if ($Arguments) { $what.Argument = $Arguments }
    $task = @{
        TaskPath = Get-TaskPath $App
        TaskName = $Name
        Action = New-ScheduledTaskAction @what
        Principal = New-ScheduledTaskPrincipal -UserId $App.User -LogonType Interactive -RunLevel Limited
        # Priority 4 is the normal class: the default of a task is below normal.
        Settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -DontStopOnIdleEnd -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -Priority 4
    }
    if ($Triggers) { $task.Trigger = $Triggers }
    Register-ScheduledTask @task -Force | Out-Null
}

# A program that always runs recovers from its own errors. For the case that the whole process is
# gone, its task starts every minute as well, and IgnoreNew makes nothing of it while it runs. A script
# that looks would load PowerShell every minute, which holds up the sound of other programs.
function Register-Program($App, $Program, [string]$Version) {
    $triggers = @(New-ScheduledTaskTrigger -AtLogOn -User $App.User)
    if ($Program.Always) {
        $triggers += New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) -RepetitionInterval (New-TimeSpan -Minutes 1)
    }
    $arguments = $Program.Arguments.Replace('{root}', $App.Root)
    Register-UserTask $App $Program.Task (Get-ProgramPath $App $Program $Version) $arguments $triggers
    # The user may start it: a page can have a key for it, and its server is no administrator.
    $service = New-Object -ComObject Schedule.Service
    $service.Connect()
    $task = $service.GetFolder("\$($App.Name)").GetTask($Program.Task)
    $task.SetSecurityDescriptor($task.GetSecurityDescriptor(4) + "(A;;GRGX;;;$(Get-Sid $App.User))", 0)
}

# Turns the tasks on again when an installation never came to its end: the computer lost its power, or
# the window was closed. It is there only while one runs.
function Register-Resume($App) {
    $path = Get-TaskPath $App
    $command = "Get-ScheduledTask -TaskPath '$path' | Enable-ScheduledTask; " +
        "Get-ScheduledTask -TaskPath '$path' | Where-Object TaskName -notin '$script:UpdateTask', '$script:ResumeTask', '$script:EndTask' | Start-ScheduledTask; " +
        "Unregister-ScheduledTask -TaskPath '$path' -TaskName '$script:ResumeTask' -Confirm:`$false"
    $task = @{
        TaskPath = $path
        TaskName = $script:ResumeTask
        Action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -NonInteractive -Command `"$command`""
        Trigger = @((New-ScheduledTaskTrigger -AtStartup), (New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(30)))
        Principal = New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest
        Settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable
    }
    Register-ScheduledTask @task -Force | Out-Null
}

function Unregister-Own($App, [string]$Name) {
    Unregister-ScheduledTask -TaskPath (Get-TaskPath $App) -TaskName $Name -Confirm:$false -ErrorAction SilentlyContinue
}

function Register-Update($App, [string]$Version) {
    $script = Join-Path (Get-VersionFolder $App $Version) 'update.ps1'
    $arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{0}" -Root "{1}" -User "{2}"' -f $script, $App.Root, $App.User
    $task = @{
        TaskPath = Get-TaskPath $App
        TaskName = $script:UpdateTask
        Action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $arguments
        Trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(10) -RepetitionInterval (New-TimeSpan -Hours 1)
        Principal = New-ScheduledTaskPrincipal -UserId 'S-1-5-18' -LogonType ServiceAccount -RunLevel Highest
        Settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -StartWhenAvailable -ExecutionTimeLimit (New-TimeSpan -Minutes 60) -MultipleInstances IgnoreNew
    }
    Register-ScheduledTask @task -Force | Out-Null
}

# Lets the network reach the programs that listen: this version's, and the one of a version before
# that goes on.
function Set-Firewall($App, [string]$Version) {
    $before = @(Get-NetFirewallRule -Group $App.Name -ErrorAction SilentlyContinue)
    foreach ($program in $App.Programs | Where-Object Listens) {
        $paths = @(Get-ProgramPath $App $program $Version)
        if ($program.Stays) { $paths += @(Get-Ours $App $program.Exe | ForEach-Object Path) }
        foreach ($path in $paths | Sort-Object -Unique) {
            New-NetFirewallRule -Group $App.Name -DisplayName "$($App.Name) $($program.Task)" -Direction Inbound `
                -Action Allow -Profile Any -Program $path -RemoteAddress $program.Listens | Out-Null
        }
    }
    # Only now: what runs is never without a rule.
    if ($before) { $before | Remove-NetFirewallRule }
}

# Points the tasks and the firewall at one version. Other tasks of ours are of another version, or of
# the installer that was here before this one.
function Register-Version($App, [string]$Version) {
    Set-Firewall $App $Version
    foreach ($program in $App.Programs) { Register-Program $App $program $Version }
    $wanted = @($App.Programs | ForEach-Object Task) + $script:ResumeTask
    # A version from before this part has no such script.
    if ($App.Update -and (Test-Path (Join-Path (Get-VersionFolder $App $Version) 'Wstack.Install.psm1'))) {
        Register-Update $App $Version
        $wanted += $script:UpdateTask
    }
    Get-ScheduledTask -TaskPath (Get-TaskPath $App) -ErrorAction SilentlyContinue |
        Where-Object { $_.TaskName -notin $wanted } | Unregister-ScheduledTask -Confirm:$false
}

# Starts a program when it does not run. Its task may still be at its last run, and before that is
# over Windows does nothing.
function Start-Program($App, $Program) {
    if (Get-Ours $App $Program.Exe) { return }
    $task = @{ TaskPath = Get-TaskPath $App; TaskName = $Program.Task }
    $end = (Get-Date).AddSeconds(15)
    while ((Get-ScheduledTask @task).State -eq 'Running' -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 200 }
    Start-ScheduledTask @task
}

# Stop-App has turned the tasks off, and only those that were registered anew are on again.
function Start-App($App) {
    $tasks = @(Get-ScheduledTask -TaskPath (Get-TaskPath $App) -ErrorAction SilentlyContinue)
    if (-not $tasks) { return }
    $tasks | Enable-ScheduledTask | Out-Null
    foreach ($program in $App.Programs | Where-Object { $_.Task -in $tasks.TaskName }) { Start-Program $App $program }
}

# Asks a program to end, by starting it once more as its user with the words for it. An icon that is
# killed stays beside the clock until somebody moves the mouse over it.
function Request-End($App, $Program) {
    $one = Get-Ours $App $Program.Exe | Select-Object -First 1
    if (-not $one) { return }
    try {
        Register-UserTask $App $script:EndTask $one.Path $Program.End $null
        Start-ScheduledTask -TaskPath (Get-TaskPath $App) -TaskName $script:EndTask
    } catch {
        Write-InstallLog $App "$($Program.Exe) could not be asked to end: $($_.Exception.Message)"
    }
}

# Stops what runs, and waits until it is gone: until then its files are locked. The tasks go first,
# or they would start it again meanwhile. What stays is left alone, and so is what people have started
# by themselves of the others, unless -All.
function Stop-App($App, [switch]$All) {
    $staying = if ($All) { @() } else { @($App.Programs | Where-Object Stays) }
    $kept = @($staying | ForEach-Object Task) + $script:UpdateTask + $script:ResumeTask
    Get-ScheduledTask -TaskPath (Get-TaskPath $App) -ErrorAction SilentlyContinue |
        Where-Object { $_.TaskName -notin $kept } | Disable-ScheduledTask | Out-Null
    $names = @($staying | ForEach-Object Exe) + @(if (-not $All) { $App.Others })
    $ours = @(Get-Ours $App | Where-Object { $_.Name -notin $names })
    if (-not $ours) { return }
    if ($App.BeforeStop) {
        try {
            $App.Before = & $App.BeforeStop $App
        } catch {
            # It may hang, or be a version that does not know the question.
            Write-InstallLog $App "before the stop: $($_.Exception.Message)"
        }
    }
    foreach ($program in $App.Programs | Where-Object End) {
        if ($program.Exe -notin $names) { Request-End $App $program }
    }
    $began = Get-Date
    foreach ($one in $ours) {
        $grace = @($App.Programs | Where-Object Exe -EQ $one.Name | ForEach-Object GraceS) + 0 | Select-Object -First 1
        $left = [int][Math]::Max(0, ($began.AddSeconds($grace) - (Get-Date)).TotalMilliseconds)
        if ($one.Process.WaitForExit($left)) { continue }
        Write-InstallLog $App "stopping $($one.Name), process $($one.Process.Id)"
        Stop-Process -InputObject $one.Process -Force -ErrorAction SilentlyContinue
        if (-not $one.Process.WaitForExit(15000)) { throw "$($one.Name) $($one.Process.Id) does not end" }
    }
    Unregister-Own $App $script:EndTask
}

# The port of the page: a key in a file of settings, in a section or before the first one.
function Get-Port($App) {
    $file = if ($App.Port.File) { Join-Path $App.Root $App.Port.File } else { '' }
    if ($file -and (Test-Path $file)) {
        $section = ''
        foreach ($line in Get-Content $file) {
            if ($line -match '^\s*\[+([^\]]+)\]') { $section = $Matches[1].Trim() }
            elseif ($section -eq $App.Port.Section -and $line -match "^\s*$([regex]::Escape($App.Port.Key))\s*=\s*(\d+)") { return [int]$Matches[1] }
        }
    }
    [int]$App.Port.Default
}

function Get-Address($App, [string]$Path) { "http://127.0.0.1:$(Get-Port $App)$Path" }

# Waits until the program answers with this version, and the application says that it works. Returns
# what it says of itself.
function Wait-App($App, [string]$Version) {
    $end = (Get-Date).AddSeconds($App.WaitS)
    $last = 'no answer'
    while ((Get-Date) -lt $end) {
        try {
            $status = Invoke-RestMethod (Get-Address $App '/api/status') -TimeoutSec 3
            if ("$($status.version)" -ne $Version) {
                $last = "version $($status.version)"
            } else {
                $last = if ($App.Works) { "$(& $App.Works $App $status)" } else { '' }
                if (-not $last) { return $status }
            }
        } catch {
            $last = $_.Exception.Message
        }
        Start-Sleep -Milliseconds 500
    }
    throw "$($App.Name) $Version does not work after $($App.WaitS) s: $last"
}

# ---- The whole ----

# Has everything change to $Version, whose folder is there.
function Use-Version($App, [string]$Version) {
    Protect-Programs $App
    Copy-Placed $App $Version
    Complete-Files $App
    Install-Files $App (Get-VersionFolder $App $Version)
    Grant-Folders $App
    if ($App.Prepare) { & $App.Prepare $App | Out-Null }
    Register-Version $App $Version
}

# Before anything is touched.
function Test-Bundle($App, [string]$Source) {
    $needed = @($App.Programs | ForEach-Object Exe) + @($App.Files.Values) +
        @($App.Others | Where-Object { $_ -notin @($App.Fetch | ForEach-Object File) }) +
        'install.ps1', 'uninstall.ps1', 'update.ps1', 'Wstack.Install.psm1', 'app.ps1', 'version.txt'
    foreach ($name in $needed) {
        if (-not (Test-Path (Join-Path $Source $name))) { throw "$Source has no $name" }
    }
}

function Install-App([string]$Source, [string]$Root = '', [string]$User = '') {
    if (-not $User) { $User = (Get-CimInstance Win32_ComputerSystem).UserName }
    if (-not $User) { throw 'nobody is logged on at the desktop; say who with -User' }
    $app = Read-App $Source $Root $User
    Test-Bundle $app $Source
    $version = Get-BundleVersion $Source
    $previous = Get-CurrentVersion $app
    Write-InstallLog $app "installing $version for $User, before it: '$previous'"
    try {
        Protect-Programs $app
        Grant-Folders $app
        Receive-Files $app
        # While the one before still works, unless it is the same.
        $isInUse = Test-InUse $app $version
        if ($isInUse) { Test-Replaceable $app $Source $version } else { Copy-Version $app $Source $version }
    } catch {
        Write-InstallLog $app "$version is not installed, and nothing was stopped: $($_.Exception.Message)"
        throw
    }
    $running = $app
    $isStarted = $false
    try {
        try {
            Register-Resume $app
            Stop-App $app
            if ($isInUse) { Copy-Version $app $Source $version }
            Use-Version $app $version
            Start-App $app
            $status = Wait-App $app $version
            $isStarted = $true
        } catch {
            $why = $_
            # The next stop asks the version that does not work.
            $before = $app.Before
            Write-InstallLog $app "$version is not installed: $($why.Exception.Message)"
            if ($previous -and $previous -ne $version -and (Test-Path (Get-VersionFolder $app $previous))) {
                Write-InstallLog $app "going back to $previous"
                Stop-App $app
                Remove-Brought $app
                $old = Read-Installed $app $previous
                $old.Before = $before
                Receive-Files $old
                Use-Version $old $previous
                $running = $old
            }
            throw $why
        }
    } finally {
        # Whatever happened, also when somebody has pressed Ctrl+C: what was stopped runs again.
        if (-not $isStarted) { Start-App $running }
        Unregister-Own $app $script:ResumeTask
        if ($running -ne $app) { Confirm-WayBack $running $previous $version }
    }
    Complete-Install $app $version
    Write-InstallLog $app "$version is installed"
    $status
}

# When the one before works here, it is the version that does not, and not the moment (nobody is logged
# on, say): then no update tries it again.
function Confirm-WayBack($App, [string]$Version, [string]$Failed) {
    try {
        Wait-App $App $Version | Out-Null
        Write-InstallLog $App "$Version works again"
        Set-Skipped $App $Failed
    } catch {
        Write-InstallLog $App "nor does the one before: $($_.Exception.Message)"
    }
}

# Takes the application out of the computer. What is in its folder stays.
function Uninstall-App([string]$Source, [string]$Root = '') {
    $app = Read-App $Source $Root
    $path = Get-TaskPath $app
    # Whose programs they are: only this user can ask the icon to end.
    $task = Get-ScheduledTask -TaskPath $path -ErrorAction SilentlyContinue |
        Where-Object TaskName -EQ $app.Programs[0].Task
    $app.User = if ($task) { $task.Principal.UserId } else { $env:USERNAME }
    Stop-App $app -All
    Get-ScheduledTask -TaskPath $path -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$false
    Get-NetFirewallRule -Group $app.Name -ErrorAction SilentlyContinue | Remove-NetFirewallRule
    Write-InstallLog $app "removed the tasks and the firewall rules; $($app.Root) stays"
}

# ---- The update ----

# The hash of the file $Name in the text of a SHA256SUMS.
function Get-Sum([string]$Sums, [string]$Name) {
    foreach ($line in $Sums -split "`n") {
        $hash, $file = $line.Trim() -split '\s+\*?', 2
        if ($file -eq $Name) { return $hash }
    }
    throw "there is no sum for $Name"
}

# '' when $Version is to be installed now, and otherwise why not.
function Get-Reason($App, [string]$Version) {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { return "'$Version' is no version" }
    $current = Get-CurrentVersion $App
    if ($current -and [version]$Version -le [version]$current) { return "$current is not older than $Version" }
    $until = Get-NotedVersion $App 'skip.txt'
    if ($until -and [version]$Version -le [version]$until) { return "$until did not work here, or somebody has gone back from it" }
    ''
}

# The hours may go over midnight.
function Test-IsTime($Update, [int]$Hour) {
    $from, $to = $Update.Hours
    if ($from -le $to) { $Hour -ge $from -and $Hour -lt $to } else { $Hour -ge $from -or $Hour -lt $to }
}

# Installs the newest release when there is one. A task of the system runs it every hour; it changes
# something only in the hours that the application gives, or with -Now. A file update.off in the folder
# turns it off.
function Update-App([string]$Source, [string]$Root, [string]$User, [string]$Release = '', [switch]$Now) {
    $app = Read-App $Source $Root $User
    if (-not $app.Update) { throw 'app.ps1 has no Update' }
    if (Test-Path (Join-Path $app.Root 'update.off')) { return }
    if (-not $Now -and -not (Test-IsTime $app.Update (Get-Date).Hour)) { return }
    if (-not $Release) { $Release = $app.Update.Release }
    $folder = Join-Path $app.Root 'downloads'
    try {
        # The progress bar makes a download many times slower.
        $ProgressPreference = 'SilentlyContinue'
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $newest = Invoke-RestMethod $Release -UseBasicParsing -Headers @{ 'User-Agent' = 'wstack-install' } -TimeoutSec 30
        $version = "$($newest.tag_name)" -replace '^v', ''
        $reason = Get-Reason $app $version
        if ($reason) { Write-Host "nothing to update: $reason"; return }

        $name = $app.Update.File.Replace('{version}', $version)
        $from = @{}
        foreach ($asset in $newest.assets) { $from[$asset.name] = $asset.browser_download_url }
        foreach ($file in $name, 'SHA256SUMS') {
            if (-not $from.ContainsKey($file)) { throw "the release $version has no $file" }
        }
        # Nobody else may lay something between what was checked and what is run.
        Protect-Folder $folder
        Get-ChildItem $folder | Remove-Item -Recurse -Force
        $zip = Join-Path $folder $name
        $sums = Join-Path $folder 'SHA256SUMS'
        Save-Url $from['SHA256SUMS'] $sums
        Save-Url $from[$name] $zip
        if ((Get-Hash $zip) -ne (Get-Sum (Get-Content $sums -Raw) $name)) { throw "$name is not what the release says" }
        $bundle = Join-Path $folder 'bundle'
        Expand-Archive $zip $bundle
        # In a process of its own, because it has another version of this module.
        & powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $bundle 'install.ps1') `
            -Root $app.Root -User $app.User | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "$version was not installed" }
        Get-ChildItem $folder | Remove-Item -Recurse -Force
    } catch {
        Write-InstallLog $app "the update failed: $($_.Exception.Message)"
        throw
    }
}

Export-ModuleMember -Function *
