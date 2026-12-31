# Keep the original entry point for existing build commands.
[CmdletBinding(DefaultParameterSetName='Source')]
param(
    [Parameter(Mandatory, ParameterSetName='Prebuilt')][string]$ExplorerDir,
    [Parameter(ParameterSetName='Source')][switch]$ExplorerOnly,
    [string]$OutputDir
)

& (Join-Path $PSScriptRoot 'scripts\Build-Portable.ps1') @PSBoundParameters
