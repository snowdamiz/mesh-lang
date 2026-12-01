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

function Say-Accent {
    param([string]$Message)
    if (Use-Color) {
        Write-Host $Message -ForegroundColor Yellow
    } else {
        Write-Host $Message
    }
}

function Show-Stage {
    param([string]$Step, [string]$Title)
    if ($InstallRequest.Mode -eq 'interactive') {
        Say ''
        Say-Accent "  [$Step]  $Title"
        Say ''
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

        Say "Installing $BinaryName..."
        New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
        Copy-Item -Path $sourceBinary.FullName -Destination (Join-Path $BinDir "$BinaryName.exe") -Force

        # meshc links programs against the runtime libraries shipped beside it.
        if ($BinaryName -eq 'meshc') {
            Say 'Installing Mesh runtime libraries...'
            New-Item -ItemType Directory -Path $LibDir -Force | Out-Null
            foreach ($lib in @('mesh_rt.lib', 'mesh_test_rt.lib')) {
                $sourceLib = Get-ChildItem -Path $extractDir -Filter $lib -Recurse | Select-Object -First 1
                if (-not $sourceLib) {
                    Fail-Installer "error: $lib was not found after extracting $archive.`n  archive: $archivePath"
                }
                Copy-Item -Path $sourceLib.FullName -Destination (Join-Path $LibDir $lib) -Force
            }
        }
    } finally {
        Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    }
}

function Invoke-SkillConfiguration {
    Say "Refreshing existing Mesh skills..."

    $meshc = Join-Path $BinDir 'meshc.exe'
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
        return
    }
    if ($status -ne 0) {
        Fail-Installer (($lines + "error: Mesh skill refresh failed (exit $status).") -join "`n")
    }
    foreach ($line in $lines) {
        if ($line) { Say $line }
    }

    if ($InstallRequest.Skills -eq 'setup') {
        $global:LASTEXITCODE = $null
        & $meshc skills setup
        $status = $global:LASTEXITCODE
        if ($status -ne 0) {
            Fail-Installer "error: Mesh skill setup failed (exit $status)."
        }
    } elseif ($InstallRequest.Mode -eq 'agent') {
        Say "Optional: run 'meshc skills setup --yes --target <agent>' separately."
    } else {
        Say "Optional: run 'meshc skills setup' to set up the Mesh skill for your coding tools."
    }
}

# --- Install ---

function Invoke-Install {
    param([string]$RequestedVersion, [string]$Target)

    Show-Stage '03/04' 'Install toolchain'
    if (Check-UpdateNeeded -TargetVersion $RequestedVersion) {
        Install-Binary -BinaryName 'meshc' -RequestedVersion $RequestedVersion -Target $Target
        Install-Binary -BinaryName 'meshpkg' -RequestedVersion $RequestedVersion -Target $Target

        New-Item -ItemType Directory -Path $MeshHome -Force | Out-Null
        Set-Content -Path $VersionFile -Value $RequestedVersion -NoNewline

        Say-Green "Installed meshc and meshpkg v$RequestedVersion to ~\.mesh\bin\"
    }

    if ($InstallRequest.Path -eq 'modify') {
        Say 'Configuring user PATH...'
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not $userPath -or $userPath -notlike "*$BinDir*") {
            if ($userPath) {
                [Environment]::SetEnvironmentVariable('Path', "$BinDir;$userPath", 'User')
            } else {
                [Environment]::SetEnvironmentVariable('Path', $BinDir, 'User')
            }
        }
    } else {
        Say 'Skipping user PATH changes.'
    }
    Invoke-SkillConfiguration
    Show-Stage '04/04' 'Mesh is ready'
    Say 'Current terminal: $env:Path = "$env:USERPROFILE\.mesh\bin;$env:Path"'
    Say "Next: run 'meshc --version' and 'meshpkg --version' to verify."
}

# --- Install request ---

function Test-Terminal {
    if ($Host.Name -ne 'ConsoleHost' -or $env:CI -or $env:TERM -eq 'dumb') { return $false }
    if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) { return $false }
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

function Read-Answer {
    param([string]$Prompt)
    [Console]::Write($Prompt)
    $answer = [Console]::ReadLine()
    if ($null -eq $answer) { Stop-Wizard }
    return $answer
}

function Read-Choice {
    param([string]$Prompt, [string]$Default)
    while ($true) {
        $answer = Read-Answer $Prompt
        switch ($answer) {
            '' { return $Default }
            '1' { return '1' }
            '2' { return '2' }
            '0' { Stop-Wizard }
            default { Say 'Choose 1, 2, or 0 to cancel.' }
        }
    }
}

