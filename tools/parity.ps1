<#
.SYNOPSIS
    The B8.10 parity evidence harness: run the 35-surface capture suite and gate the artefacts.

.DESCRIPTION
    Reads docs/parity/old-captures.json (one row per old `scraplibrary/docs/img/ide-*.png` capture),
    runs the Playwright parity capture spec against the production Vite bundle (Chromium = the
    WebView2 proxy), then verifies that every one of the 35 mapped captures exists on disk, is
    non-blank (larger than 2 KiB) and has its committed aria snapshot.

    It rewrites two generated files:

      docs/parity/manifest.json   machine-readable: old name, new file, spec, sha256, status, aria
      docs/parity/REPORT.md       the human-readable 35/35 table

    The script exits 0 **only** when the capture suite passes and all 35 mapped captures are
    present and non-blank. Any missing/blank capture, missing aria snapshot, failed suite or a
    mapping that is not exactly 35 unique rows exits non-zero.

    Screenshots are not byte-stable across operating systems (font rendering, device scale), so the
    sha256 recorded here pins *this host's* committed capture set; CI regenerates its own hashes and
    uploads them as an artefact. The gate is presence + non-blankness + the suite exit code, which
    is the stable property.

.PARAMETER SkipRun
    Verify the committed artefacts without re-running the Playwright suite. CI may run the suite
    as its own step and then call this switch.

.PARAMETER Workers
    Playwright worker count for the capture suite (default 2).

.EXAMPLE
    pwsh -NoProfile -File tools/parity.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/parity.ps1 -SkipRun
#>
[CmdletBinding()]
param(
    [switch]$SkipRun,
    [int]$Workers = 2,
    [string]$RepoRoot = ''
)

$ErrorActionPreference = 'Stop'

$minBytes = 2048
$expected = 35

function Resolve-RepoRoot {
    param([string]$Explicit)
    if ($Explicit -ne '') {
        if (-not (Test-Path -LiteralPath $Explicit -PathType Container)) {
            throw "RepoRoot '$Explicit' is not a directory"
        }
        return (Resolve-Path -LiteralPath $Explicit).Path
    }
    return (Split-Path -Parent $PSScriptRoot)
}

$root = Resolve-RepoRoot $RepoRoot
$mappingPath = Join-Path $root 'docs/parity/old-captures.json'
$manifestPath = Join-Path $root 'docs/parity/manifest.json'
$reportPath = Join-Path $root 'docs/parity/REPORT.md'
$appRoot = Join-Path $root 'apps/codedon'

if (-not (Test-Path -LiteralPath $mappingPath)) {
    throw "missing mapping: $mappingPath"
}

$mapping = Get-Content -LiteralPath $mappingPath -Raw | ConvertFrom-Json
$rows = @($mapping.captures)
if ($rows.Count -ne $expected) {
    throw "docs/parity/old-captures.json must list exactly $expected captures; found $($rows.Count)"
}
$names = @($rows | ForEach-Object { $_.name })
$duplicates = @($names | Group-Object | Where-Object { $_.Count -gt 1 } | ForEach-Object { $_.Name })
if ($duplicates.Count -gt 0) {
    throw "duplicate capture names in the mapping: $($duplicates -join ', ')"
}
foreach ($row in $rows) {
    foreach ($field in @('name', 'old_file', 'new_file', 'aria_file', 'spec')) {
        if ([string]::IsNullOrWhiteSpace([string]$row.$field)) {
            throw "mapping row '$($row.name)' is missing '$field'"
        }
    }
}

Write-Host ''
Write-Host "codedon parity harness — $expected old surfaces" -ForegroundColor Cyan
Write-Host "  repo:    $root"
Write-Host "  mapping: docs/parity/old-captures.json"
Write-Host ''

$suiteExit = 0
if (-not $SkipRun) {
    if (-not (Test-Path -LiteralPath $appRoot -PathType Container)) {
        throw "missing web app: $appRoot"
    }
    Write-Host '→ running the parity capture suite (Chromium = WebView2 proxy)…' -ForegroundColor Cyan
    Push-Location $appRoot
    try {
        & pnpm exec playwright test 'e2e/parity.captures.spec.ts' '--project=chromium' "--workers=$Workers"
        $suiteExit = $LASTEXITCODE
    }
    finally {
        Pop-Location
    }
    if ($suiteExit -ne 0) {
        Write-Host "✗ the parity capture suite exited $suiteExit" -ForegroundColor Red
    }
    else {
        Write-Host '✓ the parity capture suite passed' -ForegroundColor Green
    }
}
else {
    Write-Host '→ skipping the capture suite (-SkipRun); verifying committed artefacts only' -ForegroundColor Yellow
}

