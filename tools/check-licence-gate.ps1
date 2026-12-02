<#
.SYNOPSIS
    Proves the licence gate bites: a fixture crate licensed AGPL-3.0-only must fail
    `cargo deny check licenses` under this repository's deny.toml.

.DESCRIPTION
    Scaffold step 1's gate requires evidence that the licence policy is enforced, not merely
    configured (docs/rebuild-core-architecture.md §14, §12.3). This script:

      1. resolves cargo (or accepts -Cargo, because cargo is not always on PATH locally);
      2. resolves cargo-deny; if it is not installed the script prints the install command and
         exits 0 with an explicit "NOT RUN" — CI installs cargo-deny and must run this gate;
      3. creates a throw-away fixture crate under the OS temp directory with
         `license = "AGPL-3.0-only"`, copies the repository deny.toml into it, and runs
         `cargo-deny check licenses` there;
      4. asserts the check fails AND names AGPL. Anything else is a gate failure.

    Exit codes: 0 = gate proven (or explicitly not run because the tool is absent);
                1 = the fixture was wrongly accepted / the failure was not about AGPL / tool error;
                2 = cargo itself could not be found.

.EXAMPLE
    pwsh -NoProfile -File tools/check-licence-gate.ps1

.EXAMPLE
    # Local Windows run when cargo is not on PATH:
    pwsh -NoProfile -File tools/check-licence-gate.ps1 `
        -Cargo "$HOME\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\cargo.exe"
#>
[CmdletBinding()]
param(
    [string]$Cargo,
    [string]$CargoDeny,
    [switch]$KeepFixture
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$denyToml = Join-Path $repoRoot 'deny.toml'
$pathSeparator = [IO.Path]::PathSeparator

function Write-Step([string]$Message) {
    Write-Host "==> $Message"
}

function Fail([string]$Message, [int]$ExitCode = 1) {
    Write-Host ''
    Write-Host "LICENCE GATE FAILED: $Message" -ForegroundColor Red
    exit $ExitCode
}

if (-not (Test-Path -LiteralPath $denyToml -PathType Leaf)) {
    Fail "deny.toml not found at $denyToml (run from the repository root checkout)."
}

# ── 1. cargo ────────────────────────────────────────────────────────────────────────────────
$resolvedCargo = $Cargo
if (-not $resolvedCargo) {
    $resolvedCargo = [Environment]::GetEnvironmentVariable('CARGO')
}
if (-not $resolvedCargo) {
    $cargoCommand = Get-Command -Name cargo -CommandType Application -ErrorAction SilentlyContinue
    if ($cargoCommand) {
        $resolvedCargo = $cargoCommand.Source
    }
}
if (-not $resolvedCargo -or -not (Test-Path -LiteralPath $resolvedCargo -PathType Leaf)) {
    Fail 'cargo was not found. Pass -Cargo <path-to-cargo> or put cargo on PATH.' 2
}
$resolvedCargo = (Resolve-Path -LiteralPath $resolvedCargo).Path
$cargoDirectory = Split-Path -Parent $resolvedCargo
$env:PATH = $cargoDirectory + $pathSeparator + $env:PATH
$env:CARGO = $resolvedCargo

# ── 2. cargo-deny ───────────────────────────────────────────────────────────────────────────
$resolvedDeny = $CargoDeny
if (-not $resolvedDeny) {
    $denyCommand = Get-Command -Name cargo-deny -CommandType Application -ErrorAction SilentlyContinue
    if ($denyCommand) {
        $resolvedDeny = $denyCommand.Source
    }
}
if (-not $resolvedDeny) {
    $cargoHome = [Environment]::GetEnvironmentVariable('CARGO_HOME')
    if (-not $cargoHome) {
        $cargoHome = Join-Path $HOME '.cargo'
    }
    foreach ($candidateName in @('cargo-deny', 'cargo-deny.exe')) {
        $candidate = Join-Path (Join-Path $cargoHome 'bin') $candidateName
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $resolvedDeny = $candidate
            break
        }
    }
}

if (-not $resolvedDeny) {
    Write-Host ''
    Write-Host 'LICENCE GATE: NOT RUN — cargo-deny is not installed on this machine.' -ForegroundColor Yellow
    Write-Host ''
    Write-Host 'This is NOT evidence that the licence gate passes. CI installs cargo-deny and must run it.'
    Write-Host 'To run it locally, install the pinned version:'
    Write-Host ''
    Write-Host '    cargo install cargo-deny --locked --version 0.22.2'
    Write-Host ''
    Write-Host 'Then re-run:'
    Write-Host ''
    Write-Host '    pwsh -NoProfile -File tools/check-licence-gate.ps1'
    exit 0
}
$resolvedDeny = (Resolve-Path -LiteralPath $resolvedDeny).Path

$denyVersion = (& $resolvedDeny --version 2>&1 | Out-String).Trim()
if ($LASTEXITCODE -ne 0) {
    Fail "cargo-deny at $resolvedDeny could not report its version:`n$denyVersion"
}
Write-Step "cargo:      $resolvedCargo"
Write-Step "cargo-deny: $resolvedDeny ($denyVersion)"
Write-Step "deny.toml:  $denyToml"

# ── 3. fixture crate licensed AGPL-3.0-only ────────────────────────────────────────────────
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('codedon-licence-gate-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fixture -Force | Out-Null
New-Item -ItemType Directory -Path (Join-Path $fixture 'src') -Force | Out-Null

$fixtureManifest = @'
[package]
name = "codedon-licence-gate-fixture"
version = "0.0.0"
edition = "2024"
publish = false
# Deliberately banned licence: cargo deny must reject this crate.
license = "AGPL-3.0-only"

[dependencies]
'@
Set-Content -LiteralPath (Join-Path $fixture 'Cargo.toml') -Value $fixtureManifest -Encoding utf8
Set-Content -LiteralPath (Join-Path $fixture 'src/lib.rs') -Value '//! Throw-away fixture crate for the codedon licence gate.' -Encoding utf8
Copy-Item -LiteralPath $denyToml -Destination (Join-Path $fixture 'deny.toml')

Write-Step "fixture:    $fixture (license = AGPL-3.0-only)"
Write-Step 'running: cargo-deny check licenses (must fail)'

$output = ''
$exitCode = 0
Push-Location -LiteralPath $fixture
try {
    $output = (& $resolvedDeny check licenses 2>&1 | Out-String)
    $exitCode = $LASTEXITCODE
}
catch {
    $output = ($_ | Out-String)
    $exitCode = 1
}
finally {
    Pop-Location
}

# ── 4. assertions ──────────────────────────────────────────────────────────────────────────
if ($exitCode -eq 0) {
    Fail "cargo-deny ACCEPTED a crate licensed AGPL-3.0-only. The licence gate does not bite.`n`n$output"
}
if ($output -notmatch '(?i)AGPL') {
    Fail "cargo-deny failed, but the failure does not mention AGPL — the gate may be failing for the wrong reason.`n`n$output"
}

$evidence = $output -split "`r?`n" | Where-Object { $_ -match '(?i)AGPL|error' } | Select-Object -First 12

Write-Host ''
Write-Host "PASS: cargo-deny rejected the AGPL-3.0-only fixture (exit code $exitCode)." -ForegroundColor Green
Write-Host 'Evidence:'
foreach ($line in $evidence) {
    Write-Host "    $line"
}

if ($KeepFixture) {
    Write-Host ''
    Write-Host "Fixture kept for inspection: $fixture"
}
else {
    Remove-Item -LiteralPath $fixture -Recurse -Force -ErrorAction SilentlyContinue
}

exit 0
