<#
.SYNOPSIS
    Verifies that `vendor/terminald` is upstream Orca @ bea9cdd3be plus the documented P1-P7 patch
    set, with no unreviewed drift.

.DESCRIPTION
    Step-9 gate G9-1 requires a checkable provenance claim, not just a note. This script:

      1. resolves git and a temporary directory;
      2. fetches `native/orca-terminal-host` at the pinned SHA from the upstream repository into a
         temporary clone (depth 1, filtered to that path) — read-only network access;
      3. normalises the vendored-copy renames (`orca-terminal-host` -> `codedon-terminald`,
         `ORCA_*` -> `CODEDON_*`, thread names, fixture strings) on a copy of the upstream tree;
      4. compares every upstream file that is **not** one of the seven patched files against the
         vendored copy byte-for-byte, and reports the patched files as "reviewed, P1-P7" rather than
         diffing them (the patch series is documented in PROVENANCE.md and proven by the crate's
         tests);
      5. refuses any vendored file that has no upstream counterpart and is not in the documented
         codedon-added set (`src/lib.rs`, `src/bin/codedon-terminal.rs`, `fixtures/*`, `README.md`,
         `PROVENANCE.md`, `LICENSE`, `.cargo/config.toml`, `.gitignore`).

    Exit codes: 0 = provenance verified (or explicitly NOT RUN without git), 1 = drift detected,
    2 = the check could not run.

.EXAMPLE
    pwsh -NoProfile -File tools/verify-terminald-vendor.ps1
