# Install script for meshc and meshpkg - the Mesh CLI tools (Windows)
# Usage: powershell -ExecutionPolicy ByPass -c "& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))"
# Agent: & ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1))) -Agent

param(
    [string]$Version = "",
    [switch]$Uninstall,
    [switch]$Yes,
    [switch]$Agent,
    [switch]$NoModifyPath,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'

$Repo = "hyperpush-org/mesh-lang"
$MeshHome = "$env:USERPROFILE\.mesh"
$BinDir = "$MeshHome\bin"
$LibDir = "$MeshHome\lib"
$VersionFile = "$MeshHome\version"

# --- Color output ---

function Use-Color {
    return ($InstallRequest.Mode -eq 'interactive' -and -not $env:NO_COLOR)
}

function Say {
    param([string]$Message)
    Write-Host $Message
}

function Say-Green {
    param([string]$Message)
    if (Use-Color) {
        Write-Host $Message -ForegroundColor Green
    } else {
        Write-Host $Message
    }
}

function Say-Red {
    param([string]$Message)
    if (Use-Color) {
        Write-Host $Message -ForegroundColor Red
    } else {
        Write-Host $Message
    }
}

function Show-ErrorMessage {
    param([string]$Message)
    foreach ($line in ($Message -split "`r?`n")) {
        if ($line -ne '') {
            Say-Red $line
        }
    }
}

function Fail-Installer {
    param([string]$Message)
    throw $Message
}

function Test-InstallerBool {
    param([string]$Value)
    if (-not $Value) { return $false }
    switch ($Value.ToLowerInvariant()) {
        '1' { return $true }
        'true' { return $true }
        'yes' { return $true }
        'on' { return $true }
        default { return $false }
    }
}

function Get-ReleaseApiUrl {
    if ($env:MESH_INSTALL_RELEASE_API_URL) {
        return $env:MESH_INSTALL_RELEASE_API_URL
    }
    return "https://api.github.com/repos/$Repo/releases/latest"
}

function Get-ReleaseBaseUrl {
    if ($env:MESH_INSTALL_RELEASE_BASE_URL) {
        return $env:MESH_INSTALL_RELEASE_BASE_URL.TrimEnd('/')
    }
    return "https://github.com/$Repo/releases/download"
}

function Get-DownloadTimeoutSec {
    $parsed = 0
    if ($env:MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC -and [int]::TryParse($env:MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC, [ref]$parsed) -and $parsed -gt 0) {
        return $parsed
    }
    return 120
}

function Test-StrictProofMode {
    return Test-InstallerBool $env:MESH_INSTALL_STRICT_PROOF
}

function Get-RequestHeaders {
    return @{ "User-Agent" = "mesh-installer" }
}

# --- Platform detection ---

function Detect-Architecture {
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    switch ($arch) {
        "X64" { return "x86_64" }
        default {
            Fail-Installer "error: Unsupported architecture: $arch`n  meshc currently supports x86_64 (64-bit) Windows only."
        }
    }
}

# --- Version management ---

function Get-LatestVersion {
    $releaseApiUrl = Get-ReleaseApiUrl
    try {
        $release = Invoke-RestMethod -UseBasicParsing -Uri $releaseApiUrl -Headers (Get-RequestHeaders) -TimeoutSec (Get-DownloadTimeoutSec)
    } catch {
        Fail-Installer "error: Failed to fetch release metadata.`n  URL: $releaseApiUrl"
    }

    $tagProperty = $release.PSObject.Properties['tag_name']
    $tagName = if ($tagProperty) { [string]$tagProperty.Value } else { '' }
    $version = $tagName -replace '^v', ''
    if (-not $version) {
        Fail-Installer "error: Release metadata did not contain tag_name.`n  URL: $releaseApiUrl"
    }

    return $version
}

function Check-UpdateNeeded {
    param([string]$TargetVersion)

    if (Test-Path $VersionFile) {
        $current = (Get-Content $VersionFile -Raw).Trim()
        if ($current -eq $TargetVersion) {
            Say-Green "meshc and meshpkg v$TargetVersion are already installed and up-to-date."
            return $false
        }
        Say "Updating meshc and meshpkg from v$current to v$TargetVersion..."
    }
    return $true
}

# --- Checksum verification ---

function Verify-Checksum {
    param(
        [string]$FilePath,
        [string]$Expected
    )

    $actual = (Get-FileHash -Path $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $Expected.ToLowerInvariant()) {
        Fail-Installer "error: Checksum verification failed.`n  archive:  $FilePath`n  expected: $Expected`n  actual:   $actual"
    }
    Say-Green "Verified SHA-256: $([System.IO.Path]::GetFileName($FilePath))"
}

function Get-ExpectedChecksum {
    param(
        [string]$ChecksumPath,
        [string]$ArchiveName
    )

    $namePattern = '^\S+\s+(?:\./)?' + [regex]::Escape($ArchiveName) + '\s*$'
    $line = Get-Content $ChecksumPath | Where-Object { $_ -cmatch $namePattern } | Select-Object -First 1
    if (-not $line) {
        return $null
    }

    $hash = ($line -split '\s+', 2)[0]
    if ($hash -notmatch '^[0-9A-Fa-f]{64}$') {
        return '__MALFORMED__'
    }

    return $hash
}

function Invoke-MeshDownload {
    param(
        [string]$Url,
        [string]$OutFile,
        [string]$FailureMessage
    )

    try {
        Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $OutFile -Headers (Get-RequestHeaders) -TimeoutSec (Get-DownloadTimeoutSec) | Out-Null
    } catch {
        Fail-Installer "$FailureMessage`n  URL: $Url`n  timeout: $(Get-DownloadTimeoutSec)s"
    }
}

# --- Uninstall ---

function Invoke-Uninstall {
    Say "Uninstalling meshc and meshpkg..."

    if (Test-Path $MeshHome) {
        Remove-Item -Recurse -Force $MeshHome
    }

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -and $userPath -like "*$BinDir*") {
        $parts = $userPath -split ';' | Where-Object { $_ -ne $BinDir -and $_ -ne "" }
        [Environment]::SetEnvironmentVariable("Path", ($parts -join ';'), "User")
    }

    Say-Green "meshc and meshpkg have been uninstalled."
}

