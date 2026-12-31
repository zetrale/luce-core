# Example: .\Build-Portable.ps1 -ExplorerDir 'C:\Builds\Luce Explorer'
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ExplorerDir, [string]$OutputDir)

$ErrorActionPreference = 'Stop'
$dir = (Resolve-Path -LiteralPath $ExplorerDir).Path
if ($OutputDir) {
    $OutputDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)
}
$exe = Get-Item -LiteralPath (Join-Path $dir 'Luce Explorer.exe')
if ($exe.VersionInfo.ProductName -ne 'Luce Explorer') {
    throw 'Expected Luce Explorer.exe'
}
foreach ($notice in 'LICENSE', 'THIRD-PARTY-NOTICES.md') {
    if (!(Test-Path -LiteralPath (Join-Path $dir $notice) -PathType Leaf)) {
        throw "Missing $notice"
    }
}
$previous = $env:LUCE_EXPLORER_DIR
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $env:LUCE_EXPLORER_DIR = $dir
    cargo test --locked --features portable
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo build --locked --release --features portable
    if ($LASTEXITCODE) { throw 'Build failed' }
    $target = (cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    if ($LASTEXITCODE -or !$target) { throw 'Cannot locate the build output' }
    $output = if ($OutputDir) { $OutputDir } else { Join-Path $target 'portable' }
    New-Item -ItemType Directory -Path $output -Force | Out-Null
    $file = Join-Path $output 'Luce Core.exe'
    Copy-Item -LiteralPath (Join-Path $target 'release\luce-core.exe') -Destination $file
    Get-FileHash -LiteralPath $file
} finally {
    $env:LUCE_EXPLORER_DIR = $previous
    Pop-Location
}
