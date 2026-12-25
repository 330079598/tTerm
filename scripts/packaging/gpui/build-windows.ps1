# Builds the Windows GPUI NSIS installer and signs it for the updater.
#
#   ./scripts/packaging/gpui/build-windows.ps1 -Version 0.8.3
#   ./scripts/packaging/gpui/build-windows.ps1 -Version 0.8.3 -DryRun
#   ./scripts/packaging/gpui/build-windows.ps1 -Version 0.8.3 -Preflight
#   ./scripts/packaging/gpui/build-windows.ps1 -Version 0.8.3 -RequireSigning
#
# The product identity, the cargo-packager configuration and the installer
# name come from packager-config.mjs, so the file this script produces is the
# file .github/scripts/build-updater-manifest.mjs looks for.
param(
    [string]$Version = '',
    [ValidateSet('production', 'gpui-dev')]
    [string]$Channel = 'production',
    [ValidateSet('x86_64')]
    [string]$Arch = 'x86_64',
    [string]$StageDir = '',
    [string]$OutDir = '',
    [string]$PackagerBin = 'cargo-packager',
    [switch]$DryRun,
    [switch]$Preflight,
    [switch]$RequireSigning,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).ProviderPath
Set-Location $RepositoryRoot

if (-not $Version) {
    $Version = (& node scripts/packaging/gpui/app-version.mjs)
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the version from crates/tterm-gpui/Cargo.toml.' }
    $Version = ($Version | Out-String).Trim()
}

if ($RequireSigning -and -not ($env:TAURI_SIGNING_PRIVATE_KEY -or $env:TAURI_SIGNING_PRIVATE_KEY_PATH)) {
    throw 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
}

# The helpers below ask packager-config.mjs instead of repeating the channel
# table or the naming rules here. The values travel through the environment so
# a product name with spaces stays one argument.
function Invoke-PackagerNode {
    param(
        [Parameter(Mandatory = $true)][string]$Code,
        [Parameter(Mandatory = $true)][hashtable]$Environment
    )
    foreach ($name in $Environment.Keys) {
        Set-Item -Path "Env:$name" -Value ([string]$Environment[$name])
    }
    try {
        $output = & node --input-type=module -e $Code
        if ($LASTEXITCODE -ne 0) { throw 'packager-config.mjs returned an error.' }
        return (($output | Out-String).Trim())
    } finally {
        foreach ($name in $Environment.Keys) {
            Remove-Item -Path "Env:$name" -ErrorAction SilentlyContinue
        }
    }
}

# Only x86_64 is packaged today; the product identity comes from
# packager-config.mjs.
$TargetTriple = 'x86_64-pc-windows-msvc'
$identityJson = Invoke-PackagerNode `
    -Environment @{ GPUI_CHANNEL = $Channel } `
    -Code "import { CHANNELS } from './scripts/packaging/gpui/packager-config.mjs'; const identity = CHANNELS[process.env.GPUI_CHANNEL]; process.stdout.write(JSON.stringify({ mainBinary: identity.mainBinary, productName: identity.productName }))"
$identity = $identityJson | ConvertFrom-Json
$MainBinary = $identity.mainBinary
$ProductName = $identity.productName

$BuildRoot = Join-Path $RepositoryRoot "target/gpui-packaging/windows-$Arch"
if (-not $StageDir) { $StageDir = Join-Path $BuildRoot 'stage' }
if (-not $OutDir) { $OutDir = Join-Path $BuildRoot 'out' }
$ConfigPath = Join-Path $BuildRoot "packager-$Channel.json"
$TargetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepositoryRoot 'target' }
$BuiltBinary = Join-Path $TargetRoot "$TargetTriple/dist/tterm-gpui.exe"
$StagedBinary = Join-Path $StageDir "$MainBinary.exe"

Write-Host "[build-windows] $ProductName $Version, channel $Channel, target $TargetTriple."
New-Item -ItemType Directory -Path $StageDir, $OutDir, $BuildRoot -Force | Out-Null