# --- Install helpers ---

function Install-Binary {
    param(
        [string]$BinaryName,
        [string]$RequestedVersion,
        [string]$Target
    )

    $archive = "$BinaryName-v${RequestedVersion}-${Target}.zip"
    $baseUrl = Get-ReleaseBaseUrl
    $url = "$baseUrl/v${RequestedVersion}/$archive"
    $tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) "mesh-install-$([System.Guid]::NewGuid().ToString('N').Substring(0, 8))"
    $archivePath = Join-Path $tmpDir $archive
    $checksumUrl = "$baseUrl/v${RequestedVersion}/SHA256SUMS"
    $checksumPath = Join-Path $tmpDir "SHA256SUMS"
    New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

    try {
        Say "Downloading $BinaryName v$RequestedVersion ($Target)..."
        Invoke-MeshDownload -Url $url -OutFile $archivePath -FailureMessage "error: Failed to download $BinaryName v$RequestedVersion."

        try {
            Invoke-WebRequest -UseBasicParsing -Uri $checksumUrl -OutFile $checksumPath -Headers (Get-RequestHeaders) -TimeoutSec (Get-DownloadTimeoutSec) | Out-Null
        } catch {
            if (Test-StrictProofMode) {
                Fail-Installer "error: Could not download SHA256SUMS in staged-proof mode.`n  URL: $checksumUrl`n  timeout: $(Get-DownloadTimeoutSec)s"
            }
            Say "warning: Could not download SHA256SUMS, skipping checksum verification."
        }

        if (Test-Path $checksumPath) {
            $expectedHash = Get-ExpectedChecksum -ChecksumPath $checksumPath -ArchiveName $archive
            if ($expectedHash -eq '__MALFORMED__') {
                if (Test-StrictProofMode) {
                    Fail-Installer "error: SHA256SUMS contained a malformed checksum for $archive.`n  checksum file: $checksumPath`n  checksum URL:  $checksumUrl"
                }
                Say "warning: Malformed SHA256SUMS entry for $archive, skipping verification."
            } elseif ($expectedHash) {
                Verify-Checksum -FilePath $archivePath -Expected $expectedHash
            } else {
                if (Test-StrictProofMode) {
                    Fail-Installer "error: SHA256SUMS did not contain $archive.`n  checksum file: $checksumPath`n  checksum URL:  $checksumUrl"
                }
                Say "warning: Archive not found in SHA256SUMS, skipping verification."
            }
        }

        $extractDir = Join-Path $tmpDir 'extracted'
        try {
            Expand-Archive -Path $archivePath -DestinationPath $extractDir -Force
        } catch {
            Fail-Installer "error: Failed to extract $archive.`n  archive: $archivePath"
        }

        $sourceBinary = Get-ChildItem -Path $extractDir -Filter "$BinaryName.exe" -Recurse | Select-Object -First 1
        if (-not $sourceBinary) {
            Fail-Installer "error: $BinaryName.exe was not found after extracting $archive.`n  archive: $archivePath"
        }

        # meshc links programs against the runtime libraries shipped beside it.
        # Check the whole archive before replacing anything.
        $sourceLibs = @()
        if ($BinaryName -eq 'meshc') {
            foreach ($lib in @('mesh_rt.lib', 'mesh_test_rt.lib')) {
                $sourceLib = Get-ChildItem -Path $extractDir -Filter $lib -Recurse | Select-Object -First 1
                if (-not $sourceLib) {
                    Fail-Installer "error: $lib was not found after extracting $archive.`n  archive: $archivePath"
                }
                $sourceLibs += $sourceLib
            }
        }

        Say "Installing $BinaryName..."
        # Tell the guided installer that files are about to change.
        if ($Ui) { $Ui.State = 'partial' }
        New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
        Copy-Item -Path $sourceBinary.FullName -Destination (Join-Path $BinDir "$BinaryName.exe") -Force

        if ($sourceLibs) {
            Say 'Installing Mesh runtime libraries...'
            New-Item -ItemType Directory -Path $LibDir -Force | Out-Null
            foreach ($sourceLib in $sourceLibs) {
                Copy-Item -Path $sourceLib.FullName -Destination (Join-Path $LibDir $sourceLib.Name) -Force
            }
        }
    } finally {
        Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    }
}

