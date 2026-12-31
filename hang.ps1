param([string]$binaries)
$out = Join-Path $env:RUNNER_TEMP hang
New-Item -ItemType Directory -Force $out | Out-Null
$cdb = "C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe"
if (-not (Test-Path $cdb)) {
  Write-Host "No cdb: installing the debugging tools"
  choco install windows-sdk-10-version-2104-windbg -y --no-progress | Select-Object -Last 3
}
Write-Host "cdb: $(Test-Path $cdb)"
$env:_NT_SYMBOL_PATH = "srv*$env:RUNNER_TEMP\symbols*https://msdl.microsoft.com/download/symbols"
Add-Content .config/nextest.toml "`n[profile.hang]`nfail-fast = false`nslow-timeout = { period = `"60s`", terminate-after = 5 }`nstatus-level = `"slow`"`nfinal-status-level = `"slow`""
# Quick tests with a database, as the ones that hung.
$filter = 'binary_id(live::it) + binary_id(playback::it) + binary_id(schedulesdirect::it) + binary_id(accounts::it) + (binary_id(catalog::it) - test(watch_states))'
$run = Start-Process cargo -PassThru -NoNewWindow -RedirectStandardOutput "$out\nextest.out" -RedirectStandardError "$out\nextest.err" -ArgumentList @(
  "nextest", "run", "--profile", "hang", "--binaries-metadata", $binaries, "--test-threads", "8", "--stress-duration", "40m", "-E", "`"$filter`"")
$seen = @{}
$clean = Get-Date
while (-not $run.HasExited) {
  Start-Sleep 5
  if (((Get-Date) - $clean).TotalSeconds -gt 60) {
    $clean = Get-Date
    Get-ChildItem $env:TEMP -Directory -Filter ".tmp*" -ErrorAction Ignore | Where-Object { $_.CreationTime -lt (Get-Date).AddSeconds(-120) } | Remove-Item -Recurse -Force -ErrorAction Ignore
  }
  Get-Process | Where-Object { $_.Path -like "*\debug\deps\*" -and $_.StartTime -lt (Get-Date).AddSeconds(-40) -and -not $seen[$_.Id] } | ForEach-Object {
    $seen[$_.Id] = $true
    $line = (Get-CimInstance Win32_Process -Filter "ProcessId=$($_.Id)").CommandLine
    Write-Host "=== STUCK $($_.Id) after $([int]((Get-Date) - $_.StartTime).TotalSeconds)s, cpu $($_.CPU)s, threads $($_.Threads.Count): $line"
    & $cdb -pv -p $_.Id -lines -c ".reload; ~*kn 60; !locks; !handle 0 0; q" 2>&1 | Tee-Object "$out\stack-$($_.Id).txt" | Select-Object -First 400 | Write-Host
  }
}
$lines = Get-Content "$out\nextest.err"
$rounds = @($lines | Select-String "tests run:")
Write-Host "RESULT $env:WHICH stuck: $($seen.Count), rounds: $($rounds.Count), free: $([int]((Get-Item $env:TEMP).PSDrive.Free / 1GB)) GB"
$rounds | Select-Object -Last 60 | ForEach-Object { Write-Host "ROUND $_" }
Get-Content "$out\nextest.err" -Tail 15
