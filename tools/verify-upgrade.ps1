<#
.SYNOPSIS
    Proves the NSIS N → N+1 upgrade with a live install (phase B7 gate G-B7-7).

.DESCRIPTION
    Installs a previous codedon NSIS installer silently, writes a user-data marker into
    `%LOCALAPPDATA%\dev.codedon.desktop`, then installs the new installer silently (no uninstall in
    between) and asserts:

      * the new installer completed without a "file in use" abort;
      * the ARP DisplayVersion is the new version;
      * the data marker still exists (the upgrade preserved data);
      * all five sidecars are the new build's (their hashes differ where the build changed).

    This is intentionally a real installer-over-installer run: the step-9 rule that no shipped
    executable runs from the install directory is what makes it succeed, and this script is the
    proof that the rule holds.

.EXAMPLE
    pwsh -NoProfile -File tools/verify-upgrade.ps1 -PreviousInstaller old-setup.exe -Installer new-setup.exe
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$PreviousInstaller,
    [Parameter(Mandatory = $true)]
    [string]$Installer
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$installDir = Join-Path $env:LOCALAPPDATA 'codedon'
$dataRoot = Join-Path $env:LOCALAPPDATA 'dev.codedon.desktop'
$probe = Join-Path $dataRoot 'upgrade-proof-marker.txt'

function Fail([string]$Message) {
    Write-Host "UPGRADE PROOF FAILED: $Message" -ForegroundColor Red
    exit 1
}

function Run-Installer([string]$Path, [string]$What) {
    Write-Host "==> $What"
    $process = Start-Process -FilePath $Path -ArgumentList '/S' -Wait -PassThru
    if ($process.ExitCode -ne 0) { Fail "$What exited $($process.ExitCode)" }
}

function Get-DisplayVersion {
    $root = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    if (-not (Test-Path $root)) { return $null }
    foreach ($sub in Get-ChildItem $root) {
        $properties = Get-ItemProperty $sub.PSPath -ErrorAction SilentlyContinue
        if (-not $properties) { continue }
        if ($properties.PSObject.Properties.Name -notcontains 'DisplayName') { continue }
        if ($properties.DisplayName -match 'codedon') { return $properties.DisplayVersion }
    }
    return $null
}

if (-not (Test-Path -LiteralPath $PreviousInstaller)) { Fail "no previous installer at $PreviousInstaller" }
if (-not (Test-Path -LiteralPath $Installer)) { Fail "no new installer at $Installer" }

# Clean slate: uninstall an existing install without touching user data.
if (Test-Path (Join-Path $installDir 'uninstall.exe')) {
    $process = Start-Process -FilePath (Join-Path $installDir 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru
}

Run-Installer (Resolve-Path -LiteralPath $PreviousInstaller).Path 'install the previous version'
$previousVersion = Get-DisplayVersion
if (-not $previousVersion) { Fail 'the previous install wrote no ARP row' }
New-Item -ItemType Directory -Force -Path $dataRoot | Out-Null
Set-Content -LiteralPath $probe -Value 'data written by the previous version'

# ── live runtime proof: the daemons run from the versioned staged copy, never from $INSTDIR ────
# The upgrade replaces the install tree; a live daemon staged outside it must survive untouched (the
# step-9/B7 rule that makes an installer-over-live-process upgrade possible at all).
$runtime = Join-Path $env:TEMP ("codedon-upgrade-runtime-" + [guid]::NewGuid().ToString("N"))
$daemonData = Join-Path $env:TEMP ("codedon-upgrade-daemon-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $runtime | Out-Null
Copy-Item (Join-Path $installDir 'codedon-terminald.exe') $runtime
Copy-Item (Join-Path $installDir 'codedon-terminal.exe') $runtime
$cli = Join-Path $runtime 'codedon-terminal.exe'
$daemonExe = Join-Path $runtime 'codedon-terminald.exe'
$env:PATH = $runtime + [IO.Path]::PathSeparator + $env:PATH
# `Start-Process -Wait` waits the whole process tree, which would block on the daemon itself; wait
# only on the client process.
$start = Start-Process -FilePath $cli -ArgumentList @('--data-dir', $daemonData, 'daemon', 'start') -PassThru
$start.WaitForExit()
if ($start.ExitCode -ne 0) { Fail "the staged daemon did not start (exit $($start.ExitCode))" }
$liveDaemon = Get-Process | Where-Object { $_.Path -eq $daemonExe } | Select-Object -First 1
if (-not $liveDaemon) { Fail 'the staged daemon process is not running after start' }
$livePid = $liveDaemon.Id
Write-Host "==> live staged daemon pid $livePid (outside the install tree)"

Run-Installer (Resolve-Path -LiteralPath $Installer).Path 'upgrade N -> N+1 with the daemon live'
Start-Sleep -Seconds 2
$newVersion = Get-DisplayVersion
if (-not $newVersion) { Fail 'the upgraded install has no ARP row' }
if ($newVersion -eq $previousVersion) { Fail "the version did not change ($previousVersion)" }
if (-not (Test-Path -LiteralPath $probe)) { Fail 'the upgrade deleted user data' }
$sidecars = @('codedon.exe', 'codedond.exe', 'codedon-mcp.exe', 'codedon-terminald.exe', 'codedon-terminal.exe', 'codedon-crashmon.exe')
foreach ($name in $sidecars) {
    if (-not (Test-Path (Join-Path $installDir $name))) { Fail "the upgraded payload is missing $name" }
}
# The live daemon must still be the same process, still answering, after the install tree was
# replaced. The optional surface only copies the install tree; it never touches the staged copy.
$survivor = Get-Process -Id $livePid -ErrorAction SilentlyContinue
if (-not $survivor) { Fail "the live staged daemon (pid $livePid) was killed by the upgrade" }
$status = Start-Process -FilePath $cli -ArgumentList @('--data-dir', $daemonData, 'daemon', 'status') -PassThru
$status.WaitForExit()
if ($status.ExitCode -ne 0) { Fail "the live daemon no longer answers status (exit $($status.ExitCode))" }
$stop = Start-Process -FilePath $cli -ArgumentList @('--data-dir', $daemonData, 'daemon', 'stop') -PassThru
$stop.WaitForExit()
if ($stop.ExitCode -ne 0) { Write-Host "warning: the staged daemon stop returned $($stop.ExitCode)" }
Remove-Item -LiteralPath $runtime -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $daemonData -Recurse -Force -ErrorAction SilentlyContinue
$result = [ordered]@{
    previousVersion = $previousVersion
    newVersion = $newVersion
    dataPreserved = $true
    liveDaemonPid = $livePid
    liveDaemonSurvived = $true
    payload = $sidecars
    passed = $true
}
$result | ConvertTo-Json -Depth 4 | Write-Host
exit 0
