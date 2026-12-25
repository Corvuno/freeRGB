# How Setup judges a slow and a failed start, with small stand-ins for the
# launcher and the window. Run it with Windows PowerShell 5.1, which can compile them.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
$script = (Resolve-Path "$PSScriptRoot/../packaging/windows/open-app.ps1").Path
$powershell = "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
$root = Join-Path $env:RUNNER_TEMP 'freergb slow start'
$null = New-Item -ItemType Directory -Force $root
Add-Type -OutputType WindowsApplication -OutputAssembly "$root\freergb-gui.exe" -ReferencedAssemblies System.Windows.Forms -TypeDefinition @'
public static class Window { [System.STAThread] public static void Main() {
    System.Windows.Forms.Application.Run(new System.Windows.Forms.Form { Text = "freeRGB" }); } }
'@
# plan.txt: seconds until the launcher goes on, then "window" or "nothing".
Add-Type -OutputType WindowsApplication -OutputAssembly "$root\freergb-launcher.exe" -TypeDefinition @'
public static class Launcher { public static void Main() {
    var root = System.AppDomain.CurrentDomain.BaseDirectory;
    var plan = System.IO.File.ReadAllText(root + "plan.txt").Split(' ');
    System.Threading.Thread.Sleep(int.Parse(plan[0]) * 1000);
    if (plan[1] == "window") System.Diagnostics.Process.Start(root + "freergb-gui.exe"); } }
'@
function Test-Start([string]$Plan, [int]$Expected, [int]$AtLeast, [int]$AtMost) {
    [IO.File]::WriteAllText("$root\plan.txt", $Plan)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    & $powershell -NoProfile -ExecutionPolicy Bypass -File $script -InstallRoot $root | Out-Host
    $code = $LASTEXITCODE
    $seconds = [int]$clock.Elapsed.TotalSeconds
    $count = @(Get-Process freergb-gui -ErrorAction SilentlyContinue).Count
    Get-Process freergb-gui,freergb-launcher -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 1
    if ($code -ne $Expected) { throw "'$Plan' ended with code $code instead of $Expected after $seconds seconds." }
    if ($seconds -lt $AtLeast -or $seconds -gt $AtMost) { throw "'$Plan' took $seconds seconds, expected $AtLeast to $AtMost." }
    if ($count -ne [int]($Expected -eq 0)) { throw "'$Plan' left $count windows." }
}
try {
    # Longer than the 28 seconds measured on a real PC.
    Test-Start '40 window' 0 40 70
    Test-Start '2 nothing' 4 5 30
    # Otherwise the expected 4 becomes the exit code of the CI step.
    $global:LASTEXITCODE = 0
    'PASS: a slow start is waited for, and a failed one is reported soon.'
} finally {
    Get-Process freergb-gui,freergb-launcher -ErrorAction SilentlyContinue | Stop-Process -Force
}
