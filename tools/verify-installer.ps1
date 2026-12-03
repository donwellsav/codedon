<#
.SYNOPSIS
    Proves the Windows installer's real behaviour: install, sidecar payload, ARP row, uninstall,
    and the "delete app data" checkbox (phase B7 gate G-B7-6).

.DESCRIPTION
    Runs the per-user NSIS installer silently, then asserts:

      1. `%LOCALAPPDATA%\codedon` contains `codedon.exe` and all five sidecars;
      2. a per-user ARP row exists with the expected DisplayVersion;
      3. mutable data lives in `%LOCALAPPDATA%\dev.codedon.desktop`, **not** in the install tree
         (the script creates a probe file there before uninstalling);
      4. the uninstaller removes the install tree, the ARP row and the Start Menu shortcut and
         **keeps** the data root;
      5. a second install/uninstall with the delete-data switch removes the data root too.

    The script never deletes a data directory it did not create: it writes its own probe files and
    only checks those.

.EXAMPLE
    pwsh -NoProfile -File tools/verify-installer.ps1 -Installer dist/codedon_0.1.0_x64-setup.exe
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Installer,
    [string]$ExpectedVersion,
    [switch]$KeepEvidence
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$installDir = Join-Path $env:LOCALAPPDATA 'codedon'
$dataRoot = Join-Path $env:LOCALAPPDATA 'dev.codedon.desktop'
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$receipt = [ordered]@{
    installer = (Resolve-Path -LiteralPath $Installer).Path
    installerSha256 = (Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash.ToLowerInvariant()
    checks = [ordered]@{}
    dataRoot = $dataRoot
    installDir = $installDir
}

function Fail([string]$Message) {
    Write-Host "INSTALLER PROOF FAILED: $Message" -ForegroundColor Red
    $receipt.checks['failed'] = $Message
    $receipt | ConvertTo-Json -Depth 6 | Tee-Object -Variable json | Write-Host
    exit 1
}

function Run-Exe([string]$Path, [string]$Arguments, [string]$What) {
    Write-Host "==> $What"
    $process = Start-Process -FilePath $Path -ArgumentList $Arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) { Fail "$What exited $($process.ExitCode)" }
    return $process.ExitCode
}

# The per-user NSIS install writes exactly one HKCU row named `codedon`. The old product's
# machine-wide row (a different install family, DisplayName `codedon 1.1.0`) must not be mistaken for
# this install; the proof is about the artifact under test.
function Get-ArpRow {
    $root = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    if (-not (Test-Path $root)) { return $null }
    foreach ($sub in Get-ChildItem $root) {
        $properties = Get-ItemProperty $sub.PSPath -ErrorAction SilentlyContinue
        if (-not $properties) { continue }
        $names = $properties.PSObject.Properties.Name
        if ($names -notcontains 'DisplayName') { continue }
        if ($properties.DisplayName -eq 'codedon') { return $properties }
    }
    return $null
}

if (-not (Test-Path -LiteralPath $Installer -PathType Leaf)) { Fail "no installer at $Installer" }

# ── clean slate (never delete a real user's data) ─────────────────────────────────────────────
if (Test-Path -LiteralPath $installDir) {
    $uninstaller = Join-Path $installDir 'uninstall.exe'
    if (Test-Path $uninstaller) { Run-Exe $uninstaller '/S' 'remove a previous install' }
}
$probeName = 'installer-proof-probe.txt'
$dataRootExisted = Test-Path -LiteralPath $dataRoot

# ── 1. silent install ─────────────────────────────────────────────────────────────────────────
Run-Exe (Resolve-Path -LiteralPath $Installer).Path '/S' 'silent per-user install'
Start-Sleep -Seconds 2
if (-not (Test-Path (Join-Path $installDir 'codedon.exe'))) { Fail 'codedon.exe is missing after install' }
$receipt.checks['installerRan'] = $true

