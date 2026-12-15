# Read-only, local sampling. Run while exactly one native viewer is open.
[CmdletBinding()]
param(
    [ValidateRange(5,600)][int]$Seconds = 30,
    [ValidateSet('Idle','USB','WiFi','Scrolling','Minimized')][string]$Scenario = 'Idle'
)
$ErrorActionPreference = 'Stop'
$viewers = @(Get-Process -Name 'devicesteer-native' -ErrorAction SilentlyContinue)
if ($viewers.Count -ne 1) { throw 'Open one instance of devicesteer-native.exe before measuring.' }
$viewer = $viewers[0]
$baseline = $viewer.TotalProcessorTime.TotalSeconds
$watch = [System.Diagnostics.Stopwatch]::StartNew()
$samples = for ($i = 0; $i -lt $Seconds; $i++) {
    Start-Sleep -Seconds 1
    $viewer.Refresh()
    if ($viewer.HasExited) { throw 'The viewer closed before the sample finished.' }
    [PSCustomObject]@{
        WorkingMiB = $viewer.WorkingSet64 / 1MB
        PrivateMiB = $viewer.PrivateMemorySize64 / 1MB
    }
}
$used = $viewer.TotalProcessorTime.TotalSeconds - $baseline
$watch.Stop()
$working = $samples | Measure-Object -Property WorkingMiB -Average -Maximum
$privateBytes = $samples | Measure-Object -Property PrivateMiB -Average
[PSCustomObject]@{
    Scenario = $Scenario
    ElapsedSeconds = [math]::Round($watch.Elapsed.TotalSeconds,2)
    CpuPercentOfMachine = [math]::Round(100 * $used / ($watch.Elapsed.TotalSeconds * [Environment]::ProcessorCount),2)
    AverageWorkingSetMiB = [math]::Round($working.Average,1)
    MaxSampledWorkingSetMiB = [math]::Round($working.Maximum,1)
    AveragePrivateCommitMiB = [math]::Round($privateBytes.Average,1)
}
