<#
.SYNOPSIS
  Installs the newest release of the application when there is one. A task of the system runs it
  every hour; it changes something only in the hours that app.ps1 gives, or with -Now.
.DESCRIPTION
  A file update.off in the application's folder turns it off. A version that did not work where the
  one before does is not tried again (failed.txt).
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
