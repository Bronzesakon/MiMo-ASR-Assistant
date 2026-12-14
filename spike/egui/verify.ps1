# Run on an interactive Windows desktop, not on a headless CI runner.
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'target/release/mimo-egui-spike.exe'
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Build the release spike first.' }
if (Get-Process -Name mimo-egui-spike -ErrorAction SilentlyContinue) { throw 'Exit the running spike first.' }

$info = [System.Diagnostics.ProcessStartInfo]::new($exe, '--stress')
$info.UseShellExecute = $false
$info.RedirectStandardOutput = $true
$proc = [System.Diagnostics.Process]::Start($info)
try {
    $stdout = $proc.StandardOutput.ReadToEndAsync()
    if ($proc.WaitForExit(5000)) { throw "Spike exited early: $($proc.ExitCode)" }
    $loader = @($proc.Modules | Where-Object ModuleName -eq 'WebView2Loader.dll')
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($proc.Id) AND Name='msedgewebview2.exe'")
    Write-Output "At 5s: WebView2Loader=$($loader.Count) WebView2Children=$($children.Count)"
    if (!$proc.WaitForExit(90000)) { throw 'Stress test did not finish in time.' }
    $report = $stdout.GetAwaiter().GetResult()
    Write-Output $report
    if ($proc.ExitCode -ne 0 -or $loader.Count -or $children.Count) { throw 'Process gate failed.' }
    if ($report -notmatch '(?m)^stress chars=50000\b.*period_ms=50\b' -or
        $report -notmatch '(?m)^chunk_interval_ms n=500\b' -or
        $report -notmatch '(?m)^MiB .*process_peak_working=') { throw 'Incomplete stress measurements.' }
    foreach ($metric in 'ui','eframe_cpu','frame_interval') {
        if ($report -notmatch "(?m)^${metric}_ms n=[1-9][0-9]* .*max=([0-9.]+)") { throw "Missing $metric measurements." }
        $ms = [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture)
        if ($ms -ge 18) { throw "$metric maximum ${ms}ms did not meet the 18ms gate." }
    }
} finally {
    if (!$proc.HasExited) { $proc.Kill() }
    $proc.Dispose()
}
