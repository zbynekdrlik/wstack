<#
.SYNOPSIS
  Installs the newest release of the application when there is one. A task of the system runs it
  every hour; it changes something only in the hours that app.ps1 gives, or with -Now.
.DESCRIPTION
  A file update.off in the application's folder turns it off. No version is taken up to the one in
  skip.txt: it did not work where the one before does, or somebody has gone back from it by hand.
#>
#Requires -RunAsAdministrator
param(
    [Parameter(Mandatory)] [string]$Root,
    [Parameter(Mandatory)] [string]$User,
    # Another place than the one in app.ps1, for the tests.
    [string]$Release = '',
    [switch]$Now
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'Wstack.Install.psm1') -Force
Update-App $PSScriptRoot $Root $User $Release -Now:$Now
