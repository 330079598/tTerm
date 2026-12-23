param(
    [switch]$SkipBuild,
    [string]$Version
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repository = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).ProviderPath
$productName = 'tTerm GPUI Dev'
$binaryName = 'tterm-gpui'
# The release artifact carries the binary name, but the installer, its shortcuts
# and its uninstaller use the product name, so the executable is staged as the
# name the installer expects to find beside ConPTY.
$executableName = "${productName}.exe"

# The installer version follows the crate rather than the repository, because the
# GPUI client is versioned on its own until it replaces the Tauri release.
function Get-CrateVersion([string]$ManifestPath) {
    $inPackageSection = $false
    foreach ($line in Get-Content -LiteralPath $ManifestPath) {
        if ($line -match '^\s*\[([^\]]+)\]\s*$') {
            $inPackageSection = $Matches[1] -eq 'package'
            continue
        }
        if ($inPackageSection -and $line -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw "Could not find the [package] version in $ManifestPath."
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = Get-CrateVersion (Join-Path $repository 'crates\tterm-gpui\Cargo.toml')
}

# Cargo resolves a relative CARGO_TARGET_DIR against its working directory, which
# is the repository root for every build here, so a relative value is resolved
# the same way instead of against whatever directory invoked this script.
if ([string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    $target = Join-Path $repository 'target'
} elseif ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
    $target = $env:CARGO_TARGET_DIR
} else {
    $target = Join-Path $repository $env:CARGO_TARGET_DIR
}
$target = [IO.Path]::GetFullPath($target)

if (!$SkipBuild) {
    Push-Location $repository
    try {
        $hadAppVersion = Test-Path 'Env:TTERM_APP_VERSION'
        $previousAppVersion = if ($hadAppVersion) { $env:TTERM_APP_VERSION } else { $null }
        $hadAppChannel = Test-Path 'Env:TTERM_APP_CHANNEL'
        $previousAppChannel = if ($hadAppChannel) { $env:TTERM_APP_CHANNEL } else { $null }
        try {
            $env:TTERM_APP_VERSION = $Version
            $env:TTERM_APP_CHANNEL = 'gpui-dev'
            cargo build --locked --workspace --profile dist --bin tterm-gpui
            if ($LASTEXITCODE -ne 0) {
                throw "The release build of $binaryName failed with exit code $LASTEXITCODE."
            }
        } finally {
            if ($hadAppVersion) {
                $env:TTERM_APP_VERSION = $previousAppVersion
            } else {
                Remove-Item -Path 'Env:TTERM_APP_VERSION' -ErrorAction SilentlyContinue
            }
            if ($hadAppChannel) {
                $env:TTERM_APP_CHANNEL = $previousAppChannel
            } else {
                Remove-Item -Path 'Env:TTERM_APP_CHANNEL' -ErrorAction SilentlyContinue
            }
        }
    } finally {
        Pop-Location
    }
}

$builtExecutable = [IO.Path]::GetFullPath((Join-Path $target "dist\$binaryName.exe"))
if (!(Test-Path -LiteralPath $builtExecutable -PathType Leaf)) {
    throw "$builtExecutable was not found. Build it first or drop -SkipBuild."
}

$installerDirectory = Join-Path $target 'installer'
New-Item -ItemType Directory -Path $installerDirectory -Force | Out-Null
# The stage is rebuilt every run so a stale payload can never end up in the
# installer after an executable or ConPTY change.
$stage = [IO.Path]::GetFullPath((Join-Path $installerDirectory 'stage'))
if (Test-Path -LiteralPath $stage) {
    Remove-Item -LiteralPath $stage -Recurse -Force
}
New-Item -ItemType Directory -Path $stage -Force | Out-Null

Copy-Item -LiteralPath $builtExecutable -Destination (Join-Path $stage $executableName)

# The GPUI client loads conpty.dll and OpenConsole.exe from its own directory and
# otherwise falls back to the older ConPTY shipped with Windows, so the verified
# pinned runtime has to sit beside the staged executable.
& (Join-Path $repository 'scripts/prepare-conpty.ps1') -Architecture x86_64 -TestDirectory $stage
Copy-Item -LiteralPath (Join-Path $repository 'crates\tterm-gpui\resources\conpty-LICENSE.txt') -Destination (Join-Path $stage 'conpty-LICENSE.txt')

$requiredFiles = @($executableName, 'conpty.dll', 'OpenConsole.exe', 'conpty-LICENSE.txt')
$missingFiles = @($requiredFiles | Where-Object {
        !(Test-Path -LiteralPath (Join-Path $stage $_) -PathType Leaf)
    })
if ($missingFiles.Count -gt 0) {
    throw "The staged payload is incomplete; missing from ${stage}: $($missingFiles -join ', ')."
}

# Inno Setup installs per machine or per user, and a portable copy has no
# registry entry, so the compiler is looked up from the environment first.
$isccCandidates = [Collections.Generic.List[string]]::new()
if (![string]::IsNullOrWhiteSpace($env:ISCC)) {
    $isccCandidates.Add($env:ISCC)
}
$isccCommand = Get-Command -Name 'ISCC.exe' -CommandType Application -ErrorAction SilentlyContinue
if ($null -ne $isccCommand) {
    $isccCandidates.Add($isccCommand.Source)
}
foreach ($programFiles in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
    if (![string]::IsNullOrWhiteSpace($programFiles)) {
        $isccCandidates.Add((Join-Path $programFiles 'Inno Setup 6\ISCC.exe'))
    }
}
if (![string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    $isccCandidates.Add((Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'))
}

$iscc = $null
foreach ($candidate in $isccCandidates) {
    if (Test-Path -LiteralPath $candidate -PathType Leaf) {
        $iscc = (Resolve-Path -LiteralPath $candidate).ProviderPath
        break
    }
}
if ($null -eq $iscc) {
    throw 'Inno Setup 6 was not found. Install it with: winget install --id JRSoftware.InnoSetup -e, or set ISCC to the path of ISCC.exe.'
}

$issScript = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'tterm-gpui-dev.iss'))
if (!(Test-Path -LiteralPath $issScript -PathType Leaf)) {
    throw "The Inno Setup script was not found: $issScript"
}

$iconFile = [IO.Path]::GetFullPath((Join-Path $repository 'crates\tterm-gpui\resources\icons\icon.ico'))
$output = [IO.Path]::GetFullPath($installerDirectory)

# Every path handed to ISCC is absolute with Windows separators, and the arguments
# are splatted as an array so a checkout or target directory containing spaces is
# passed as one argument instead of being split.
$isccArguments = @(
    '/Q'
    "/DAppVersion=$Version"
    "/DStageDir=$stage"
    "/DOutputDir=$output"
    "/DIconFile=$iconFile"
    $issScript
)
& $iscc @isccArguments
if ($LASTEXITCODE -ne 0) {
    throw "ISCC failed with exit code $LASTEXITCODE."
}

$installer = [IO.Path]::GetFullPath((Join-Path $output "tTerm-GPUI-Dev_${Version}_x64-setup.exe"))
if (!(Test-Path -LiteralPath $installer -PathType Leaf)) {
    throw "ISCC succeeded but did not produce $installer."
}
Write-Host "Installer: $installer"
