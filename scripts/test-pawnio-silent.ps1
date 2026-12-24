# Installs and removes the pinned PawnIO setup and fails if it shows a window.
# Loads the driver on a disposable runner; nothing uses it, no hardware access.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
$packaging = (Resolve-Path "$PSScriptRoot/../packaging/windows").Path
Import-Module "$packaging/mainboard-prerequisites.psm1" -Force
$package = (Read-MainboardPackages "$packaging/mainboard-packages.json").packages.pawnio
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO'
if (Test-Path $key) { throw 'PawnIO is already installed.' }
$setup = Get-VerifiedPackage $package (Join-Path $env:RUNNER_TEMP 'pawnio')
# The exact arguments of install-mainboard.ps1.
$line = Select-String -LiteralPath "$packaging/install-mainboard.ps1" -Pattern "packages\.pawnio '([^']*)'"
$arguments = $line.Matches[0].Groups[1].Value
function Invoke-Watched([string]$File, [string]$Arguments) {
    $process = Start-Process $File -ArgumentList $Arguments -PassThru
    $end = [DateTime]::UtcNow.AddSeconds(60)
    while (-not $process.HasExited) {
        $process.Refresh()
        if (-not $process.HasExited -and $process.MainWindowHandle -ne 0) { $title = $process.MainWindowTitle; $process.Kill(); throw "A window appeared: '$title'" }
        if ([DateTime]::UtcNow -gt $end) { $process.Kill(); throw "'$Arguments' did not finish." }
        Start-Sleep -Milliseconds 20
    }
    if ($process.ExitCode -notin @(0,3010)) { throw "'$Arguments' ended with code $($process.ExitCode)." }
}
Invoke-Watched $setup $arguments
if (-not (Test-Path $key) -or -not (Get-Service PawnIO -ErrorAction SilentlyContinue)) { throw 'PawnIO was not installed.' }
# Setup adds -silent to the registered command (policy::silent).
$uninstall = (Get-ItemProperty $key).UninstallString
if ($uninstall -notmatch '^"([^"]+)" (-uninstall)$') { throw "Unexpected uninstall command: $uninstall" }
Invoke-Watched $Matches[1] "$($Matches[2]) -silent"
if (Test-Path $key) { throw 'PawnIO was not removed.' }
'PASS: PawnIO installs and uninstalls without a window.'
