$ErrorActionPreference = "Stop"
$test = "schedulesdirect::trial_ends_while_threads_allocate"
function Find-Exe([string]$dir) {
  $exe = (Get-ChildItem "$dir\debug\deps\it-*.exe" | Where-Object { (& $_.FullName --list --ignored) -match "trial_ends" } | Select-Object -First 1).FullName
  if (-not $exe) { throw "no trial program in $dir" }
  $exe
}
$before = Find-Exe $env:CARGO_TARGET_DIR
$after = Find-Exe "$env:CARGO_TARGET_DIR-after"
$arg = @("--exact", "--ignored", $test)
function Show-Modules([string]$name, [string]$exe) {
  $p = Start-Process $exe -ArgumentList $arg -PassThru -WindowStyle Hidden
  $seen = @()
  while (-not $p.HasExited) { try { $p.Refresh(); $seen += $p.Modules.ModuleName } catch {} }
  Write-Host "RESULT $name loads: $(($seen | Sort-Object -Unique) -join ' ')"
}
function Measure-Ends([string]$name, [string]$exe, [int]$runs) {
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
    if ($clock.Elapsed.TotalMinutes -gt 6) { break }
  }
  Write-Host "RESULT $name : started $done, hung $hung, other exit codes $bad, $([int]$clock.Elapsed.TotalSeconds)s"
}
Show-Modules "before" $before
Show-Modules "after" $after
Measure-Ends "before" $before 400
Measure-Ends "after" $after 400
Measure-Ends "before, again" $before 200
Measure-Ends "after, again" $after 1200
