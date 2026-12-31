# The root workspace owns the public release number. Explorer has an
# independent Cargo workspace, so it needs a checked-in mirror to build alone.
[CmdletBinding()]
param([switch]$Check)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'
$explorer = Join-Path $root 'apps\luce-explorer\Cargo.toml'
$pattern = [regex]'(?m)(^\[workspace\.package\]\r?\n(?:#[^\n]*\n)*version = ")([^"]+)(")'
$source = $pattern.Match([IO.File]::ReadAllText($manifest))
$version = $source.Groups[2].Value
if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
    ($version.Split('.') | Where-Object { [int]$_ -gt 65535 })) {
    throw 'Expected a stable major.minor.patch version in the root Cargo.toml'
}
$text = [IO.File]::ReadAllText($explorer)
if (!$pattern.IsMatch($text)) { throw 'Explorer workspace version is missing' }
if ($pattern.Match($text).Groups[2].Value -ne $version) {
    if ($Check) { throw 'Run .\scripts\Sync-Version.ps1 after changing the root version.' }
    $updated = $pattern.Replace($text, '${1}' + $version + '${3}', 1)
    [IO.File]::WriteAllText($explorer, $updated, [Text.UTF8Encoding]::new($false))
}
if (!$Check) {
    foreach ($file in $manifest, $explorer) {
        Push-Location (Split-Path -Parent $file)
        try {
            $package = if ($file -eq $explorer) { 'rf-app' } else { 'luce-core' }
            cargo tree --offline --depth 0 -p $package | Out-Null
            if ($LASTEXITCODE) { throw "Could not refresh Cargo.lock for $file" }
        } finally { Pop-Location }
    }
}
return $version
