<#
.SYNOPSIS
    Builds and stages every shipped sidecar for the Tauri bundle (phase B7).

.DESCRIPTION
    Tauri's `bundle.externalBin` expects `src-tauri/binaries/<name>-<TARGET_TRIPLE>[.exe]` for each
    entry (or `<name>-universal-apple-darwin` for a universal macOS build). B7 ships five sidecars:

      codedond            the engine daemon
      codedon-mcp         the MCP server (also installed at the stable bin/ path at runtime)
      codedon-terminald   the durable terminal daemon
      codedon-terminal    the terminal operator CLI
      codedon-crashmon    the out-of-process crash monitor

    This script:

      1. resolves cargo (pinned toolchain in CI);
      2. builds the root workspace binaries (`codedond`, `codedon-mcp`) and the shell's crash monitor
         with `--release --locked`;
      3. builds the vendored terminal daemon + CLI from `vendor/terminald` (its own lockfile);
      4. copies each into `src-tauri/binaries/` with the target-triple suffix and verifies its
         SHA-256, printing the exact hashes/sizes the B7 evidence records.

    For a universal macOS build (`-Triple universal-apple-darwin`) the script expects both
    `x86_64-apple-darwin` and `aarch64-apple-darwin` build outputs and `lipo`s them into the
    universal-suffixed sidecar Tauri requires. On Windows only the native triple is supported.

    **Runtime rule:** the app never executes the installer's copy. On first launch the shell copies
    each sidecar into `<mutable root>/runtime/<sha8>/` (the MCP server goes to the stable
    `<root>/bin/codedon-mcp[.exe]`) and spawns from there. `crates/terminal::runtime` and the shell's
    `runtime` module own that rule; the installer only replaces the bundle copies.

.EXAMPLE
    pwsh -NoProfile -File tools/stage-sidecars.ps1

.EXAMPLE
    pwsh -NoProfile -File tools/stage-sidecars.ps1 -Triple universal-apple-darwin
