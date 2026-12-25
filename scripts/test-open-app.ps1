# Opens an installed freeRGB the way Setup does and expects a window each time.
# A daemon with --no-hardware must already run, so nothing touches hardware.
param([Parameter(Mandatory)][string]$InstallRoot)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
$script = (Resolve-Path "$PSScriptRoot/../packaging/windows/open-app.ps1").Path
$launcher = Join-Path $InstallRoot 'freergb-launcher.exe'
$powershell = "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
function Open-App([string]$Way) {
    $arguments = @('-NoProfile','-ExecutionPolicy','Bypass','-File',$script,'-InstallRoot',$InstallRoot)
    if ($Way) { $arguments += @('-Ways', $Way) }
    & $powershell @arguments | Out-Host
    $LASTEXITCODE
}
function Close-App { Get-Process freergb-gui,freergb-gui-legacy,freergb-tray,freergb-launcher -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1 }
try {
    foreach ($way in @('','Open-FromDesktop','Open-FromTask')) {
        $code = Open-App $way
        if ($code -ne 0) { throw "Opening the app failed with code $code (way '$way')." }
        # Two seconds later the app notes in its start log that the window stayed.
        Start-Sleep -Seconds 4
        $count = @(Get-Process freergb-gui).Count
        if ($count -ne 1) { throw "Expected one window, found $count (way '$way')." }
        Close-App
    }
    if (@(Get-ScheduledTask -TaskName 'freeRGB open*' -ErrorAction SilentlyContinue).Count -ne 0) { throw 'A temporary task was left behind.' }
    # A start that cannot work has to be reported, not swallowed.
    Rename-Item -LiteralPath $launcher -NewName 'launcher.away'
    try { $code = Open-App '' } finally { Rename-Item -LiteralPath (Join-Path $InstallRoot 'launcher.away') -NewName 'freergb-launcher.exe' }
    if ($code -ne 3) { throw "A missing launcher was reported as $code instead of 3." }
    'PASS: the installed app opens a window through the desktop and through Task Scheduler; a failure is reported.'
} finally { Close-App }