# Refreshes Mesh skills installed earlier. Records whether the compiler has the
# skills command; published compilers before it do not.
function Update-MeshSkills {
    $meshc = Join-Path $BinDir 'meshc.exe'
    $InstallRequest.SkillsSupported = $true
    # Windows PowerShell represents captured native stderr as error records and
    # clears $? for them, so only the exit code shows whether refresh failed.
    $PSNativeCommandUseErrorActionPreference = $false
    $ErrorActionPreference = 'Continue'
    $global:LASTEXITCODE = $null
    $output = & $meshc skills refresh 2>&1
    $status = $global:LASTEXITCODE
    $ErrorActionPreference = 'Stop'

    $lines = ($output -join "`n") -split '\r?\n'
    # Published compilers predating skills report this specific Clap error.
    if ($status -eq 2 -and $lines -ccontains "error: unrecognized subcommand 'skills'") {
        $InstallRequest.SkillsSupported = $false
        return
    }
    if ($status -ne 0) {
        Fail-Installer (($lines + "error: Mesh skill refresh failed (exit $status).") -join "`n")
    }
    foreach ($line in $lines) {
        if ($line) { Say $line }
    }
}

function Invoke-SkillSetup {
    $meshc = Join-Path $BinDir 'meshc.exe'
    $global:LASTEXITCODE = $null
    & $meshc skills setup
    $status = $global:LASTEXITCODE
    if ($status -ne 0) {
        Fail-Installer "error: Mesh skill setup failed (exit $status)."
    }
}

function Invoke-SkillConfiguration {
    Say "Refreshing existing Mesh skills..."
    Update-MeshSkills
    if (-not $InstallRequest.SkillsSupported) {
        return
    }
    if ($InstallRequest.Mode -eq 'agent') {
        Say "Optional: run 'meshc skills setup --yes --target <agent>' separately."
    } else {
        Say "Optional: run 'meshc skills setup' to set up the Mesh skill for your coding tools."
    }
}

# --- Install ---

function Add-UserPath {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $userPath -or $userPath -notlike "*$BinDir*") {
        if ($userPath) {
            [Environment]::SetEnvironmentVariable('Path', "$BinDir;$userPath", 'User')
        } else {
            [Environment]::SetEnvironmentVariable('Path', $BinDir, 'User')
        }
    }
}

function Invoke-Install {
    param([string]$RequestedVersion, [string]$Target)

    if (Check-UpdateNeeded -TargetVersion $RequestedVersion) {
        Install-Binary -BinaryName 'meshc' -RequestedVersion $RequestedVersion -Target $Target
        Install-Binary -BinaryName 'meshpkg' -RequestedVersion $RequestedVersion -Target $Target

        New-Item -ItemType Directory -Path $MeshHome -Force | Out-Null
        Set-Content -Path $VersionFile -Value $RequestedVersion -NoNewline

        Say-Green "Installed meshc and meshpkg v$RequestedVersion to ~\.mesh\bin\"
    }

    if ($InstallRequest.Path -eq 'modify') {
        Say 'Configuring user PATH...'
        Add-UserPath
    } else {
        Say 'Skipping user PATH changes.'
    }
    Invoke-SkillConfiguration
    Say 'Current terminal: $env:Path = "$env:USERPROFILE\.mesh\bin;$env:Path"'
    Say "Next: run 'meshc --version' and 'meshpkg --version' to verify."
}

# --- Guided installer ---
# A usable console gets arrow-key prompts. Agent and unattended runs never
# reach this code and keep the plain, line-oriented output above.

function Test-WindowsHost {
    return ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT)
}

function Test-UnicodeConsole {
    if (Test-WindowsHost) {
        # Legacy console fonts lack these glyphs. Windows Terminal and editor
        # terminals have them.
        return [bool]($env:WT_SESSION -or $env:ConEmuTask -or $env:TERM_PROGRAM -eq 'vscode' -or
            $env:TERMINAL_EMULATOR -eq 'JetBrains-JediTerm' -or $env:TERM -eq 'xterm-256color' -or $env:TERM -eq 'alacritty')
    }
    $locale = @($env:LC_ALL, $env:LC_CTYPE, $env:LANG) | Where-Object { $_ } | Select-Object -First 1
    return [bool]($locale -match 'UTF-?8')
}

