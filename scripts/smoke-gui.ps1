# Starts the release GUI against a virtual daemon, takes a picture of it and
# measures its memory. No hardware access. The picture needs a look; the script
# checks that a window opened, stayed open and stays below -MaxMiB.
param([string]$BinDir = "$PSScriptRoot/../target/release", [int]$MaxMiB = 30)
$ErrorActionPreference = 'Stop'

# The memory column of Task Manager (private working set) and the CPU time.
function Measure-FreeRgb([string]$State, [int]$Seconds = 6) {
    $before = @{}
    Get-Process -Name 'freergb*' | ForEach-Object { $before[$_.Id] = $_.TotalProcessorTime }
    Start-Sleep $Seconds
    foreach ($p in Get-Process -Name 'freergb*') {
        $raw = Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter "IDProcess=$($p.Id)"
        $cpu = if ($before.ContainsKey($p.Id)) { ($p.TotalProcessorTime - $before[$p.Id]).TotalSeconds / $Seconds * 100 } else { 0 }
        $row = [pscustomobject]@{ State = $State; Name = $p.ProcessName; MiB = [math]::Round($raw.WorkingSetPrivate / 1MB, 1); CpuPercentOfCore = [math]::Round($cpu, 1) }
        Write-Host ("{0,-10} {1,-12} {2,6} MiB  {3,5} % of a core" -f $row.State, $row.Name, $row.MiB, $row.CpuPercentOfCore)
        $row
    }
}
$out = New-Item -ItemType Directory -Force -Path "$PSScriptRoot/../target/gui-smoke"
$bin = (Resolve-Path -LiteralPath $BinDir).Path
$env:APPDATA = (New-Item -ItemType Directory -Force -Path "$out/appdata").FullName
$daemon = Start-Process "$bin/freergbd.exe" -ArgumentList '--no-hardware','--no-state','--virtual-device','--no-modules' -PassThru -WindowStyle Hidden
try {
    Start-Sleep 3
    # Past the first-start setup, to the lighting page with its moving previews.
    & "$bin/freergb.exe" ctl safety.acknowledge '{"version":3,"accepted":true}' | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot accept the safety notice.' }
    & "$bin/freergb.exe" ctl onboarding.complete | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot complete the setup.' }
    Start-Process "$bin/freergb-gui.exe" -RedirectStandardError "$out/gui.log"
    # A failed attempt with the graphics card starts the program a second time.
    Start-Sleep 20
    $gui = @(Get-Process -Name freergb-gui -ErrorAction SilentlyContinue)
    Get-Content "$out/gui.log" -ErrorAction SilentlyContinue
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    [System.Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $image.Save("$out/gui.png")
    if ($gui.Count -ne 1) { throw "Expected one running GUI, found $($gui.Count)." }
    if ($gui[0].MainWindowHandle -eq 0) { throw 'The GUI runs without a window.' }
    $open = Measure-FreeRgb 'open'
    Add-Type -Namespace FreeRgbSmoke -Name Window -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr window, int command);
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr window, uint message, System.IntPtr w, System.IntPtr l);'
    # Kept, because winit also has an invisible helper window: once ours is
    # minimised, .NET may take that one for the main window.
    $handle = $gui[0].MainWindowHandle
    [FreeRgbSmoke.Window]::ShowWindow($handle, 6) | Out-Null # SW_MINIMIZE
    Start-Sleep 2
    $all = $open + (Measure-FreeRgb 'minimised')
    if (-not [FreeRgbSmoke.Window]::PostMessage($handle, 0x10, 0, 0)) { throw 'Cannot close the window.' } # WM_CLOSE
    if (-not $gui[0].WaitForExit(10000)) { throw 'The GUI keeps running after its window was closed.' }
    $all += Measure-FreeRgb 'closed'
    $all | Export-Csv -NoTypeInformation "$out/memory.csv"
    $window = ($open | Where-Object Name -eq 'freergb-gui').MiB
    if (-not $window -or $window -gt $MaxMiB) { throw "The window takes $window MiB, more than $MaxMiB." }
    Write-Host "PASS: the window opened and takes $window MiB"
} finally {
    Get-Process -Name freergb-gui -ErrorAction SilentlyContinue | Stop-Process -Force
    Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
}
