# Builds the Windows GPUI NSIS installer and signs it for the updater.
#
#   ./scripts/packaging/gpui/build-windows.ps1 -Version 0.8.3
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
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

$RepositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).ProviderPath
Set-Location $RepositoryRoot

if (-not $Version) {
    $Version = (node -p "require('./package.json').version")
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the version from package.json.' }
    $Version = $Version.Trim()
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
$BuiltBinary = Join-Path $TargetRoot "$TargetTriple/release/tterm-gpui.exe"
$StagedBinary = Join-Path $StageDir "$MainBinary.exe"

Write-Host "[build-windows] $ProductName $Version, channel $Channel, target $TargetTriple."
New-Item -ItemType Directory -Path $StageDir, $OutDir, $BuildRoot -Force | Out-Null

if ($SkipBuild) {
    Write-Host '[build-windows] Skipping cargo build (--SkipBuild).'
} else {
    Write-Host '[build-windows] Building tterm-gpui.'
    cargo build --workspace --release --target $TargetTriple --bin tterm-gpui
    if ($LASTEXITCODE -ne 0) { throw 'GPUI release build failed.' }
}

if (Test-Path -LiteralPath $BuiltBinary) {
    Copy-Item -LiteralPath $BuiltBinary -Destination $StagedBinary -Force
} elseif (-not ($SkipBuild -and (Test-Path -LiteralPath $StagedBinary))) {
    throw "No built binary at $BuiltBinary. Build it first or stage one for -SkipBuild."
}

# ConPTY ships next to the executable, exactly like the Tauri bundle does, so
# the installer must not rely on a copy in the source tree.
& ./scripts/prepare-conpty.ps1 -Architecture x86_64 -TestDirectory $StageDir
Copy-Item -LiteralPath (Join-Path $RepositoryRoot 'src-tauri/resources/conpty-LICENSE.txt') `
    -Destination (Join-Path $StageDir 'conpty-LICENSE.txt') -Force
node scripts/packaging/gpui/gen-third-party-notices.mjs --out (Join-Path $StageDir 'THIRD-PARTY-NOTICES.txt')
if ($LASTEXITCODE -ne 0) { throw 'Third-party notices generation failed.' }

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

Write-Host "[build-windows] Running $PackagerBin."
& $PackagerBin --config $ConfigPath --verbose
if ($LASTEXITCODE -ne 0) { throw 'cargo-packager failed.' }

$ExpectedInstallerName = Invoke-PackagerNode `
    -Environment @{ GPUI_PRODUCT_NAME = $ProductName; GPUI_PACKAGE_VERSION = $Version; GPUI_ARCH = $Arch } `
    -Code "import { expectedUpdaterArtifactName } from './scripts/packaging/gpui/packager-config.mjs'; process.stdout.write(expectedUpdaterArtifactName({ productName: process.env.GPUI_PRODUCT_NAME, version: process.env.GPUI_PACKAGE_VERSION, platform: 'windows', arch: process.env.GPUI_ARCH, format: 'nsis' }))"
$Installer = Join-Path $OutDir $ExpectedInstallerName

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

if ($env:TAURI_SIGNING_PRIVATE_KEY -or $env:TAURI_SIGNING_PRIVATE_KEY_PATH) {
    Write-Host "[build-windows] Signing $ExpectedInstallerName with the updater key."
    # The key and its password come from the environment; never echo them.
    pnpm tauri signer sign --app-version $Version $Installer
    if ($LASTEXITCODE -ne 0) { throw 'Updater signing failed.' }
    if (-not (Test-Path -LiteralPath "$Installer.sig")) {
        throw "The updater signature $Installer.sig was not written."
    }
} else {
    Write-Host '[build-windows] TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are not set; skipping updater signing.'
}

Write-Host "[build-windows] Packages are in $OutDir."
