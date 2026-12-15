# Read-only local sampling. Open exactly one native viewer before starting.
[CmdletBinding()]
param(
    [ValidateRange(5,14400)][int]$Seconds = 30,
    [ValidateSet('Idle','USB','WiFi','Scrolling','Minimized','LongRun')][string]$Scenario = 'Idle'
)
$ErrorActionPreference = 'Stop'
$viewers = @(Get-Process -Name 'devicesteer-native' -ErrorAction SilentlyContinue)
if ($viewers.Count -ne 1) { throw 'Open one instance of devicesteer-native.exe before measuring.' }
$viewer = $viewers[0]
$baseline = $viewer.TotalProcessorTime.TotalSeconds
$watch = [System.Diagnostics.Stopwatch]::StartNew()
# Keep only sums. Long measurements should not grow the sampling process.
$interval = if ($Seconds -gt 600) { 15 } else { 1 }
$window = [math]::Min(300, [math]::Ceiling($Seconds / 5.0))
$peak = $workingSum = $privateSum = $earlySum = $lateSum = 0.0
$earlyCount = $lateCount = $count = 0
while ($watch.Elapsed.TotalSeconds -lt $Seconds) {
    $remain = $Seconds - $watch.Elapsed.TotalSeconds
    $wait = [math]::Max(1, [math]::Ceiling(1000 * [math]::Min($remain, [double]$interval)))
    Start-Sleep -Milliseconds ([int]$wait)
    $viewer.Refresh()
    if ($viewer.HasExited) { throw 'The viewer closed before the sample finished.' }
    $now = $watch.Elapsed.TotalSeconds
    $working = $viewer.WorkingSet64 / 1MB
    $commit = $viewer.PrivateMemorySize64 / 1MB
    $workingSum += $working
    $privateSum += $commit
    $count++
    $peak = [math]::Max($peak, $working)
    if ($count -eq 1 -or $now -le $window) {
        $earlySum += $commit
        $earlyCount++
    } elseif ($now -ge ($Seconds - $window)) {
        $lateSum += $commit
        $lateCount++
    }
}
$used = $viewer.TotalProcessorTime.TotalSeconds - $baseline
$watch.Stop()
$trend = if ($earlyCount -and $lateCount) {
    [math]::Round($lateSum / $lateCount - $earlySum / $earlyCount, 2)
}
[PSCustomObject]@{
    Scenario = $Scenario
    ElapsedSeconds = [math]::Round($watch.Elapsed.TotalSeconds,2)
    Samples = $count
    CpuPercentOfMachine = [math]::Round(100 * $used / ($watch.Elapsed.TotalSeconds * [Environment]::ProcessorCount),2)
    AverageWorkingSetMiB = [math]::Round($workingSum / $count,1)
    MaxSampledWorkingSetMiB = [math]::Round($peak,1)
    AveragePrivateCommitMiB = [math]::Round($privateSum / $count,1)
    ComparisonWindowSeconds = $window
    ChangeInPrivateCommitMiB = $trend
}
