# Keep the original entry point for existing build commands.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ExplorerDir, [string]$OutputDir)

& (Join-Path $PSScriptRoot 'scripts\Build-Portable.ps1') @PSBoundParameters
