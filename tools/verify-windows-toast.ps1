#!/usr/bin/env pwsh
<#
.SYNOPSIS
    The Windows notification operator gate for `notification_show`.

.DESCRIPTION
    Playwright proves the dock calls `notification_show` (deduped) in both browser proxies, and the
    shell's Rust gate (`tests/notifications.rs`, `#[ignore]`d) proves the production
    `tauri-plugin-notification` wiring reaches the Windows notification platform with a real
    `AppHandle`. Neither can photograph an OS toast: a browser has no notification platform, and the
    plugin queues the toast on a background task (a `true` result means "accepted", not "rendered").

    This script runs the real Rust gate and reports whether this host can render a toast at all:
      * HKCU:\Software\Microsoft\Windows\CurrentVersion\PushNotifications\ToastEnabled
      * Focus Assist / quiet-hours state is not read (the OS owns it)
    A visual confirmation on a host with notifications on is the remaining operator step; nothing
    here fakes it.

.PARAMETER Cargo
    The cargo command. Defaults to `rustup run 1.99.0 cargo` (the repository's pinned toolchain).

.EXAMPLE
    pwsh tools/verify-windows-toast.ps1
#>
[CmdletBinding()]
param(
    [string]$Cargo = "$env:USERPROFILE\.cargo\bin\rustup.exe run 1.99.0 cargo"
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $repo "apps/codedon/src-tauri/Cargo.toml"

$toastEnabled = Get-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\PushNotifications" -Name ToastEnabled -ErrorAction SilentlyContinue
$toastValue = if ($null -eq $toastEnabled) { "(unset)" } else { "$($toastEnabled.ToastEnabled)" }
Write-Host "host: ToastEnabled = $toastValue (0 disables toasts for this user; a rendered toast needs 1 + no Focus Assist)"

$arguments = $Cargo.Split(" ") + @(
    "test",
    "--manifest-path", $manifest,
    "--test", "notifications",
    "--", "--ignored", "--nocapture"
)
Write-Host "runner: $($arguments -join ' ')"
& $arguments[0] $arguments[1..($arguments.Length - 1)]
$exit = $LASTEXITCODE
if ($exit -ne 0) {
    Write-Host "[FAIL] the production notification path did not accept the request (exit $exit)." -ForegroundColor Red
    exit $exit
}
Write-Host "[PASS] notification_show reached the Windows notification platform." -ForegroundColor Green
Write-Host "       Visual rendering is the operator check: on a host with ToastEnabled=1 and no Focus Assist,"
Write-Host "       a toast titled 'codedon notification gate' appears while the gate runs."