$ExpectedInstallerName = Invoke-PackagerNode `
    -Environment @{ GPUI_PRODUCT_NAME = $ProductName; GPUI_PACKAGE_VERSION = $Version; GPUI_ARCH = $Arch } `
    -Code "import { expectedUpdaterArtifactName } from './scripts/packaging/gpui/packager-config.mjs'; process.stdout.write(expectedUpdaterArtifactName({ productName: process.env.GPUI_PRODUCT_NAME, version: process.env.GPUI_PACKAGE_VERSION, platform: 'windows', arch: process.env.GPUI_ARCH, format: 'nsis' }))"
$Installer = Join-Path $OutDir $ExpectedInstallerName

function Write-PackagerConfig {
    & node scripts/packaging/gpui/preflight.mjs --version $Version --channel $Channel
    if ($LASTEXITCODE -ne 0) { throw 'GPUI release preflight failed.' }
    Write-Host '[build-windows] Writing the cargo-packager configuration.'
    node scripts/packaging/gpui/packager-config.mjs `
        --platform windows `
        --arch $Arch `
        --version $Version `
        --stage-dir $StageDir `
        --out-dir $OutDir `
        --channel $Channel `
        --out $ConfigPath
    if ($LASTEXITCODE -ne 0) { throw 'Packager configuration generation failed.' }

    # cargo-packager 0.11.8 rejects nsis.installerHooks and its default template
    # never calls the GPUI hooks. Fail before packaging if the generated config or
    # custom template does not wire hooks.nsh through nsis.template.
    $GeneratedConfig = Get-Content -LiteralPath $ConfigPath -Raw | ConvertFrom-Json
    if ($null -ne $GeneratedConfig.nsis.installerHooks) {
        throw 'The generated NSIS configuration contains installerHooks, which cargo-packager 0.11.8 rejects.'
    }
    if (-not $GeneratedConfig.nsis.template -or -not (Test-Path -LiteralPath $GeneratedConfig.nsis.template -PathType Leaf)) {
        throw 'The generated NSIS configuration does not point at an existing custom template.'
    }
    if (-not $GeneratedConfig.nsis.preinstallSection -or $GeneratedConfig.nsis.preinstallSection -notmatch '!addincludedir') {
        throw 'The generated NSIS configuration is missing the GPUI hook definitions.'
    }
    $GeneratedTemplate = Get-Content -LiteralPath $GeneratedConfig.nsis.template -Raw
    if ($GeneratedTemplate -notmatch '!include "hooks\.nsh"' -or
        $GeneratedTemplate -notmatch '!insertmacro NSIS_HOOK_POSTINSTALL' -or
        $GeneratedTemplate -notmatch '!insertmacro NSIS_HOOK_PREUNINSTALL') {
        throw 'The custom NSIS template does not include and call the GPUI hooks.'
    }
}

if ($DryRun -or $Preflight) {
    Write-PackagerConfig
    Write-Host "[build-windows] Planned packages: $ExpectedInstallerName, $ExpectedInstallerName.sig."
    if ($Preflight -and -not $DryRun -and -not (Get-Command $PackagerBin -ErrorAction SilentlyContinue)) {
        throw "cargo-packager was not found at $PackagerBin."
    }
    if ($DryRun) {
        Write-Host '[build-windows] Dry run complete; no build, packaging or signing was performed.'
    } else {
        Write-Host '[build-windows] Preflight complete; no build, packaging or signing was performed.'
    }
    exit 0
}

Write-PackagerConfig

if ($SkipBuild) {
    Write-Host '[build-windows] Skipping cargo build (--SkipBuild).'
} else {
    Write-Host '[build-windows] Building tterm-gpui.'
    $hadAppVersion = Test-Path 'Env:TTERM_APP_VERSION'
    $previousAppVersion = if ($hadAppVersion) { $env:TTERM_APP_VERSION } else { $null }
    $hadAppChannel = Test-Path 'Env:TTERM_APP_CHANNEL'
    $previousAppChannel = if ($hadAppChannel) { $env:TTERM_APP_CHANNEL } else { $null }
    try {
        $env:TTERM_APP_VERSION = $Version
        $env:TTERM_APP_CHANNEL = $Channel
        cargo build --locked --workspace --profile dist --target $TargetTriple --bin tterm-gpui
        if ($LASTEXITCODE -ne 0) { throw 'GPUI release build failed.' }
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
}

if (Test-Path -LiteralPath $BuiltBinary) {
    Copy-Item -LiteralPath $BuiltBinary -Destination $StagedBinary -Force
} elseif (-not ($SkipBuild -and (Test-Path -LiteralPath $StagedBinary))) {
    throw "No built binary at $BuiltBinary. Build it first or stage one for -SkipBuild."
}

# ConPTY ships next to the executable, exactly like the Tauri bundle does, so
# the installer must not rely on a copy in the source tree.
& ./scripts/prepare-conpty.ps1 -Architecture x86_64 -TestDirectory $StageDir
Copy-Item -LiteralPath (Join-Path $RepositoryRoot 'crates/tterm-gpui/resources/conpty-LICENSE.txt') `
    -Destination (Join-Path $StageDir 'conpty-LICENSE.txt') -Force
node scripts/packaging/gpui/gen-third-party-notices.mjs --out (Join-Path $StageDir 'THIRD-PARTY-NOTICES.txt')
if ($LASTEXITCODE -ne 0) { throw 'Third-party notices generation failed.' }

foreach ($resource in @('conpty.dll', 'OpenConsole.exe', 'conpty-LICENSE.txt', 'THIRD-PARTY-NOTICES.txt')) {
    $resourcePath = Join-Path $StageDir $resource
    if (-not (Test-Path -LiteralPath $resourcePath -PathType Leaf) -or
        (Get-Item -LiteralPath $resourcePath).Length -le 0) {
        throw "The staged Windows resource $resourcePath is missing or empty."
    }
}

& node scripts/packaging/gpui/preflight.mjs `
    --version $Version `
    --channel $Channel `
    --platform windows `
    --arch $Arch `
    --stage-dir $StageDir `
    --out-dir $OutDir
if ($LASTEXITCODE -ne 0) { throw 'GPUI package input preflight failed.' }

Write-Host "[build-windows] Running $PackagerBin."
& $PackagerBin --config $ConfigPath --verbose
if ($LASTEXITCODE -ne 0) { throw 'cargo-packager failed.' }

# cargo-packager names the installer after the main binary; rename the single
# NSIS output when that differs from the name the updater manifest expects.
if (-not (Test-Path -LiteralPath $Installer)) {
    $candidates = @(Get-ChildItem -LiteralPath $OutDir -Filter '*_x64-setup.exe' -File -ErrorAction SilentlyContinue)
    if ($candidates.Count -ne 1) {
        throw "Expected exactly one NSIS installer matching *_x64-setup.exe in $OutDir, found $($candidates.Count)."
    }
    Move-Item -LiteralPath $candidates[0].FullName -Destination $Installer -Force
    Write-Host "[build-windows] Renamed $($candidates[0].Name) to $ExpectedInstallerName."
}
if (-not (Test-Path -LiteralPath $Installer -PathType Leaf) -or
    (Get-Item -LiteralPath $Installer).Length -le 0) {
    throw "Expected NSIS installer $Installer is missing or empty."
}

if ($env:TAURI_SIGNING_PRIVATE_KEY -or $env:TAURI_SIGNING_PRIVATE_KEY_PATH) {
    Write-Host "[build-windows] Signing $ExpectedInstallerName with the updater key."
    # The key and its password come from the environment; never echo them.
    & node scripts/packaging/gpui/sign-artifact.mjs --app-version $Version $Installer
    if ($LASTEXITCODE -ne 0) { throw 'Updater signing failed.' }
    if (-not (Test-Path -LiteralPath "$Installer.sig")) {
        throw "The updater signature $Installer.sig was not written."
    }
} elseif ($RequireSigning) {
    throw 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
} else {
    Write-Host '[build-windows] TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are not set; skipping updater signing.'
}

Write-Host "[build-windows] Packages are in $OutDir."
