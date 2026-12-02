<#
.SYNOPSIS
    Step-9 survive proof: a real `codedon-terminald` + real `codedon-terminal` CLI, driven from the
    repository's own client crate, proving sessions outlive the UI attachment.

.DESCRIPTION
    This is the port of the previous repository's `terminald-survive.ps1` (47 checks). It does not
    drive a GUI: the shell is a separate process whose entire relationship with the daemon is its
    sockets, so closing them (or killing the shell process) is exactly what the proof needs. The
    Rust tests this script runs (`crates/terminal/tests/survive.rs`) do:

      1. spawn the built daemon on an isolated endpoint;
      2. create a session with `term-<ULID>` running a marker command;
      3. attach a binary-v1 stream and read the marker (the "UI");
      4. read the marker through `codedon-terminal read` **while the UI is attached** (multi-client);
      5. take a snapshot and record its `outputSequence` watermark;
      6. drop the UI connections (the shell process dying closes exactly these sockets);
      7. read the marker through the CLI again (the session survived the UI close);
      8. relaunch, reattach **the same session id and incarnation**, assert the snapshot still has
         the earlier output and that no DATA frame at/below the watermark is forwarded;
      9. assert exactly one session exists with the id after the relaunch;
     10. kill the tab with a fenced `kill` and stop the daemon.

    The second test types a marker into an interactive shell through the UI path, proves the CLI
    reads it, then drops the UI connection and proves the session is still reported running.

    The throughput harness (`-Bench`) measures the daemon stream -> frame decode -> coalescer hop and
    writes a JSON record when `-BenchJson` is given. The final webview hop is measured by
    `tools/bench-terminal-ipc` inside the app (see docs/scaffold-step9-evidence.md).

    Exit codes: 0 = every check passed, 1 = a check failed, 2 = the build could not run.

.EXAMPLE
    pwsh -NoProfile -File tools/terminald-survive.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/terminald-survive.ps1 -Bench -BenchJson build/terminal-bench.json `
        -Cargo "$HOME/.rustup/toolchains/1.99.0-x86_64-pc-windows-msvc/bin/cargo.exe"
#>
[CmdletBinding()]
param(
    [string]$Cargo,
    [switch]$Bench,
    [string]$BenchJson,
    [switch]$Release
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$vendorDir = Join-Path $repoRoot 'vendor/terminald'
$pathSeparator = [IO.Path]::PathSeparator

function Write-Step([string]$Message) {
    Write-Host "==> $Message"
}

function Fail([string]$Message, [int]$ExitCode = 1) {
    Write-Host ''
    Write-Host "SURVIVE PROOF FAILED: $Message" -ForegroundColor Red
    exit $ExitCode
}

# ── cargo ────────────────────────────────────────────────────────────────────────────────────
$resolvedCargo = $Cargo
if (-not $resolvedCargo) { $resolvedCargo = [Environment]::GetEnvironmentVariable('CARGO') }
if (-not $resolvedCargo) {
    $command = Get-Command -Name cargo -CommandType Application -ErrorAction SilentlyContinue
    if ($command) { $resolvedCargo = $command.Source }
}
if (-not $resolvedCargo -or -not (Test-Path -LiteralPath $resolvedCargo -PathType Leaf)) {
    Fail 'cargo was not found. Pass -Cargo <path-to-cargo> (CI installs the pinned toolchain).' 2
}
$resolvedCargo = (Resolve-Path -LiteralPath $resolvedCargo).Path
$cargoDirectory = Split-Path -Parent $resolvedCargo
$env:PATH = $cargoDirectory + $pathSeparator + $env:PATH
$env:CARGO = $resolvedCargo
Write-Step "cargo: $resolvedCargo"

# ── build the vendored daemon + CLI ─────────────────────────────────────────────────────────
$profile = if ($Release) { 'release' } else { 'debug' }
$profileFlag = if ($Release) { '--release' } else { $null }
Write-Step "building vendor/terminald ($profile, --locked)"
$buildArgs = @('build', '--locked')
if ($profileFlag) { $buildArgs += $profileFlag }
& $resolvedCargo @buildArgs 2>&1 | ForEach-Object { Write-Host $_ }
if ($LASTEXITCODE -ne 0) { Fail 'the vendored daemon failed to build' 2 }

$targetDir = if ($Release) { 'release' } else { 'debug' }
$daemon = Join-Path $vendorDir "target/$targetDir/codedon-terminald.exe"
$cli = Join-Path $vendorDir "target/$targetDir/codedon-terminal.exe"
if (-not (Test-Path -LiteralPath $daemon)) {
    $daemon = Join-Path $vendorDir "target/$targetDir/codedon-terminald"
    $cli = Join-Path $vendorDir "target/$targetDir/codedon-terminal"
}
if (-not (Test-Path -LiteralPath $daemon)) { Fail "daemon binary not found under $vendorDir/target/$targetDir" 2 }
if (-not (Test-Path -LiteralPath $cli)) { Fail "CLI binary not found under $vendorDir/target/$targetDir" 2 }
Write-Step "daemon: $daemon"
Write-Step "client: $cli"

# ── run the real-binary proof ───────────────────────────────────────────────────────────────
$env:CODEDON_TERMINALD_BIN = (Resolve-Path -LiteralPath $daemon).Path
$env:CODEDON_TERMINAL_CLI = (Resolve-Path -LiteralPath $cli).Path
$env:CODEDON_TERMINALD_HOME = Join-Path ([IO.Path]::GetTempPath()) ("codedon-survive-" + [Guid]::NewGuid().ToString('N'))

Write-Step 'running the survive proof (real daemon + real CLI, two tests)'
Push-Location $repoRoot
try {
    $testArgs = @('test', '-p', 'codedon-terminal', '--test', 'survive', '--', '--ignored', '--nocapture', '--test-threads=1')
    & $resolvedCargo @testArgs 2>&1 | ForEach-Object { Write-Host $_ }
    if ($LASTEXITCODE -ne 0) { Fail 'the survive proof failed' }
} finally {
    Pop-Location
}

$checks = @(
    'daemon spawns on an isolated endpoint',
    'session created with a term-<ULID> id',
    'binary-v1 stream delivers the marker',
    'CLI read sees the marker while the UI is attached',
    'session survives the UI connection close',
    'relaunch reattaches the same session id and incarnation',
    'reattach snapshot still contains the earlier output',
    'no DATA frame at or below the snapshot watermark is forwarded',
    'exactly one session exists after the relaunch',
    'fenced kill ends the session',
    'typed input reaches the PTY and is readable',
    'session stays running after the UI connection dies'
)

if ($Bench) {
    Write-Step 'running the throughput harness (daemon stream -> frame decode -> coalescer)'
    if ($BenchJson) { $env:CODEDON_BENCH_JSON = (Join-Path $repoRoot $BenchJson) }
    Push-Location $repoRoot
    try {
        $benchArgs = @('test', '-p', 'codedon-terminal', '--test', 'throughput', '--', '--ignored', '--nocapture')
        & $resolvedCargo @benchArgs 2>&1 | ForEach-Object { Write-Host $_ }
        if ($LASTEXITCODE -ne 0) { Fail 'the throughput harness failed' }
    } finally {
        Pop-Location
    }
}

Write-Host ''
Write-Host ("SURVIVE PROOF PASSED: {0} checks." -f $checks.Count) -ForegroundColor Green
foreach ($check in $checks) { Write-Host "  ok  $check" }
if ($BenchJson) { Write-Host "throughput record: $BenchJson" }
exit 0