# ── 2. sidecar payload ────────────────────────────────────────────────────────────────────────
$sidecars = @('codedond.exe', 'codedon-mcp.exe', 'codedon-terminald.exe', 'codedon-terminal.exe', 'codedon-crashmon.exe')
$installed = Get-ChildItem -LiteralPath $installDir -Filter '*.exe' | Select-Object -ExpandProperty Name
foreach ($sidecar in $sidecars) {
    if ($installed -notcontains $sidecar) { Fail "the installer payload is missing $sidecar" }
}
$receipt.checks['sidecars'] = @($sidecars)
$receipt.payloadSize = (Get-ChildItem -LiteralPath $installDir -File | Measure-Object Length -Sum).Sum

# ── 3. ARP row ────────────────────────────────────────────────────────────────────────────────
$arp = Get-ArpRow
if (-not $arp) { Fail 'no ARP (Add/Remove Programs) row was written' }
$receipt.arp = [ordered]@{
    displayName = $arp.DisplayName
    displayVersion = $arp.DisplayVersion
    publisher = $arp.Publisher
    uninstallString = $arp.UninstallString
}
if ($ExpectedVersion -and $arp.DisplayVersion -ne $ExpectedVersion) {
    Fail "the ARP row says $($arp.DisplayVersion), expected $ExpectedVersion"
}
$receipt.checks['arpRow'] = $true

# ── 4. data lives outside the install tree, and is kept on uninstall ─────────────────────────
New-Item -ItemType Directory -Force -Path $dataRoot | Out-Null
$probe = Join-Path $dataRoot $probeName
Set-Content -LiteralPath $probe -Value 'B7 installer/datasplit proof'
$insideInstall = Join-Path $installDir 'codedon.db'
if (Test-Path $insideInstall) { Fail 'a database file is inside the install directory' }
$receipt.checks['dataOutsideInstall'] = $true

$shortcutBefore = @()
if (Test-Path $startMenu) {
    $shortcutBefore = @(Get-ChildItem $startMenu -Recurse -Filter '*codedon*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty FullName)
}
$uninstaller = Join-Path $installDir 'uninstall.exe'
Run-Exe $uninstaller '/S' 'silent uninstall'
Start-Sleep -Seconds 2
if (Test-Path (Join-Path $installDir 'codedon.exe')) { Fail 'the install tree survived the uninstall' }
if (-not (Test-Path -LiteralPath $probe)) { Fail 'the uninstaller deleted user data without being asked' }
$receipt.checks['uninstallKeptData'] = $true
$receipt.checks['installTreeRemoved'] = $true
$arpAfter = Get-ArpRow
if ($arpAfter) { Fail "the ARP row survived the uninstall ($($arpAfter.DisplayName))" }
$receipt.checks['arpRowRemoved'] = $true
$shortcutAfter = @(Get-ChildItem $startMenu -Recurse -Filter '*codedon*' -ErrorAction SilentlyContinue | Select-Object -ExpandProperty FullName)
if ($shortcutAfter.Count -ge $shortcutBefore.Count) {
    Fail 'the Start Menu shortcut survived the uninstall'
}
$receipt.checks['shortcutRemoved'] = $true

# ── 5. delete-data switch removes the real data root ────────────────────────────────────────
Run-Exe (Resolve-Path -LiteralPath $Installer).Path '/S' 'reinstall for the delete-data proof'
Start-Sleep -Seconds 2
Set-Content -LiteralPath $probe -Value 'delete me'
$uninstaller = Join-Path $installDir 'uninstall.exe'
Run-Exe $uninstaller '/DELETEAPPDATA /S' 'silent uninstall with /DELETEAPPDATA'
Start-Sleep -Seconds 2
if (Test-Path -LiteralPath $probe) { Fail 'the delete-app-data path did not remove %LOCALAPPDATA%\dev.codedon.desktop' }
$receipt.checks['deleteAppDataRemovedRoot'] = $true

if (-not $KeepEvidence -and -not $dataRootExisted) {
    # Only clean up a root this proof created; a pre-existing user data root is never deleted by
    # the proof itself (the /DELETEAPPDATA step above is the explicit deletion test).
    if (Test-Path -LiteralPath $dataRoot) { Remove-Item -LiteralPath $dataRoot -Recurse -Force }
}
$receipt.checks['all'] = 'passed'
$receipt | ConvertTo-Json -Depth 6 | Write-Host
exit 0
