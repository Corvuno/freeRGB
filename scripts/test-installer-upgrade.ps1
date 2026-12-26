# Installs a published version, then runs the new setup over it.
param(
    [Parameter(Mandatory)][ValidateSet('0.1.0-beta.7','0.1.0-beta.9')][string]$From,
    [string]$Installer
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Windows is required.' }
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
function Assert-True($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
$oldVersion = $From
$oldHash = @{
    '0.1.0-beta.7' = 'c20263c119fc4c32e7d8f20bc24a1326b6d77e47811894bba3e4ae6bf67a50ba'
    '0.1.0-beta.9' = 'f6c3a99e35fc7447022ccf7a6e4c947ffcdefab7c17e4f63c59ce092e012fa5b'
}[$From]
$workspace = (Resolve-Path "$PSScriptRoot/..").Path
$logs = Join-Path $workspace 'target/installer-acceptance'
New-Item -ItemType Directory -Path $logs -Force | Out-Null
$metadata = & cargo metadata --manifest-path "$workspace/Cargo.toml" --format-version 1 --no-deps --locked | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve the application version.' }
$version = ($metadata.packages | Where-Object { $_.name -eq 'freergb-gui' }).version
if (-not $Installer) { $Installer = Join-Path $workspace "target/dist/freeRGB-$version-windows-x86_64-setup.exe" }
$Installer = (Resolve-Path -LiteralPath $Installer).Path

$uninstallKey = 'HKLM:/Software/Microsoft/Windows/CurrentVersion/Uninstall/{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1'
$runKey = 'HKLM:/Software/Microsoft/Windows/CurrentVersion/Run'
$config = Join-Path $env:APPDATA 'freeRGB'
Assert-True (-not (Test-Path -LiteralPath $uninstallKey)) 'A freeRGB installation already exists.'
Assert-True (-not (Test-Path -LiteralPath $config)) 'Existing freeRGB user data must not be touched.'
Assert-True (-not (Get-Process freergbd -ErrorAction SilentlyContinue)) 'A daemon already exists.'

$root = Join-Path ([IO.Path]::GetFullPath($env:RUNNER_TEMP)) ('freeRGB Upgrade ' + [guid]::NewGuid().ToString('N'))
$app = Join-Path $root 'chosen folder'
New-Item -ItemType Directory -Path $root -Force | Out-Null
$old = Join-Path $root 'old-setup.exe'
Invoke-WebRequest -Uri "https://github.com/leotrax3d/freeRGB/releases/download/v$oldVersion/freeRGB-$oldVersion-windows-x86_64-setup.exe" -OutFile $old
Assert-True ((Get-FileHash -LiteralPath $old -Algorithm SHA256).Hash.ToLowerInvariant() -eq $oldHash) 'The published $From installer has an unexpected checksum.'

function Invoke-Setup([string]$File, [string]$Name, [string[]]$Extra = @()) {
    $arguments = @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/LOG="{0}"' -f (Join-Path $logs "$Name.log"))) + $Extra
    $process = Start-Process -FilePath $File -ArgumentList $arguments -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit(120000)) { Stop-Process -Id $process.Id; throw "Timed out: $Name" }
    Assert-True ($process.ExitCode -eq 0) "$Name failed with exit code $($process.ExitCode)."
}
function Invoke-Api([string]$Method, [string]$Params) {
    $arguments = @('ctl', $Method)
    if ($Params) { $arguments += $Params }
    $output = & (Join-Path $app 'freergb.exe') @arguments 2>&1 | Out-String
    Assert-True ($LASTEXITCODE -eq 0) "$Method failed: $output"
    $output
}
# Keeps its state on disk, unlike the other tests: the new version must read it.
function Start-Daemon {
    $process = Start-Process -FilePath (Join-Path $app 'freergbd.exe') -ArgumentList @('--no-hardware','--virtual-device') -WindowStyle Hidden -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    do {
        & (Join-Path $app 'freergb.exe') ctl daemon.version *> "$logs/upgrade-$From-daemon-ready.log"
        if ($LASTEXITCODE -eq 0) { return $process }
        Assert-True (-not $process.HasExited) 'The daemon exited during startup.'
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
    throw 'The daemon did not become ready.'
}
$daemon = $null
try {
    Invoke-Setup $old "upgrade-$From-install" @(('/DIR="{0}"' -f $app))
    Assert-True ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -eq $oldVersion) "$From was not registered."
    $daemon = Start-Daemon
    Invoke-Api 'profiles.save' '{"name":"FromOldVersion"}' | Out-Null

    # No /DIR: setup has to find the folder the old version was installed to.
    Invoke-Setup $Installer "upgrade-over-$From"
    Assert-True ($daemon.WaitForExit(10000)) 'The upgrade did not stop the running old daemon.'
    $daemon = $null
    $entry = Get-ItemProperty -LiteralPath $uninstallKey
    Assert-True ($entry.DisplayVersion -eq $version) "Windows still lists version $($entry.DisplayVersion)."
    Assert-True ($entry.InstallLocation.TrimEnd('\') -eq $app) "The upgrade moved the installation to $($entry.InstallLocation)."
    $provenance = Get-Content -LiteralPath ($Installer -replace '-setup\.exe$','-build.json') -Raw | ConvertFrom-Json
    foreach ($file in $provenance.payload.PSObject.Properties) {
        Assert-True ((Get-FileHash -LiteralPath (Join-Path $app $file.Name) -Algorithm SHA256).Hash.ToLowerInvariant() -eq $file.Value) "Not replaced by the new version: $($file.Name)"
    }
    $leftovers = @(Get-ChildItem -LiteralPath $app -Recurse -Name | Where-Object { $_ -match 'frgb-(new|old)' })
    Assert-True ($leftovers.Count -eq 0) "Temporary files remain: $($leftovers -join ', ')"
    Assert-True ((Get-ItemProperty -LiteralPath $runKey).freeRGB -eq ('"' + (Join-Path $app 'freergb-launcher.exe') + '" --daemon-only --autostart')) 'Autostart is wrong after the upgrade.'
    Assert-True (-not (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard')) 'The upgrade must not add the motherboard service.'

    $daemon = Start-Daemon
    Assert-True ((Invoke-Api 'daemon.version').Contains($version)) 'The new daemon reports another version.'
    Assert-True ((Invoke-Api 'profiles.list').Contains('FromOldVersion')) 'The profile of the old version is missing.'
    Invoke-Api 'profiles.load' '{"name":"FromOldVersion"}' | Out-Null

    Invoke-Setup (Join-Path $app 'unins000.exe') "upgrade-$From-uninstall" @('/REMOVEDATA')
    Assert-True ($daemon.WaitForExit(10000)) 'Removal did not stop the daemon.'
    $daemon = $null
    Assert-True (-not (Test-Path -LiteralPath $uninstallKey)) 'The Windows app entry remains.'
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while ((Test-Path -LiteralPath $app) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 500 }
    Assert-True (-not (Test-Path -LiteralPath $app)) "Files of $From remain: $((Get-ChildItem -LiteralPath $app -Recurse -Name -ErrorAction SilentlyContinue) -join ', ')"
    "PASS: $version installs over $oldVersion, keeps folder and profile, and is removed completely." | Tee-Object -FilePath "$logs/upgrade-$From-result.txt"
} finally {
    if ($null -ne $daemon -and -not $daemon.HasExited) { Stop-Process -Id $daemon.Id -ErrorAction SilentlyContinue }
}