function New-UiState {
    $e = [string][char]27
    $ui = @{
        Esc = $e; Prev = 0; Prompt = ''; Step = ''; Latest = ''; Noun = 'Installation'
        State = 'none'; Finished = $false; Interrupted = $false; Spinner = $null; Shell = $null
        Reset = ''; Gray = ''; Green = ''; Red = ''; Yellow = ''; Strike = ''; Accent = ''; Badge = ''
    }
    if (Test-UnicodeConsole) {
        $ui.Bar = [string][char]0x2502
        $ui.Start = [string][char]0x250C
        $ui.End = [string][char]0x2514
        $ui.Active = [string][char]0x25C6
        $ui.Done = [string][char]0x25C7
        $ui.Cancel = [string][char]0x25A0
        $ui.Warn = [string][char]0x25B2
        $ui.On = [string][char]0x25CF
        $ui.Off = [string][char]0x25CB
        $ui.Spin = @([string][char]0x25D2, [string][char]0x25D0, [string][char]0x25D3, [string][char]0x25D1)
        # The spinner writes through [Console], which encodes with the console
        # code page, unlike Write-Host.
        if ([Console]::OutputEncoding.CodePage -ne 65001) { $ui.Spin = @('|', '/', '-', '\') }
    } else {
        $ui.Bar = '|'
        $ui.Start = '+'
        $ui.End = '+'
        $ui.Active = '*'
        $ui.Done = 'o'
        $ui.Cancel = 'x'
        $ui.Warn = '!'
        $ui.On = '>'
        $ui.Off = ' '
        $ui.Spin = @('|', '/', '-', '\')
    }
    if (Use-Color) {
        $ui.Reset = "$e[0m"
        $ui.Gray = "$e[90m"
        $ui.Green = "$e[32m"
        $ui.Red = "$e[31m"
        $ui.Yellow = "$e[33m"
        $ui.Strike = "$e[9m"
        # Mesh vermilion (#ff5a1f), with ink text on the badge. Windows 10
        # consoles and Windows Terminal draw 24-bit colour.
        if ((Test-WindowsHost) -or $env:COLORTERM -eq 'truecolor' -or $env:COLORTERM -eq '24bit') {
            $ui.Accent = "$e[38;2;255;90;31m"
            $ui.Badge = "$e[1;38;2;24;24;24;48;2;255;90;31m"
        } elseif ($env:TERM -like '*256color*') {
            $ui.Accent = "$e[38;5;202m"
            $ui.Badge = "$e[1;38;5;234;48;5;202m"
        } else {
            $ui.Accent = "$e[31m"
            $ui.Badge = "$e[1;30;41m"
        }
    }
    return $ui
}

function Write-Ui {
    param([string]$Text = '', [switch]$NoNewline)
    Write-Host $Text -NoNewline:$NoNewline
}

function Write-UiBar {
    Write-Ui "$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)"
}

function Write-UiOk {
    param([string]$Message, [string]$Detail = '')
    $text = "$($Ui.Green)$($Ui.Done)$($Ui.Reset)  $Message"
    if ($Detail) { $text += "  $($Ui.Gray)$Detail$($Ui.Reset)" }
    Write-Ui $text
}

function Write-UiRow {
    param([string]$Label, [string]$Value)
    Write-Ui ('{0}{1}{2}  {3}{4,-12}{5}{6}' -f $Ui.Gray, $Ui.Bar, $Ui.Reset, $Ui.Gray, $Label, $Ui.Reset, $Value)
}

# Each step is a command and a note, shown in two aligned columns.
function Write-UiCommands {
    param([object[]]$Steps)
    $width = ($Steps | ForEach-Object { $_[0].Length } | Measure-Object -Maximum).Maximum + 3
    foreach ($step in $Steps) {
        Write-Ui ("{0}{1}{2}  {3}{4}{5}{6}" -f $Ui.Gray, $Ui.Bar, $Ui.Reset, $step[0].PadRight($width), $Ui.Gray, $step[1], $Ui.Reset)
    }
}

function Write-UiWarnings {
    param([string[]]$Messages)
    foreach ($line in $Messages) {
        if ($line -like 'warning:*') {
            Write-Ui "$($Ui.Yellow)$($Ui.Warn)  $($line -replace '^warning: ', '')$($Ui.Reset)"
        }
    }
}

function Format-UiPath {
    param([string]$Path)
    if ($env:USERPROFILE -and $Path.StartsWith($env:USERPROFILE)) {
        return '~' + $Path.Substring($env:USERPROFILE.Length)
    }
    return $Path
}

# Draws lines over the previous frame and leaves the cursor below them.
function Show-UiFrame {
    param([string[]]$Lines)
    $e = $Ui.Esc
    $text = ''
    if ($Ui.Prev -gt 0) { $text = "`r$e[$($Ui.Prev)A$e[J" }
    Write-Ui ($text + ($Lines -join "`n"))
    $Ui.Prev = $Lines.Count
}

function Read-UiKey {
    # Ctrl-C arrives as a key here, so a prompt can cancel itself.
    $previous = [Console]::TreatControlCAsInput
    [Console]::TreatControlCAsInput = $true
    try {
        return [Console]::ReadKey($true)
    } finally {
        [Console]::TreatControlCAsInput = $previous
    }
}

function Get-UiKeyName {
    param([ConsoleKeyInfo]$Key)
    $code = [int]$Key.KeyChar
    if ($code -eq 3) { return 'interrupt' }
    if ($code -eq 4 -or $code -eq 26) { return 'cancel' }
    if (($Key.Modifiers -band [ConsoleModifiers]::Control) -and $Key.Key -eq [ConsoleKey]::C) { return 'interrupt' }
    if ($Key.Key -eq [ConsoleKey]::UpArrow -or $Key.KeyChar -ceq 'k') { return 'up' }
    if ($Key.Key -eq [ConsoleKey]::DownArrow -or $Key.KeyChar -ceq 'j') { return 'down' }
    if ($Key.Key -eq [ConsoleKey]::Enter) { return 'enter' }
    if ($Key.Key -eq [ConsoleKey]::Escape) { return 'cancel' }
    return 'other'
}

function Stop-UiPrompt {
    param([string]$KeyName)
    $Ui.Prompt = ''
    $Ui.Prev = 0
    $Ui.Interrupted = ($KeyName -eq 'interrupt')
    Stop-Wizard
}

function Show-UiSelect {
    param([string]$State, [int]$Choice, [string[]]$Options)
    if ($State -eq 'active') {
        $symbol = "$($Ui.Accent)$($Ui.Active)$($Ui.Reset)"
        $bar = "$($Ui.Accent)$($Ui.Bar)$($Ui.Reset)"
    } elseif ($State -eq 'submit') {
        $symbol = "$($Ui.Green)$($Ui.Done)$($Ui.Reset)"
        $bar = "$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)"
    } else {
        $symbol = "$($Ui.Red)$($Ui.Cancel)$($Ui.Reset)"
        $bar = "$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)"
    }
    $lines = @("$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)", "$symbol  $($Ui.Prompt)")
    for ($index = 1; $index -le $Options.Count; $index++) {
        $label, $hint = $Options[$index - 1] -split '\|', 2
        if ($State -eq 'active') {
            if ($index -eq $Choice) {
                $text = "$bar  $($Ui.Accent)$($Ui.On)$($Ui.Reset) $label"
                if ($hint) { $text += " $($Ui.Gray)($hint)$($Ui.Reset)" }
                $lines += $text
            } else {
                $lines += "$bar  $($Ui.Gray)$($Ui.Off) $label$($Ui.Reset)"
            }
        } elseif ($index -eq $Choice) {
            if ($State -eq 'submit') {
                $lines += "$bar  $($Ui.Gray)$label$($Ui.Reset)"
            } else {
                $lines += "$bar  $($Ui.Gray)$($Ui.Strike)$label$($Ui.Reset)"
            }
        }
    }
    if ($State -eq 'active') { $lines += "$($Ui.Accent)$($Ui.End)$($Ui.Reset)" }
    Show-UiFrame $lines
}

# Each option is "label" or "label|hint". Returns the chosen option's position.
function Read-UiSelect {
    param([string]$Title, [int]$Default, [string[]]$Options)
    $Ui.Prompt = $Title
    $choice = $Default
    while ($true) {
        Show-UiSelect 'active' $choice $Options
        $key = Get-UiKeyName (Read-UiKey)
        if ($key -eq 'up') {
            $choice = if ($choice -gt 1) { $choice - 1 } else { $Options.Count }
        } elseif ($key -eq 'down') {
            $choice = if ($choice -lt $Options.Count) { $choice + 1 } else { 1 }
        } elseif ($key -eq 'enter') {
            break
        } elseif ($key -eq 'cancel' -or $key -eq 'interrupt') {
            Show-UiSelect 'cancel' $choice $Options
            Stop-UiPrompt $key
        }
    }
    Show-UiSelect 'submit' $choice $Options
    $Ui.Prompt = ''
    $Ui.Prev = 0
    return $choice
}

# Check returns an error for a rejected answer. Format returns the text shown
# once the answer is accepted.
function Read-UiText {
    param([string]$Title, [string]$Hint, [scriptblock]$Check, [scriptblock]$Format)
    $e = $Ui.Esc
    $Ui.Prompt = $Title
    $value = ''
    $problem = ''
    while ($true) {
        if ($problem) {
            Show-UiFrame @("$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)", "$($Ui.Yellow)$($Ui.Warn)$($Ui.Reset)  $Title",
                "$($Ui.Yellow)$($Ui.Bar)$($Ui.Reset)  $value", "$($Ui.Yellow)$($Ui.End)  $problem$($Ui.Reset)")
        } else {
            Show-UiFrame @("$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)", "$($Ui.Accent)$($Ui.Active)$($Ui.Reset)  $Title",
                "$($Ui.Accent)$($Ui.Bar)$($Ui.Reset)  $value", "$($Ui.Accent)$($Ui.End)$($Ui.Reset)  $($Ui.Gray)$Hint$($Ui.Reset)")
        }
        # Type on the input line, between the title and the hint.
        Write-Ui "$e[2A$e[$(4 + $value.Length)G$e[?25h" -NoNewline
        $Ui.Prev = 2
        $key = Read-UiKey
        Write-Ui "$e[?25l" -NoNewline
        $name = Get-UiKeyName $key
        if ($name -eq 'enter') {
            $problem = & $Check $value
            if (-not $problem) { break }
        } elseif ($name -eq 'cancel' -or $name -eq 'interrupt') {
            Show-UiFrame @("$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)", "$($Ui.Red)$($Ui.Cancel)$($Ui.Reset)  $Title")
            Stop-UiPrompt $name
        } elseif ($key.Key -eq [ConsoleKey]::Backspace) {
            if ($value) { $value = $value.Substring(0, $value.Length - 1) }
            $problem = ''
        } elseif (-not [char]::IsControl($key.KeyChar) -and
            -not ($key.Modifiers -band ([ConsoleModifiers]::Control -bor [ConsoleModifiers]::Alt))) {
            $value += $key.KeyChar
            $problem = ''
        }
    }
    Show-UiFrame @("$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)", "$($Ui.Green)$($Ui.Done)$($Ui.Reset)  $Title",
        "$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)  $($Ui.Gray)$(& $Format $value)$($Ui.Reset)")
    $Ui.Prompt = ''
    $Ui.Prev = 0
    return $value
}

function Start-UiSpinner {
    param([string]$Message)
    $Ui.Step = $Message
    $spinner = @{ State = [hashtable]::Synchronized(@{ Run = $true }); Shell = $null; Handle = $null }
    try {
        # One background runspace serves every step; opening one is slow on 5.1.
        if (-not $Ui.Shell) {
            $Ui.Shell = [powershell]::Create([System.Management.Automation.Runspaces.InitialSessionState]::CreateDefault2())
        }
        $shell = $Ui.Shell
        $shell.Commands.Clear()
        [void]$shell.AddScript({
            param($State, $Frames, $Accent, $Reset, $Message)
            $e = [string][char]27
            $index = 0
            while ($State.Run) {
                [Console]::Write("`r$e[K$Accent$($Frames[$index % $Frames.Count])$Reset  $Message")
                $index++
                [System.Threading.Thread]::Sleep(80)
            }
        })
        [void]$shell.AddArgument($spinner.State).AddArgument($Ui.Spin).AddArgument($Ui.Accent).AddArgument($Ui.Reset).AddArgument($Message)
        $spinner.Handle = $shell.BeginInvoke()
        $spinner.Shell = $shell
    } catch {
        # Without a background runspace, show the step without animation.
        Write-Ui "$($Ui.Accent)$($Ui.Spin[0])$($Ui.Reset)  $Message" -NoNewline
    }
    $Ui.Spinner = $spinner
}

function Stop-UiSpinner {
    $spinner = $Ui.Spinner
    if (-not $spinner) { return }
    $Ui.Spinner = $null
    $spinner.State.Run = $false
    if ($spinner.Shell) {
        try { [void]$spinner.Shell.EndInvoke($spinner.Handle) } catch { }
    }
    Write-Ui "`r$($Ui.Esc)[K" -NoNewline
}

# Runs a script block behind a spinner and returns its messages. A failure marks
# the step and rethrows to the installer's error handling.
function Invoke-UiTask {
    param([string]$Message, [scriptblock]$Action)
    Start-UiSpinner $Message
    try {
        $taskOutput = @(& $Action 6>&1 2>&1 | ForEach-Object { "$_" })
    } catch {
        Stop-UiSpinner
        Write-Ui "$($Ui.Red)$($Ui.Cancel)  $Message$($Ui.Reset)"
        throw
    }
    Stop-UiSpinner
    $Ui.Step = ''
    return , $taskOutput
}

function Find-UiLatest {
    Write-UiBar
    $found = Invoke-UiTask 'Finding the latest Mesh release' { Get-LatestVersion }
    $Ui.Latest = [string]($found | Select-Object -Last 1)
    Write-Ui "$($Ui.Esc)[1A`r$($Ui.Esc)[J" -NoNewline
}

function Get-InstalledVersion {
    if (Test-Path $VersionFile) {
        return [string](Get-Content $VersionFile -Raw).Trim()
    }
    return ''
}

function Show-UiPlan {
    $version = $InstallRequest.Version
    $installed = Get-InstalledVersion
    $notes = @()
    if ($version -eq $Ui.Latest) { $notes += 'latest' }
    if ($installed -eq $version) {
        $notes += 'already installed'
    } elseif ($installed) {
        $notes += "replaces v$installed"
    }
    $suffix = if ($notes) { "  $($Ui.Gray)$($notes -join ', ')$($Ui.Reset)" } else { '' }
    $path = if ($InstallRequest.Path -eq 'modify') { 'Add ~\.mesh\bin' } else { 'Leave unchanged' }
    $skills = if ($InstallRequest.Skills -eq 'setup') { 'Refresh, then run meshc skills setup' } else { 'Refresh existing Mesh skills' }

    Write-UiBar
    Write-Ui "$($Ui.Gray)$($Ui.Done)$($Ui.Reset)  Install plan"
    Write-UiRow 'Version' "v$version$suffix"
    Write-UiRow 'Platform' $InstallRequest.Platform
    Write-UiRow 'Location' "$(Format-UiPath $BinDir), $(Format-UiPath $LibDir)"
    Write-UiRow 'User PATH' $path
    Write-UiRow 'Skills' $skills
}

function Invoke-UiCustomize {
    $current = $InstallRequest.Version
    $answer = Read-UiText 'Version' "Enter keeps v$current. Type latest or a release like 0.1.12." {
        param($Value)
        if ($Value -ceq '' -or $Value -ceq 'latest' -or (Test-Version ($Value -creplace '^v(?=[0-9])', ''))) {
            return ''
        }
        return 'Enter a release version like 0.1.12, or latest'
    } {
        param($Value)
        if ($Value -ceq '') { return "v$current" }
        if ($Value -ceq 'latest') { return 'latest' }
        return 'v' + ($Value -creplace '^v(?=[0-9])', '')
    }
    if ($answer -ceq 'latest') {
        if (-not $Ui.Latest) { Find-UiLatest }
        $InstallRequest.Version = $Ui.Latest
    } elseif ($answer) {
        $InstallRequest.Version = $answer -creplace '^v(?=[0-9])', ''
    }

    if (-not $NoModifyPath) {
        $default = if ($InstallRequest.Path -eq 'modify') { 1 } else { 2 }
        $choice = Read-UiSelect 'Add Mesh to your user PATH?' $default @(
            'Yes|new terminals will find meshc', 'No|you will add ~\.mesh\bin yourself')
        $InstallRequest.Path = if ($choice -eq 1) { 'modify' } else { 'skip' }
    }

    $default = if ($InstallRequest.Skills -eq 'setup') { 2 } else { 1 }
    $choice = Read-UiSelect 'Set up the Mesh skill for your coding agents?' $default @(
        'Not now|refresh skills you already have', 'Yes|run meshc skills setup after installing')
    $InstallRequest.Skills = if ($choice -eq 2) { 'setup' } else { 'refresh' }
}

function Invoke-GuidedUninstall {
    $Ui.Noun = 'Uninstall'
    $choice = Read-UiSelect 'Remove Mesh from this computer?' 2 @(
        'Remove|deletes ~\.mesh and its user PATH entry', 'Keep Mesh')
    if ($choice -ne 1) { Stop-Wizard }
    $Ui.State = 'partial'
    Write-UiBar
    $null = Invoke-UiTask 'Removing Mesh' { Invoke-Uninstall }
    Write-UiOk 'Removed ~\.mesh and its user PATH entry'
    Write-UiBar
    Write-Ui "$($Ui.Gray)$($Ui.End)$($Ui.Reset)  Mesh has been uninstalled."
    Write-Ui ''
    $Ui.Finished = $true
}

function Invoke-GuidedInstall {
    $version = $InstallRequest.Version
    $target = $InstallRequest.Platform
    Write-UiBar
    if ((Get-InstalledVersion) -eq $version) {
        Write-UiOk "Mesh v$version is already installed"
    } else {
        foreach ($bin in @('meshc', 'meshpkg')) {
            $messages = Invoke-UiTask "Downloading $bin v$version" {
                Install-Binary -BinaryName $bin -RequestedVersion $version -Target $target
            }
            $verified = if ($messages -match '^Verified SHA-256:') { 'SHA-256 verified' } else { '' }
            Write-UiOk "Installed $bin v$version" $verified
            Write-UiWarnings $messages
        }
        New-Item -ItemType Directory -Path $MeshHome -Force | Out-Null
        Set-Content -Path $VersionFile -Value $version -NoNewline
    }

    if ($InstallRequest.Path -eq 'modify') {
        $Ui.State = 'partial'
        $null = Invoke-UiTask 'Adding Mesh to your user PATH' { Add-UserPath }
        Write-UiOk 'Added ~\.mesh\bin to your user PATH'
    }

    $messages = Invoke-UiTask 'Refreshing Mesh skills' { Update-MeshSkills }
    if ($InstallRequest.SkillsSupported) {
        Write-UiOk 'Refreshed Mesh skills'
        foreach ($line in $messages) {
            if ($line) { Write-Ui "$($Ui.Gray)$($Ui.Bar)  $line$($Ui.Reset)" }
        }
    } else {
        Write-UiOk 'Skipped Mesh skills' 'this compiler has no skills command'
    }

    $Ui.State = 'installed'
    if ($InstallRequest.Skills -eq 'setup' -and $InstallRequest.SkillsSupported) {
        Write-UiBar
        Write-Ui "$($Ui.Accent)$($Ui.Active)$($Ui.Reset)  Mesh skill setup"
        Write-Ui "$($Ui.Esc)[?25h" -NoNewline
        Invoke-SkillSetup
        Write-Ui "$($Ui.Esc)[?25l" -NoNewline
    }

    $steps = @()
    if (@($env:Path -split [IO.Path]::PathSeparator) -notcontains $BinDir) {
        $note = if ($InstallRequest.Path -eq 'modify') { 'needed in this terminal only' } else { 'add ~\.mesh\bin to your user PATH' }
        $steps += , @('$env:Path = "$env:USERPROFILE\.mesh\bin;$env:Path"', $note)
    }
    $steps += , @('meshc --version', 'check the install')
    if ($InstallRequest.Skills -ne 'setup' -and $InstallRequest.SkillsSupported) {
        $steps += , @('meshc skills setup', 'add the Mesh skill to coding agents')
    }
    Write-UiBar
    Write-Ui "$($Ui.Gray)$($Ui.Done)$($Ui.Reset)  Next steps"
    Write-UiCommands $steps
    Write-UiBar
    Write-Ui "$($Ui.Gray)$($Ui.End)$($Ui.Reset)  Mesh v$version is ready."
    Write-Ui ''
    $Ui.Finished = $true
}

function Invoke-Guided {
    Write-Ui ''
    Write-Ui "$($Ui.Gray)$($Ui.Start)$($Ui.Reset)  $($Ui.Badge) Mesh $($Ui.Reset)  Toolchain installer"
    if ($InstallRequest.Action -eq 'uninstall') {
        Invoke-GuidedUninstall
        return
    }

    $arch = Detect-Architecture
    $InstallRequest.Platform = "${arch}-pc-windows-msvc"
    if (-not $InstallRequest.Version -or $InstallRequest.Version -eq 'latest') {
        Find-UiLatest
        $InstallRequest.Version = $Ui.Latest
    }
    if (-not (Test-Version $InstallRequest.Version)) {
        Fail-Installer "error: Invalid release version: $($InstallRequest.Version)"
    }

    while ($true) {
        Show-UiPlan
        $choice = Read-UiSelect "Install Mesh v$($InstallRequest.Version)?" 1 @('Install', 'Customize|version, PATH, skills', 'Cancel')
        if ($choice -eq 1) { break }
        if ($choice -eq 2) { Invoke-UiCustomize } else { Stop-Wizard }
    }
    Invoke-GuidedInstall
}

function Write-UiCancelled {
    Write-UiBar
    $end = "$($Ui.Gray)$($Ui.End)$($Ui.Reset)"
    switch ($Ui.State) {
        'installed' { Write-Ui "$end  Skill setup stopped. Mesh v$($InstallRequest.Version) is installed." }
        'partial' { Write-Ui "$end  $($Ui.Noun) stopped. Run the installer again to finish." }
        default { Write-Ui "$end  $($Ui.Noun) cancelled. No changes made." }
    }
    Write-Ui ''
}

function Write-UiFailure {
    param([string]$Message)
    Stop-UiSpinner
    foreach ($line in ($Message -split "`r?`n")) {
        if ($line) { Write-Ui "$($Ui.Gray)$($Ui.Bar)$($Ui.Reset)  $($Ui.Red)$line$($Ui.Reset)" }
    }
    Write-UiBar
    switch ($Ui.State) {
        'installed' { $outcome = "Skill setup failed. Mesh v$($InstallRequest.Version) is installed." }
        'partial' { $outcome = "$($Ui.Noun) did not finish. Run the installer again." }
        default { $outcome = "$($Ui.Noun) failed. No changes made." }
    }
    Write-Ui "$($Ui.Red)$($Ui.End)  $outcome$($Ui.Reset)"
    Write-Ui ''
}

# --- Install request ---

function Test-Terminal {
    if ($Host.Name -ne 'ConsoleHost' -or $env:CI -or $env:TERM -eq 'dumb') { return $false }
    if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) { return $false }
    # The guided installer draws with escape sequences.
    if ($Host.UI.SupportsVirtualTerminal -eq $false) { return $false }
    foreach ($arg in [Environment]::GetCommandLineArgs()) {
        if ($arg -match '^[-/](?:non|noni|nonin|nonint|noninte|noninter|nonintera|noninterac|noninteract|noninteracti|noninteractiv|noninteractive)$') {
            return $false
        }
    }
    return $true
}

function Test-Version {
    param([string]$Value)
    return ($Value -cmatch '^[a-zA-Z0-9][a-zA-Z0-9.+_-]*\z')
}

function Stop-Wizard {
    throw [System.OperationCanceledException]::new('Installation cancelled. No changes made.')
}

function Show-Usage {
    Say 'Mesh installer (Windows)'
    Say ''
    Say 'Usage: install.ps1 [OPTIONS]'
    Say ''
    Say 'Options:'
    Say '  -Version VERSION  Install a specific version (default: latest)'
    Say '  -Uninstall        Remove meshc and meshpkg and clean up PATH changes'
    Say '  -Yes              Accept defaults and skip interactive prompts'
    Say '  -Agent            Same defaults as -Yes; plain output, no prompts'
    Say '  -NoModifyPath     Install without changing user PATH configuration'
    Say '  -Help             Show this help message'
    Say ''
    Say 'In a console, choose options with the arrow keys and Enter.'
    Say 'Otherwise, the installer uses defaults.'
    Say ''
    Say 'Agent: & ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1))) -Agent'
}

# --- Main ---

if ($Help) {
    Show-Usage
    $global:LASTEXITCODE = 0
    return
}

$InstallRequest = @{
    Action = if ($Uninstall) { 'uninstall' } else { 'install' }
    Version = $Version
    Mode = if ($Agent) { 'agent' } elseif ($Yes -or -not (Test-Terminal)) { 'unattended' } else { 'interactive' }
    Path = if ($NoModifyPath) { 'skip' } else { 'modify' }
    Skills = 'refresh'
    SkillsSupported = $true
    Platform = ''
}
$Ui = $null

$previousNoColor = $env:NO_COLOR
$previousProgressPreference = $ProgressPreference
# Module cmdlets such as Expand-Archive read the global preference, not this one.
$previousGlobalProgressPreference = $global:ProgressPreference
$ProgressPreference = 'SilentlyContinue'
$global:ProgressPreference = 'SilentlyContinue'
if ($Agent) { $env:NO_COLOR = '1' }

try {
    if ($Version -and -not (Test-Version $Version)) {
        Fail-Installer 'error: -Version requires a valid release version'
    }
    if ($Uninstall -and $NoModifyPath) {
        Fail-Installer 'error: -NoModifyPath applies only to installation'
    }
    $InstallRequest.Version = $InstallRequest.Version -creplace '^v(?=[0-9])', ''
    try {
        if ($InstallRequest.Mode -eq 'interactive') {
            $Ui = New-UiState
            Write-Ui "$($Ui.Esc)[?25l" -NoNewline
            Invoke-Guided
        } elseif ($InstallRequest.Action -eq 'install') {
            $arch = Detect-Architecture
            $InstallRequest.Platform = "${arch}-pc-windows-msvc"
            Say "Platform: $($InstallRequest.Platform)"
            if (-not $InstallRequest.Version -or $InstallRequest.Version -eq 'latest') {
                Say 'Fetching latest version...'
                $InstallRequest.Version = Get-LatestVersion
            }
            if (-not (Test-Version $InstallRequest.Version)) {
                Fail-Installer "error: Invalid release version: $($InstallRequest.Version)"
            }
            Say "Version: v$($InstallRequest.Version)"
        }
    } catch [System.OperationCanceledException] {
        if ($Ui) { Write-UiCancelled } else { Say $_.Exception.Message }
        if ($Ui -and $Ui.Interrupted) {
            $global:LASTEXITCODE = 130
            if ($MyInvocation.MyCommand.CommandType -eq [System.Management.Automation.CommandTypes]::ExternalScript) {
                exit 130
            }
            return
        }
        $global:LASTEXITCODE = 0
        return
    }

    if (-not $Ui) {
        if ($InstallRequest.Action -eq 'uninstall') {
            Invoke-Uninstall
        } else {
            Invoke-Install -RequestedVersion $InstallRequest.Version -Target $InstallRequest.Platform
        }
    }
    if ($Agent) { Say 'result: success' }
    $global:LASTEXITCODE = 0
    return
} catch {
    if ($Ui) {
        Write-UiFailure $_.Exception.Message
    } else {
        Show-ErrorMessage $_.Exception.Message
    }
    if ($Agent) { Say 'result: failed' }
    $global:LASTEXITCODE = 1
    if ($MyInvocation.MyCommand.CommandType -eq [System.Management.Automation.CommandTypes]::ExternalScript) {
        exit 1
    }
    # The guided installer has already shown the details; fail the caller with
    # a short error instead of repeating them.
    if ($Ui) { throw "$($Ui.Noun) failed." }
    throw
} finally {
    if ($Ui) {
        Stop-UiSpinner
        if ($Ui.Shell) { $Ui.Shell.Dispose() }
        Write-Ui "$($Ui.Esc)[?25h" -NoNewline
    }
    $ProgressPreference = $previousProgressPreference
    $global:ProgressPreference = $previousGlobalProgressPreference
    if ($Agent) { $env:NO_COLOR = $previousNoColor }
}
