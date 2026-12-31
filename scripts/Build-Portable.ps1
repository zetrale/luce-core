# Build both projects by default. -ExplorerDir accepts a prebuilt Explorer.
[CmdletBinding(DefaultParameterSetName='Source')]
param(
    [Parameter(Mandatory, ParameterSetName='Prebuilt')][string]$ExplorerDir,
    [Parameter(ParameterSetName='Source')][switch]$ExplorerOnly,
    [string]$OutputDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = & (Join-Path $PSScriptRoot 'Sync-Version.ps1') -Check
$notices = 'LICENSE', 'THIRD-PARTY-NOTICES.md'

function Get-CargoTarget {
    $target = (cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    if ($LASTEXITCODE -or !$target) { throw 'Cannot locate the Cargo build output' }
    return $target
}

function Get-ReleaseBinary([string]$TargetDir, [string]$Name) {
    if ($env:CARGO_BUILD_TARGET) {
        $TargetDir = Join-Path $TargetDir $env:CARGO_BUILD_TARGET
    }
    return Join-Path $TargetDir "release\$Name"
}

function Copy-BuildFile([string]$Source, [string]$Destination) {
    $hash = (Get-FileHash -LiteralPath $Source).Hash
    if ((Test-Path -LiteralPath $Destination -PathType Leaf) -and
        (Get-FileHash -LiteralPath $Destination).Hash -eq $hash) { return }
    Copy-Item -LiteralPath $Source -Destination $Destination
    if ((Get-FileHash -LiteralPath $Destination).Hash -ne $hash) {
        throw "Copy verification failed: $Destination"
    }
}

function Build-LuceExplorer([string]$Destination) {
    $source = Join-Path $root 'apps\luce-explorer'
    $previousTarget = $env:CARGO_TARGET_DIR
    Push-Location $source
    try {
        if ($env:LUCE_EXPLORER_TARGET_DIR) {
            $env:CARGO_TARGET_DIR = $env:LUCE_EXPLORER_TARGET_DIR
        }
        # Build from Explorer's own workspace so Cargo picks up its MSVC flags.
        $log = Join-Path $root 'target\build-explorer.log'
        New-Item -ItemType Directory -Path (Split-Path -Parent $log) -Force | Out-Null
        Write-Host "Building Luce Explorer. Cargo log: $log"
        try {
            & (Join-Path $source 'Build-Compact.ps1') *> $log
        } catch {
            if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 25 | Out-Host }
            throw "Explorer build failed. See $log. $_"
        }
        Select-String -LiteralPath $log -Pattern 'generated \d+ warnings?', 'Finished .+ profile' |
            ForEach-Object { Write-Host $_.Line }
        $binary = Get-ReleaseBinary (Get-CargoTarget) 'rustyfiles.exe'
        if ((Get-Item -LiteralPath $binary).VersionInfo.ProductName -ne 'Luce Explorer') {
            throw "Unexpected Explorer build: $binary"
        }
        New-Item -ItemType Directory -Path $Destination -Force | Out-Null
        foreach ($notice in $notices) {
            Copy-BuildFile (Join-Path $source $notice) (Join-Path $Destination $notice)
        }
        Copy-BuildFile $binary (Join-Path $Destination 'Luce Explorer.exe')
    } finally {
        $env:CARGO_TARGET_DIR = $previousTarget
        Pop-Location
    }
}

if ($OutputDir) {
    $OutputDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)
}
if ($ExplorerDir) {
    $dir = (Resolve-Path -LiteralPath $ExplorerDir).Path
} else {
    $dir = if (!$ExplorerOnly) {
        Join-Path $root 'target\portable-input'
    } elseif ($OutputDir) {
        $OutputDir
    } else {
        Join-Path $root 'target\explorer'
    }
    Build-LuceExplorer $dir
}
$exe = Get-Item -LiteralPath (Join-Path $dir 'Luce Explorer.exe')
if ($exe.VersionInfo.ProductName -ne 'Luce Explorer') {
    throw 'Expected Luce Explorer.exe'
}
if ($exe.VersionInfo.ProductVersion -ne $version) {
    throw "Expected Explorer $version, got $($exe.VersionInfo.ProductVersion)"
}
foreach ($notice in $notices) {
    if (!(Test-Path -LiteralPath (Join-Path $dir $notice) -PathType Leaf)) {
        throw "Missing $notice"
    }
}
Get-FileHash -LiteralPath $exe.FullName
if ($ExplorerOnly) { return }
$previous = $env:LUCE_EXPLORER_DIR
Push-Location $root
try {
    $env:LUCE_EXPLORER_DIR = $dir
    Write-Host 'Testing Luce Core with the selected Explorer build...'
    cargo test --locked --features portable
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo build --locked --release --features portable
    if ($LASTEXITCODE) { throw 'Build failed' }
    $target = Get-CargoTarget
    $output = if ($OutputDir) { $OutputDir } else { Join-Path $target 'portable' }
    New-Item -ItemType Directory -Path $output -Force | Out-Null
    $file = Join-Path $output 'Luce Core.exe'
    $built = Get-ReleaseBinary $target 'luce-core.exe'
    $info = (Get-Item -LiteralPath $built).VersionInfo
    if ($info.ProductVersion -ne $version -or $info.Comments -ne "Luce Portable $version") {
        throw "Expected the combined Luce Core $version package"
    }
    Copy-BuildFile $built $file
    Get-FileHash -LiteralPath $file
} finally {
    $env:LUCE_EXPLORER_DIR = $previous
    Pop-Location
}
