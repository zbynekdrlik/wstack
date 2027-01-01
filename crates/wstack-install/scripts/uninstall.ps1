<#
.SYNOPSIS
  Stops the application and removes its tasks and its firewall rules. What is in its folder stays.
#>
#Requires -RunAsAdministrator
param([string]$Root = '')
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'Wstack.Install.psm1') -Force
Uninstall-App $PSScriptRoot $Root
