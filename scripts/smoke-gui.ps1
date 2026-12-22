# Starts the release GUI against a virtual daemon and takes a picture of it.
# No hardware access. The picture needs a look; the script checks only that a
# window opened and stayed open.
param([string]$BinDir = "$PSScriptRoot/../target/release")
$ErrorActionPreference = 'Stop'
$out = New-Item -ItemType Directory -Force -Path "$PSScriptRoot/../target/gui-smoke"
$bin = (Resolve-Path -LiteralPath $BinDir).Path
$env:APPDATA = (New-Item -ItemType Directory -Force -Path "$out/appdata").FullName
$daemon = Start-Process "$bin/freergbd.exe" -ArgumentList '--no-hardware','--no-state','--virtual-device','--no-modules' -PassThru -WindowStyle Hidden
try {
    Start-Sleep 3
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
    Write-Host "PASS: window '$($gui[0].MainWindowTitle)' is open"
} finally {
    Get-Process -Name freergb-gui -ErrorAction SilentlyContinue | Stop-Process -Force
    Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
}
