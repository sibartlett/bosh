$exe = (Get-ChildItem "$env:CARGO_TARGET_DIR\debug\deps\it-*.exe" | Where-Object { (& $_.FullName --list --ignored) -match "trial_ends" } | Select-Object -First 1).FullName
Write-Host $exe
$arg = @("--exact", "--ignored", "schedulesdirect::trial_ends_while_threads_allocate")
function Measure-Ends([string]$name, [int]$runs) {
  $clock = [Diagnostics.Stopwatch]::StartNew(); $hung = 0; $bad = 0; $done = 0; $live = @()
  while ($done -lt $runs -or $live.Count) {
    while ($done -lt $runs -and $live.Count -lt 4) {
      $live += [pscustomobject]@{ P = (Start-Process $exe -ArgumentList $arg -PassThru -WindowStyle Hidden -RedirectStandardOutput "$env:TEMP\o$($done % 16).txt"); T = Get-Date }; $done++
    }
    Start-Sleep -Milliseconds 20
    $next = @()
    foreach ($l in $live) {
      if ($l.P.HasExited) { if ($l.P.ExitCode -ne 0) { $bad++ } }
      elseif (((Get-Date) - $l.T).TotalSeconds -gt 20) { $hung++; $l.P.Kill() }
      else { $next += $l }
    }
    $live = $next
    if ($clock.Elapsed.TotalMinutes -gt 12) { break }
  }
  Write-Host "RESULT $name : started $done, hung $hung, other exit codes $bad, $([int]$clock.Elapsed.TotalSeconds)s"
}
$env:BOSH_TRIAL_NO_HOOK = "1"; Measure-Ends "without the fix" 600
Remove-Item Env:BOSH_TRIAL_NO_HOOK; Measure-Ends "with the fix" 600
$env:BOSH_TRIAL_NO_HOOK = "1"; Measure-Ends "without the fix, again" 300
Remove-Item Env:BOSH_TRIAL_NO_HOOK; Measure-Ends "with the fix, again" 2000
