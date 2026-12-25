# What the Cooling page starts: the installed Setup adds motherboard support
# (driver, runtime, service) alone. Real driver and service on a disposable
# virtual machine, which has no fan chip; nothing is written to hardware.
param([string]$Installer)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
if (-not $Installer) { $Installer = (Get-ChildItem "$PSScriptRoot/../target/dist/freeRGB-*-windows-x86_64-setup.exe" | Select-Object -First 1).FullName }
$app = Join-Path $env:ProgramFiles 'freeRGB'
$service = 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard'
# Removal leaves the protected folder's lock file behind, so the folder alone says nothing.
if ((Test-Path "$app\unins000.exe") -or (Test-Path $service)) { throw 'freeRGB is already installed.' }
function Invoke-Setup([string]$File, [string[]]$Arguments) {
    $process = Start-Process $File -ArgumentList $Arguments -PassThru
    if (-not $process.WaitForExit(300000)) { $process.Kill(); throw "Timed out: $File $Arguments" }
    $process.ExitCode
}
function Show-Log { Get-Content "$app\setup.log" -ErrorAction SilentlyContinue | Where-Object { $_ -notlike 'Unpacking*' } | Out-Host }
$code = Invoke-Setup $Installer @('/VERYSILENT')
if ($code -ne 0) { throw "Setup failed with $code." }
if (Test-Path $service) { throw 'A silent installation added the service unasked.' }
try {
    # A broken step first: it must be named, not only counted.
    Rename-Item "$app\freergb-mainboard-service.exe" 'service.away'
    $code = Invoke-Setup "$app\unins000.exe" @('/MAINBOARD','--elevated')
    Rename-Item "$app\service.away" 'freergb-mainboard-service.exe'
    $result = Get-Content "$app\mainboard-install-result.json" -Raw | ConvertFrom-Json
    if ($code -ne 1 -or $result.status -ne 'failed' -or $result.step -ne 'service') { Show-Log; throw "A failure was reported as $code, step '$($result.step)'." }
    if ((Get-Content "$app\setup.log" -Raw) -notmatch 'broker maintenance executable is missing') { Show-Log; throw 'The log does not name the cause.' }

    $code = Invoke-Setup "$app\unins000.exe" @('/MAINBOARD','--elevated')
    Show-Log
    if ($code -ne 0) { throw "Motherboard support failed with $code." }
    if (-not (Test-Path "$app\mainboard-provider.json")) { throw 'The app cannot see the motherboard support.' }
    if ((Get-Service freeRGBMainboard).Status -ne 'Running') { throw 'The service is not running.' }
    'PASS: motherboard support is set up from the installed app; a failed step is named.'
} finally {
    $code = Invoke-Setup "$app\unins000.exe" @('/VERYSILENT','/REMOVEDATA')
    if ($code -ne 0) { throw "Removal failed with $code." }
    $driver = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO' -ErrorAction SilentlyContinue).UninstallString
    if ($driver -match '^"([^"]+)"') { Start-Process $Matches[1] -ArgumentList '-uninstall -silent' -Wait }
}
if (Test-Path $service) { throw 'The service is still registered.' }
