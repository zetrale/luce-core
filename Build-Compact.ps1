# Run from any directory. The output remains under target/release.
$ErrorActionPreference = 'Stop'
$previous = $env:CARGO_PROFILE_RELEASE_OPT_LEVEL
Push-Location $PSScriptRoot
try {
    $env:CARGO_PROFILE_RELEASE_OPT_LEVEL = 's'
    cargo build --locked --release -p rf-app --bin rustyfiles
    if ($LASTEXITCODE) { throw 'Build failed' }
} finally {
    $env:CARGO_PROFILE_RELEASE_OPT_LEVEL = $previous
    Pop-Location
}