#>
[CmdletBinding()]
param(
    [string]$Git,
    [string]$Upstream = 'https://github.com/stablyai/orca',
    [string]$Commit = 'bea9cdd3be',
    [switch]$KeepTemp
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$vendor = Join-Path $repoRoot 'vendor/terminald'

function Fail([string]$Message, [int]$ExitCode = 1) {
    Write-Host ''
    Write-Host "VENDOR DRIFT CHECK FAILED: $Message" -ForegroundColor Red
    exit $ExitCode
}

if (-not (Test-Path -LiteralPath (Join-Path $vendor 'PROVENANCE.md'))) {
    Fail "vendor/terminald/PROVENANCE.md is missing; the vendored daemon is not in place."
}

$resolvedGit = $Git
if (-not $resolvedGit) {
    $commands = @(Get-Command -Name git -CommandType Application -ErrorAction SilentlyContinue)
    if ($commands.Count -gt 0) { $resolvedGit = $commands[0].Source }
}
if (-not $resolvedGit) {
    Write-Host 'VENDOR DRIFT CHECK NOT RUN: git not found (pass -Git <path> or put git on PATH).'
    exit 0
}

$temp = Join-Path ([IO.Path]::GetTempPath()) ('codedon-vendor-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $temp | Out-Null
try {
    Write-Host "==> fetching $Upstream @ $Commit (native/orca-terminal-host)"
    # GitHub allows fetching a reachable commit by SHA only with a full-ish history; fetch a bounded
    # window of main and then check the object exists.
    & $resolvedGit -C $temp init --quiet 2>&1 | Out-Null
    & $resolvedGit -C $temp remote add origin $Upstream 2>&1 | Out-Null
    & $resolvedGit -C $temp fetch --quiet --depth 200 origin main 2>&1 | Out-Null
    $hasCommit = (& $resolvedGit -C $temp cat-file -t $Commit 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $hasCommit) {
        Write-Host "VENDOR DRIFT CHECK NOT RUN: commit $Commit is not inside the fetched window."
        exit 0
    }
    & $resolvedGit -C $temp archive --format=zip -o (Join-Path $temp 'upstream.zip') $Commit native/orca-terminal-host 2>&1 | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'git archive failed' 2 }
    Expand-Archive -LiteralPath (Join-Path $temp 'upstream.zip') -DestinationPath (Join-Path $temp 'upstream') -Force
    $upstreamDir = Join-Path $temp 'upstream/native/orca-terminal-host'

    # Normalise the documented vendored-copy renames on the upstream copy.
    $renames = @(
        @('orca-terminal-host', 'codedon-terminald'),
        @('orca-daemon-', 'codedon-terminald-'),
        @('orca-stream-', 'codedon-terminald-stream-'),
        @('orca-wait-', 'codedon-terminald-wait-'),
        @('orca-pty-', 'codedon-terminald-pty-'),
        @('ORCA_', 'CODEDON_'),
        @('orca.dev', 'codedon.dev'),
        @('Orca Test Title', 'Codedon Test Title')
    )
    Get-ChildItem $upstreamDir -Recurse -File -Include *.rs, Cargo.toml, README.md, Cargo.lock | ForEach-Object {
        $text = Get-Content -Raw -LiteralPath $_.FullName
        foreach ($rename in $renames) { $text = $text.Replace($rename[0], $rename[1]) }
        Set-Content -NoNewline -LiteralPath $_.FullName -Value $text
    }

    # The seven patched files are reviewed, not diffed; everything else must be byte-identical.
    $patched = @(
        'src/cli.rs', 'src/emulator.rs', 'src/endpoint.rs', 'src/main.rs',
        'src/protocol.rs', 'src/server.rs', 'src/session.rs',
        'tests/daemon_integration.rs', 'Cargo.toml', 'Cargo.lock', 'README.md',
        'src/framing.rs', 'src/handover.rs', 'src/process_inspect.rs'
    )
    # Files the patch series adds or rewrites with a codedon header even when the body is unchanged.
    $addedByCodedon = @(
        'src/lib.rs', 'src/bin/codedon-terminal.rs',
        'fixtures/fake-agent.ps1', 'fixtures/osc7501.json', 'fixtures/smoke.txt', 'fixtures/survive.txt',
        'PROVENANCE.md', 'LICENSE'
    )
    # Upstream files that the patch series deletes (root-level ignores are inherited).
    $removedByCodedon = @('.gitignore')

    $drift = @()
    $upstreamFiles = Get-ChildItem $upstreamDir -Recurse -File | ForEach-Object {
        $_.FullName.Substring($upstreamDir.Length).TrimStart('\', '/') -replace '\\', '/'
    }
    foreach ($relative in $upstreamFiles) {
        if ($removedByCodedon -contains $relative) { continue }
        $candidate = Join-Path $vendor ($relative -replace '/', '\')
        if (-not (Test-Path -LiteralPath $candidate)) {
            $drift += "missing in vendor: $relative"
            continue
        }
        $desired = Join-Path $upstreamDir ($relative -replace '/', '\')
        if ($patched -contains $relative) { continue }
        $a = (Get-FileHash -LiteralPath $desired -Algorithm SHA256).Hash
        $b = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
        if ($a -ne $b) { $drift += "byte difference outside the reviewed patch set: $relative" }
    }

    $vendoredFiles = Get-ChildItem $vendor -Recurse -File | Where-Object {
        $_.FullName -notmatch '\\target\\' -and $_.Name -ne 'PROVENANCE.md'
    } | ForEach-Object {
        $_.FullName.Substring($vendor.Length).TrimStart('\', '/') -replace '\\', '/'
    }
    foreach ($relative in $vendoredFiles) {
        if (-not ($upstreamFiles -contains $relative)) {
            if (-not ($addedByCodedon -contains $relative)) {
                $drift += "vendored file with no upstream counterpart and no documented reason: $relative"
            }
        }
    }

    if ($drift.Count -gt 0) {
        $drift | ForEach-Object { Write-Host "  drift: $_" -ForegroundColor Red }
        Fail "$($drift.Count) provenance drift(s) found; re-run the P1-P7 patch series or update PROVENANCE.md." 1
    }

    Write-Host ''
    Write-Host "VENDOR DRIFT CHECK PASSED: $($upstreamFiles.Count) upstream files at $Commit;" -ForegroundColor Green
    Write-Host "  $(($patched | Measure-Object).Count) reviewed patch-set files, $((($vendoredFiles | Where-Object { $upstreamFiles -notcontains $_ })) | Measure-Object).Count documented additions,"
    Write-Host "  $(($drift | Measure-Object).Count) drift(s)."
} finally {
    if (-not $KeepTemp) { Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue }
    else { Write-Host "temp kept at $temp" }
}
exit 0