#>
[CmdletBinding()]
param(
    [string]$Cargo,
    [string]$Triple,
    [ValidateSet('release', 'debug')]
    [string]$Profile = 'release'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$binariesDir = Join-Path $repoRoot 'apps/codedon/src-tauri/binaries'
$shellManifest = Join-Path $repoRoot 'apps/codedon/src-tauri/Cargo.toml'
$vendorManifest = Join-Path $repoRoot 'vendor/terminald/Cargo.toml'
$pathSeparator = [IO.Path]::PathSeparator

function Fail([string]$Message, [int]$ExitCode = 1) {
    Write-Host "SIDECAR STAGING FAILED: $Message" -ForegroundColor Red
    exit $ExitCode
}

function Resolve-TargetTriple([string]$Explicit) {
    if ($Explicit) { return $Explicit }
    $fromEnv = [Environment]::GetEnvironmentVariable('TARGET')
    if ($fromEnv) { return $fromEnv }
    $rustc = Join-Path (Split-Path -Parent $resolvedCargo) 'rustc.exe'
    if (-not (Test-Path -LiteralPath $rustc)) {
        $rustc = Join-Path (Split-Path -Parent $resolvedCargo) 'rustc'
    }
    $reported = (& $rustc -vV | Select-String -Pattern '^host: ' | ForEach-Object { $_.Line.Substring(6).Trim() })
    if (-not $reported) { Fail 'could not determine the target triple; pass -Triple.' 2 }
    return $reported
}

function Invoke-Cargo([string[]]$Arguments, [string]$What) {
    Write-Host "==> $What"
    & $resolvedCargo @Arguments | ForEach-Object { Write-Host $_ }
    if ($LASTEXITCODE -ne 0) { Fail "$What failed" 2 }
}

# The crash monitor is itself one of the `externalBin` sidecars, so building it through the shell
# crate would make tauri-build validate `src-tauri/binaries/` *before* this script has staged
# anything (a bootstrap cycle). The overlay below disables `externalBin` for that one build; the file
# list is restored by not persisting the env change.
function Invoke-CrashMonitorBuild([string[]]$Arguments) {
    $previous = [Environment]::GetEnvironmentVariable('TAURI_CONFIG')
    [Environment]::SetEnvironmentVariable('TAURI_CONFIG', '{"bundle":{"externalBin":[]}}')
    try {
        Invoke-Cargo $Arguments 'crash monitor'
    }
    finally {
        [Environment]::SetEnvironmentVariable('TAURI_CONFIG', $previous)
    }
}

function Find-Built([string]$Directory, [string]$Name) {
    $suffix = if ($Triple -match 'windows') { '.exe' } else { '' }
    $candidate = Join-Path $Directory "$Name$suffix"
    if (-not (Test-Path -LiteralPath $candidate)) { Fail "$Name was not built at $candidate" 2 }
    return $candidate
}

function Stage-Binary([string]$Source, [string]$Stem, [string]$Suffix) {
    $extension = if ($Triple -match 'windows') { '.exe' } else { '' }
    $destination = Join-Path $binariesDir "$Stem-$Suffix$extension"
    Copy-Item -LiteralPath $Source -Destination $destination -Force
    $hash = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
    $size = (Get-Item -LiteralPath $destination).Length
    $sourceHash = (Get-FileHash -LiteralPath $Source -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -ne $sourceHash) { Fail "the staged copy of $Stem does not hash to the built binary" 2 }
    return [pscustomobject]@{ Name = $Stem; Path = $destination; Sha256 = $hash; Size = $size }
}

# ── resolve cargo and the target ───────────────────────────────────────────────────────────
$resolvedCargo = $Cargo
if (-not $resolvedCargo) { $resolvedCargo = [Environment]::GetEnvironmentVariable('CARGO') }
if (-not $resolvedCargo) {
    $command = Get-Command -Name cargo -CommandType Application -ErrorAction SilentlyContinue
    if ($command) { $resolvedCargo = $command.Source }
}
if (-not $resolvedCargo -or -not (Test-Path -LiteralPath $resolvedCargo -PathType Leaf)) {
    Fail 'cargo not found. Pass -Cargo <path> or put cargo on PATH.' 2
}
$resolvedCargo = (Resolve-Path -LiteralPath $resolvedCargo).Path
$env:PATH = (Split-Path -Parent $resolvedCargo) + $pathSeparator + $env:PATH
$Triple = Resolve-TargetTriple $Triple
$rustcPath = Join-Path (Split-Path -Parent $resolvedCargo) 'rustc.exe'
if (-not (Test-Path -LiteralPath $rustcPath)) {
    $rustcPath = Join-Path (Split-Path -Parent $resolvedCargo) 'rustc'
}
$hostTriple = (& $rustcPath -vV | Select-String -Pattern '^host: ' | ForEach-Object { $_.Line.Substring(6).Trim() })
$universal = $Triple -eq 'universal-apple-darwin'
if ($IsWindows -and $universal) { Fail 'a universal macOS build cannot be staged on Windows' 2 }

# ── build ──────────────────────────────────────────────────────────────────────────────────
$profileArgs = if ($Profile -eq 'release') { @('--release') } else { @() }
$targetDirs = @()

if ($universal) {
    $architectures = @('aarch64-apple-darwin', 'x86_64-apple-darwin')
    foreach ($architecture in $architectures) {
        Invoke-Cargo (@('build', '--locked', '--target', $architecture) + $profileArgs + @('-p', 'codedond', '-p', 'codedon-mcp')) "root workspace ($architecture)"
        Invoke-Cargo (@('build', '--locked', '--manifest-path', $vendorManifest, '--target', $architecture) + $profileArgs) "vendored terminal daemon ($architecture)"
        Invoke-CrashMonitorBuild (@('build', '--locked', '--manifest-path', $shellManifest, '--target', $architecture) + $profileArgs + @('--bin', 'codedon-crashmon', '--features', 'crash-monitor'))
        $profileDir = if ($Profile -eq 'release') { 'release' } else { 'debug' }
        $targetDirs += [pscustomobject]@{
            Architecture = $architecture
            Root = Join-Path $repoRoot "target/$architecture/$profileDir"
            Vendor = Join-Path $repoRoot "vendor/terminald/target/$architecture/$profileDir"
            Shell = Join-Path $repoRoot "apps/codedon/src-tauri/target/$architecture/$profileDir"
        }
    }
}
else {
    [string[]]$targetArgs = @()
    if ($Triple -and $Triple -ne $hostTriple) { $targetArgs = @('--target', $Triple) }
    if ($targetArgs.Count -gt 0) {
        Invoke-Cargo (@('build', '--locked') + $targetArgs + $profileArgs + @('-p', 'codedond', '-p', 'codedon-mcp')) 'root workspace'
        Invoke-Cargo (@('build', '--locked', '--manifest-path', $vendorManifest) + $targetArgs + $profileArgs) 'vendored terminal daemon'
        Invoke-CrashMonitorBuild (@('build', '--locked', '--manifest-path', $shellManifest) + $targetArgs + $profileArgs + @('--bin', 'codedon-crashmon', '--features', 'crash-monitor'))
    }
    else {
        Invoke-Cargo (@('build', '--locked') + $profileArgs + @('-p', 'codedond', '-p', 'codedon-mcp')) 'root workspace'
        Invoke-Cargo (@('build', '--locked', '--manifest-path', $vendorManifest) + $profileArgs) 'vendored terminal daemon'
        Invoke-CrashMonitorBuild (@('build', '--locked', '--manifest-path', $shellManifest) + $profileArgs + @('--bin', 'codedon-crashmon', '--features', 'crash-monitor'))
    }
    $profileDir = if ($Profile -eq 'release') { 'release' } else { 'debug' }
    $targetDirFragment = if ($targetArgs.Count -gt 0) { "$Triple/$profileDir" } else { $profileDir }
    $targetDirs += [pscustomobject]@{
        Architecture = $Triple
        Root = Join-Path $repoRoot "target/$targetDirFragment"
        Vendor = Join-Path $repoRoot "vendor/terminald/target/$targetDirFragment"
        Shell = Join-Path $repoRoot "apps/codedon/src-tauri/target/$targetDirFragment"
    }
}

New-Item -ItemType Directory -Force -Path $binariesDir | Out-Null

# ── stage ──────────────────────────────────────────────────────────────────────────────────
$staged = @()
if ($universal) {
    $stems = @(
        @{ Name = 'codedond'; Root = 'Root' },
        @{ Name = 'codedon-mcp'; Root = 'Root' },
        @{ Name = 'codedon-terminald'; Root = 'Vendor' },
        @{ Name = 'codedon-terminal'; Root = 'Vendor' },
        @{ Name = 'codedon-crashmon'; Root = 'Shell' }
    )
    foreach ($stem in $stems) {
        $slices = @()
        foreach ($target in $targetDirs) {
            $directory = $target.($stem.Root)
            $slices += (Find-Built $directory $stem.Name)
        }
        $extension = if ($Triple -match 'windows') { '.exe' } else { '' }
        $merged = Join-Path $binariesDir "$($stem.Name)-universal-apple-darwin$extension"
        & lipo -create @slices -output $merged
        if ($LASTEXITCODE -ne 0) { Fail "lipo could not build the universal $($stem.Name)" 2 }
        $architectureReport = (& lipo -info $merged) -join ' '
        if ($architectureReport -notmatch 'x86_64' -or $architectureReport -notmatch 'arm64') {
            Fail "the universal $($stem.Name) is missing a slice: $architectureReport" 2
        }
        $hash = (Get-FileHash -LiteralPath $merged -Algorithm SHA256).Hash.ToLowerInvariant()
        $staged += [pscustomobject]@{ Name = $stem.Name; Path = $merged; Sha256 = $hash; Size = (Get-Item -LiteralPath $merged).Length }
    }
}
else {
    $target = $targetDirs[0]
    $staged += (Stage-Binary (Find-Built $target.Root 'codedond') 'codedond' $Triple)
    $staged += (Stage-Binary (Find-Built $target.Root 'codedon-mcp') 'codedon-mcp' $Triple)
    $staged += (Stage-Binary (Find-Built $target.Vendor 'codedon-terminald') 'codedon-terminald' $Triple)
    $staged += (Stage-Binary (Find-Built $target.Vendor 'codedon-terminal') 'codedon-terminal' $Triple)
    $staged += (Stage-Binary (Find-Built $target.Shell 'codedon-crashmon') 'codedon-crashmon' $Triple)
}

# Keep the generated-binaries ignore file honest: these are build outputs, not sources, but the B7
# evidence quotes their hashes, so the directory is documented rather than silently ignored.
$gitignore = Join-Path $binariesDir '.gitignore'
@'
# Generated by tools/stage-sidecars.ps1 (Tauri externalBin sidecars). The hashes of the binaries the
# B7 evidence quotes are printed by the staging script; the files themselves are build outputs.
*
!.gitignore
'@ | Set-Content -LiteralPath $gitignore -NoNewline

Write-Host ''
Write-Host 'SIDECARS STAGED' -ForegroundColor Green
Write-Host ("  target triple: {0}" -f $Triple)
Write-Host ''
foreach ($binary in $staged) {
    Write-Host ("  {0,-20} {1,12} bytes  sha256 {2}" -f $binary.Name, $binary.Size, $binary.Sha256)
    Write-Host ("    {0}" -f $binary.Path)
}
Write-Host ''
Write-Host 'Runtime rule: the app stages every sidecar into a user-writable versioned runtime directory'
Write-Host '(<data root>/runtime/<sha8>/; the MCP server at the stable <data root>/bin/codedon-mcp)'
Write-Host 'and spawns that copy, never the installer copy. A live daemon from a previous build is'
Write-Host 'attached to, not killed.'
exit 0