function Get-Sha256 {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# The generated files are committed from both Windows and macOS, so they are written with LF
# unconditionally and without a BOM: a CRLF checkout would otherwise make the JSON/Markdown differ
# from the committed bytes on the other OS.
function Write-TextLf {
    param([string]$Path, [string]$Text)
    $normalized = $Text -replace "`r`n", "`n"
    [System.IO.File]::WriteAllText(
        $Path,
        $normalized,
        (New-Object System.Text.UTF8Encoding($false))
    )
}

$results = New-Object System.Collections.Generic.List[object]
$failures = New-Object System.Collections.Generic.List[string]

foreach ($row in $rows) {
    $newPath = Join-Path $root ([string]$row.new_file)
    $ariaPath = Join-Path $root ([string]$row.aria_file)
    $status = 'ported'
    $bytes = 0
    $sha = ''
    $ariaBytes = 0
    $ariaSha = ''

    if (-not (Test-Path -LiteralPath $newPath -PathType Leaf)) {
        $status = 'MISSING'
        $failures.Add("$($row.name): no capture at $($row.new_file)")
    }
    else {
        $item = Get-Item -LiteralPath $newPath
        $bytes = [int64]$item.Length
        if ($bytes -le $minBytes) {
            $status = 'BLANK'
            $failures.Add("$($row.name): capture is $bytes bytes (must be > $minBytes)")
        }
        else {
            $sha = Get-Sha256 $newPath
        }
    }

    if (Test-Path -LiteralPath $ariaPath -PathType Leaf) {
        $ariaItem = Get-Item -LiteralPath $ariaPath
        $ariaBytes = [int64]$ariaItem.Length
        $ariaSha = Get-Sha256 $ariaPath
        if ($ariaBytes -le 0) {
            $failures.Add("$($row.name): aria snapshot is empty")
            if ($status -eq 'ported') { $status = 'NO ARIA' }
        }
    }
    else {
        $failures.Add("$($row.name): no aria snapshot at $($row.aria_file)")
        if ($status -eq 'ported') { $status = 'NO ARIA' }
    }

    $results.Add([ordered]@{
            name       = [string]$row.name
            old_file   = [string]$row.old_file
            old_sha256 = if ($null -ne $row.old_sha256) { [string]$row.old_sha256 } else { '' }
            new_file   = [string]$row.new_file
            spec       = [string]$row.spec
            sha256     = $sha
            bytes      = $bytes
            aria_file  = [string]$row.aria_file
            aria_sha256 = $ariaSha
            aria_bytes = $ariaBytes
            assertions = @($row.assertions)
            status     = $status
            note       = if ($null -ne $row.note) { [string]$row.note } else { '' }
        })
}

$ported = @($results | Where-Object { $_.status -eq 'ported' }).Count
$missing = @($results | Where-Object { $_.status -ne 'ported' })
$allPorted = ($ported -eq $expected)
$ok = $allPorted -and ($suiteExit -eq 0)

$manifest = [ordered]@{
    schema      = 'codedon-parity-manifest/1'
    description = 'B8.10 parity evidence: one row per old ide-*.png capture, its committed new capture, the e2e assertion, the sha256 of the committed file at generation time, and the harness status.'
    generated_by = 'tools/parity.ps1'
    generated_at = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
    host        = [ordered]@{
        os        = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
        arch      = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        pwsh      = $PSVersionTable.PSVersion.ToString()
        webview_proxy = 'Chromium (Playwright Desktop Chrome channel) — a WebView2 proxy, not WebView2'
    }
    old_repo    = 'scraplibrary/docs/img/ide-*.png (read-only; never written by this harness)'
    mapping     = 'docs/parity/old-captures.json'
    gate        = [ordered]@{
        min_capture_bytes = $minBytes
        expected          = $expected
        captured          = $results.Count
        ported            = $ported
        suite_ran         = (-not $SkipRun)
        suite_exit        = $suiteExit
        result            = if ($ok) { 'PASS' } else { 'FAIL' }
    }
    captures    = $results
}
$manifestJson = $manifest | ConvertTo-Json -Depth 8
Write-TextLf -Path $manifestPath -Text $manifestJson

$date = [DateTime]::UtcNow.ToString('yyyy-MM-dd HH:mm:ssZ')
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# Parity capture matrix — 35 old surfaces → 35 committed captures')
$lines.Add('')
$lines.Add('*Generated by `tools/parity.ps1`. Do not edit by hand.*')
$lines.Add('')
$lines.Add("- Generated: ``$date`` (UTC) on ``$([System.Runtime.InteropServices.RuntimeInformation]::OSDescription)``")
$lines.Add("- Old set: ``scraplibrary/docs/img/ide-*.png`` — read-only, never modified. The mapping is pinned in [old-captures.json](old-captures.json) with each old file's size and SHA-256.")
$lines.Add('- New set: `docs/evidence/parity/ide-<name>.png` + `docs/evidence/parity/ide-<name>.aria.txt` (Chromium = the WebView2 proxy; the harness gate is presence + > 2 KiB + a non-empty aria snapshot).')
$lines.Add('- Behavioural assertions (and their WebKit runs) live in the per-phase specs named per row; this matrix is the artefact half of the same gate.')
$lines.Add('')
if ($ok) {
    $lines.Add("## Result: **$ported/$expected — PASS**")
}
else {
    $lines.Add("## Result: **$ported/$expected — FAIL**")
}
$lines.Add('')
if (-not $SkipRun) {
    $lines.Add("Capture suite: ``pnpm exec playwright test e2e/parity.captures.spec.ts --project=chromium --workers=$Workers`` exited **$suiteExit**.")
}
else {
    $lines.Add('Capture suite: skipped (`-SkipRun`); committed artefacts verified only.')
}
$lines.Add('')
$lines.Add('> **Native-only surface.** `ide-menu` is a Tauri *native* menu outside the webview, so it cannot be captured by Playwright. Its committed capture is the in-app **menu model** — the Settings → Keys table, whose labels and chords come from the same command table `apps/codedon/src-tauri/src/menu.rs` builds the native menu from; the native half is asserted by the `menu.rs` unit tests. This is the one capture that is a model/aria representation rather than the surface pixels.')
$lines.Add('')
$lines.Add('| # | old capture | new capture | spec (capture) | sha256 (new, this host) | bytes | aria | status |')
$lines.Add('| --- | --- | --- | --- | --- | --- | --- | --- |')
$index = 0
foreach ($result in $results) {
    $index += 1
    $shortSha = if ($result.sha256.Length -ge 16) { $result.sha256.Substring(0, 16) } else { $result.sha256 }
    $ariaCell = if ($result.aria_bytes -gt 0) { "$($result.aria_bytes) B" } else { '—' }
    $statusCell = if ($result.status -eq 'ported') { 'ported' } else { "**$($result.status)**" }
    $lines.Add("| $index | ``$($result.name)`` | [``$($result.new_file)``]($($result.new_file)) | ``$($result.spec)`` | ``$shortSha…`` | $($result.bytes) | $ariaCell | $statusCell |")
}
$lines.Add('')
$lines.Add('### Behavioural assertions per surface (run in Chromium **and** WebKit by the per-phase suites)')
$lines.Add('')
$lines.Add('| old capture | assertion(s) |')
$lines.Add('| --- | --- |')
foreach ($result in $results) {
    $refs = @($result.assertions)
    $cell = if ($refs.Count -gt 0) { ($refs | ForEach-Object { "``$_``" }) -join '<br>' } else { '—' }
    $lines.Add("| ``$($result.name)`` | $cell |")
}
$lines.Add('')
if ($missing.Count -gt 0) {
    $lines.Add('### Failures')
    $lines.Add('')
    foreach ($failure in $failures) {
        $lines.Add("- $failure")
    }
    $lines.Add('')
}
$lines.Add('### Honest limits of this artefact set')
$lines.Add('')
$lines.Add('- The captures are the **production web bundle in Chromium**, the WebView2 proxy. They are not photographs of a real WebView2 window: real-webview (WDIO) automation is `[NOT RUN]` in this environment — see [WEBVIEW-A11Y.md](WEBVIEW-A11Y.md) for the exact blocker and the runner it needs.')
$lines.Add('- A capture proves the surface **renders and is reachable** with the fixture-backed command layer; it does not prove live-engine behaviour on a user machine (the engine contract tests and the launch smoke cover that).')
$lines.Add('- Screenshot bytes are not stable across operating systems, so the committed manifest hashes are this host''s; CI regenerates and uploads its own.')
$lines.Add('')
$lines.Add('The machine-readable twin of this table is [manifest.json](manifest.json).')

Write-TextLf -Path $reportPath -Text ($lines -join "`n")

Write-Host ''
foreach ($result in $results) {
    $mark = if ($result.status -eq 'ported') { 'OK  ' } else { 'FAIL' }
    $color = if ($result.status -eq 'ported') { 'Green' } else { 'Red' }
    Write-Host ("  {0} {1,-30} {2,8} B  {3}" -f $mark, $result.name, $result.bytes, $result.status) -ForegroundColor $color
}
Write-Host ''
Write-Host "  captures: $ported/$expected ported" -ForegroundColor $(if ($allPorted) { 'Green' } else { 'Red' })
Write-Host "  wrote:    docs/parity/manifest.json"
Write-Host "            docs/parity/REPORT.md"
Write-Host ''
if ($failures.Count -gt 0) {
    Write-Host 'Failures:' -ForegroundColor Red
    foreach ($failure in $failures) {
        Write-Host "  - $failure" -ForegroundColor Red
    }
    Write-Host ''
}
if ($ok) {
    Write-Host "parity harness: PASS ($ported/$expected)" -ForegroundColor Green
    exit 0
}
Write-Host "parity harness: FAIL ($ported/$expected; suite exit $suiteExit)" -ForegroundColor Red
exit 1