function Show-Wizard {
    Say-Accent '  +--------------------------------------+'
    Say-Accent '  |  M E S H   /   Toolchain installer   |'
    Say-Accent '  +--------------------------------------+'
    Say '  Compiler, package manager, and runtime'
    Say ''
    if ($InstallRequest.Action -eq 'uninstall') {
        Say "Remove $MeshHome and its user PATH integration."
        Say '  1) Keep Mesh (default)   2) Uninstall   0) Cancel'
        if ((Read-Choice 'Select [1]: ' '1') -ne '2') { Stop-Wizard }
        return
    }

    Show-Stage '01/04' 'Configure installation'
    Say '  1) Install with requested defaults'
    Say '  2) Customize installation'
    Say '  0) Cancel'
    if ((Read-Choice 'Select [1]: ' '1') -eq '2') {
        $defaultVersion = if ($InstallRequest.Version) { $InstallRequest.Version } else { 'latest' }
        while ($true) {
            $answer = Read-Answer "Version (latest or a pinned version) [$defaultVersion]: "
            if ($answer -eq '') { break }
            if ($answer -eq 'latest') { $InstallRequest.Version = ''; break }
            if ($answer -eq '0') { Stop-Wizard }
            if (Test-Version $answer) { $InstallRequest.Version = $answer; break }
            Say 'Enter a valid release version or latest.'
        }
        if ($InstallRequest.Path -eq 'modify') {
            Say '  1) Add Mesh to user PATH (default)   2) Skip   0) Cancel'
            if ((Read-Choice 'PATH [1]: ' '1') -eq '2') { $InstallRequest.Path = 'skip' }
        }
        Say '  1) Refresh existing skills only (default)   2) Also open skill setup   0) Cancel'
        if ((Read-Choice 'Skills [1]: ' '1') -eq '2') { $InstallRequest.Skills = 'setup' }
    }
}

function Confirm-Install {
    Show-Stage '02/04' 'Review installation'
    Say "  Platform     $($InstallRequest.Platform)"
    Say "  Version      v$($InstallRequest.Version)"
    Say "  Destination  $BinDir"
    Say "  Runtime      $LibDir"
    if ($InstallRequest.Path -eq 'modify') {
        Say '  User PATH    Configure'
    } else {
        Say '  User PATH    Leave unchanged'
    }
    if ($InstallRequest.Skills -eq 'setup') {
        Say '  Skills       Refresh and open optional setup'
    } else {
        Say '  Skills       Refresh existing Mesh skills only'
    }
    Say ''
    Say '  1) Install   2) Cancel (default)   0) Cancel'
    if ((Read-Choice 'Confirm [2]: ' '2') -ne '1') { Stop-Wizard }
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
    Say 'The wizard requires a usable console. Otherwise, use defaults.'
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
    Platform = ''
}

$previousNoColor = $env:NO_COLOR
$previousProgressPreference = $ProgressPreference
$ProgressPreference = 'SilentlyContinue'
if ($Agent) { $env:NO_COLOR = '1' }

try {
    if ($Version -and -not (Test-Version $Version)) {
        Fail-Installer 'error: -Version requires a valid release version'
    }
    if ($Uninstall -and $NoModifyPath) {
        Fail-Installer 'error: -NoModifyPath applies only to installation'
    }
    try {
        if ($InstallRequest.Mode -eq 'interactive') { Show-Wizard }

        if ($InstallRequest.Action -eq 'install') {
            $InstallRequest.Version = $InstallRequest.Version -creplace '^v(?=[0-9])', ''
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
            if ($InstallRequest.Mode -eq 'interactive') { Confirm-Install }
        }
    } catch [System.OperationCanceledException] {
        Say $_.Exception.Message
        $global:LASTEXITCODE = 0
        return
    }

    if ($InstallRequest.Action -eq 'uninstall') {
        Invoke-Uninstall
    } else {
        Invoke-Install -RequestedVersion $InstallRequest.Version -Target $InstallRequest.Platform
    }
    if ($Agent) { Say 'result: success' }
    $global:LASTEXITCODE = 0
    return
} catch {
    Show-ErrorMessage $_.Exception.Message
    if ($Agent) { Say 'result: failed' }
    $global:LASTEXITCODE = 1
    if ($MyInvocation.MyCommand.CommandType -eq [System.Management.Automation.CommandTypes]::ExternalScript) {
        exit 1
    }
    throw
} finally {
    $ProgressPreference = $previousProgressPreference
    if ($Agent) { $env:NO_COLOR = $previousNoColor }
}
