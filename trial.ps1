$ErrorActionPreference = "Stop"
function Find-Exe([string]$dir) {
  $exe = (Get-ChildItem "$dir\debug\deps\it-*.exe" | Where-Object { (& $_.FullName --list --ignored) -match "trial_drive" } | Select-Object -First 1).FullName
  if (-not $exe) { throw "no trial program in $dir" }
  $exe
}
$before = Find-Exe $env:CARGO_TARGET_DIR
$after = Find-Exe "$env:CARGO_TARGET_DIR-after"
foreach ($round in 1..2) {
  Write-Host "RESULT round $round, before"; & $before --exact --ignored --nocapture schedulesdirect::trial_drive
  Write-Host "RESULT round $round, after"; & $after --exact --ignored --nocapture schedulesdirect::trial_drive
}
