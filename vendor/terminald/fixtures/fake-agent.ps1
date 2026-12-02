# A fake coding agent for the survival proof (tools/terminald-survive.ps1).
#
# It is deliberately a long-running interactive-looking process: it prints a ready line, a
# status line the way a real agent would, then waits. The point is not the agent — it is that
# the *daemon* owns the PTY, so the process survives the desktop that launched it.
#
# Usage (the desktop terminal launches it as a real PTY command):
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools/terminald/fixtures/fake-agent.ps1
param(
    [string]$Marker = 'FAKE_AGENT_READY',
    [int]$WaitSeconds = 600
)

Write-Host $Marker
Write-Host "fake agent · pid $PID · cwd $(Get-Location)"
Write-Host "working (this line stays until the process is asked to stop)"

# Read the keyboard the way a TUI does, so the session looks alive to the daemon's emulator,
# and stay running until the deadline. A `write` RPC to this session lands here.
$deadline = (Get-Date).AddSeconds($WaitSeconds)
while ((Get-Date) -lt $deadline) {
    if ([Console]::KeyAvailable) {
        $key = [Console]::ReadKey($true)
        if ($key.KeyChar -eq 'q') { break }
        Write-Host "agent saw: $($key.KeyChar)"
    }
    Start-Sleep -Milliseconds 200
}

Write-Host 'done'
exit 0
