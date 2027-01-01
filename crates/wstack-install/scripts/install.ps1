<#
.SYNOPSIS
  Installs the application from the folder this script is in, or a newer version of it, and waits
  until it works. When it does not, the version before is started again.
.DESCRIPTION
  Run it as administrator from the unpacked bundle. To go back to a version before, run the
  install.ps1 in app\<version> of the application's folder.
.PARAMETER Root
  The folder of the application. Without it, the one in ProgramData.
.PARAMETER User
  The desktop user the programs run for. Without it, the one who is logged on.
#>
#Requires -RunAsAdministrator
param([string]$Root = '', [string]$User = '')
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'Wstack.Install.psm1') -Force
Install-App $PSScriptRoot $Root $User | ConvertTo-Json -Depth 8
