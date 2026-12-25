param(
    [string]$Installer,
    [string]$BinDir = "$PSScriptRoot/../target/release",
    [switch]$ModelOnly
)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Windows is required.' }
if (-not $ModelOnly -and ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP)) {
    throw 'Installation lifecycle tests run only on an ephemeral GitHub Windows runner. Use -ModelOnly locally.'
}
function Assert-True($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Invoke-TestProcess([string]$File, [string[]]$Arguments, [int[]]$Allowed = @(0), [int]$Timeout = 60000) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if (-not $process.WaitForExit($Timeout)) {
        Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
        throw "Timed out: $File"
    }
    Assert-True ($Allowed -contains $process.ExitCode) "Unexpected exit $($process.ExitCode): $File"
}
$workspace = (Resolve-Path "$PSScriptRoot/..").Path
$logs = Join-Path $workspace 'target/installer-acceptance'
New-Item -ItemType Directory -Path $logs -Force | Out-Null
# Installer policy model (product matching, uninstall command parsing, opt-in flags).
& cargo test -p freergb-installer --locked *> "$logs/model-tests.log"
if ($LASTEXITCODE -ne 0) { throw 'Installer model assertions failed.' }
'PASS: installer matching and command parsing'
if ($ModelOnly) { exit 0 }
if (-not $Installer) {
    $metadata = & cargo metadata --manifest-path "$workspace/Cargo.toml" --format-version 1 --no-deps --locked | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve installer version.' }
    $version = ($metadata.packages | Where-Object { $_.name -eq 'freergb-gui' }).version
    if (-not $version) { throw 'Workspace application version is missing.' }
    $Installer = Join-Path $workspace "target/dist/freeRGB-$version-windows-x86_64-setup.exe"
}

# Never use this acceptance script on an existing personal installation.
# Per-machine install (docs/SETUP_WIZARD.md): HKLM registration, common shortcuts.
$uninstallKey = 'HKLM:/Software/Microsoft/Windows/CurrentVersion/Uninstall/{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1'
$runKey = 'HKLM:/Software/Microsoft/Windows/CurrentVersion/Run'
$config = Join-Path $env:APPDATA 'freeRGB'
Assert-True (-not (Test-Path -LiteralPath $uninstallKey)) 'A freeRGB installation already exists.'
Assert-True (-not (Test-Path -LiteralPath $config)) 'Existing freeRGB user data must not be touched.'
Assert-True (-not (Get-Process freergbd -ErrorAction SilentlyContinue)) 'A daemon already exists.'
Assert-True ($null -eq (Get-ItemProperty -LiteralPath $runKey -Name freeRGB -ErrorAction SilentlyContinue)) 'Existing startup registration must not be touched.'
$root = Join-Path ([System.IO.Path]::GetFullPath($env:RUNNER_TEMP)) ('freeRGB Installer ' + [guid]::NewGuid().ToString('N'))
$app = Join-Path $root 'installed app'
$groupName = 'freeRGB'
$group = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $groupName
$desktop = Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'freeRGB.lnk'
Assert-True (-not (Test-Path -LiteralPath $desktop)) 'An existing desktop shortcut must not be touched.'
Assert-True (-not (Test-Path -LiteralPath $group)) 'An existing Start Menu group must not be touched.'
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$BinDir = (Resolve-Path -LiteralPath $BinDir).Path
New-Item -ItemType Directory -Path "$config/profiles" -Force | Out-Null
$sentinel = Join-Path $config 'profiles/InstallerSentinel.json'
[System.IO.File]::WriteAllText($sentinel, 'preserve user data')
function Install-Test([string]$Name, [string]$Tasks) {
    $arguments = @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/DIR="{0}"' -f $app),('/LOG="{0}"' -f (Join-Path $logs "$Name.log")))
    if ($Tasks -ne 'DEFAULT') { $arguments += "/TASKS=$Tasks" }
    Invoke-TestProcess $Installer $arguments
    Assert-True ((Get-Content -LiteralPath $sentinel -Raw) -eq 'preserve user data') 'Setup changed user profiles.'
}
function Get-Startup { (Get-ItemProperty -LiteralPath $runKey -Name freeRGB -ErrorAction SilentlyContinue).freeRGB }
function Start-Virtual([string]$Directory) {
    $process = Start-Process -FilePath (Join-Path $Directory 'freergbd.exe') -ArgumentList @('--no-hardware','--virtual-device','--no-state') -WindowStyle Hidden -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    do {
        & (Join-Path $Directory 'freergb.exe') ctl daemon.version *> "$logs/daemon-ready.log"
        if ($LASTEXITCODE -eq 0) { return $process }
        Assert-True (-not $process.HasExited) 'Virtual daemon exited during startup.'
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
    throw 'Virtual daemon did not become ready.'
}
$daemon = $null
$fixtureBrokerInstalled = $false
try {
    # HKCU is attacker-controlled at the elevated installer boundary. A legacy
    # entry must stop setup, never execute its registered command as admin.
    $legacyKey = 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1'
    Assert-True (-not (Test-Path -LiteralPath $legacyKey)) 'Existing per-user install must not be touched.'
    $legacyFixture = Join-Path $root 'legacy-fixture.exe'
    $legacySource = Join-Path $root 'legacy-fixture.cs'
    New-Item -ItemType Directory -Path $root -Force | Out-Null
    [IO.File]::WriteAllText($legacySource,'class Fixture { static void Main() { System.IO.File.WriteAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory,"legacy-was-executed.txt"),"UNEXPECTED"); } }')
    & (Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe') /nologo /target:winexe "/out:$legacyFixture" $legacySource
    Assert-True ($LASTEXITCODE -eq 0) 'Legacy non-destructive marker fixture did not compile.'
    New-Item -Path $legacyKey -Force | Out-Null
    try {
        New-ItemProperty -Path $legacyKey -Name UninstallString -Value ('"' + $legacyFixture + '"') -PropertyType String | Out-Null
        $legacyLog = Join-Path $logs 'blocked-per-user.log'
        Invoke-TestProcess $Installer @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/DIR="{0}"' -f $app),('/LOG="{0}"' -f $legacyLog)) @(1,2,3,4,5,6,7,8)
        Assert-True ((Get-Content -LiteralPath $legacyLog -Raw) -match 'Windows(-Einstellungen| Settings) > Apps') 'Legacy migration failed for an unexpected reason.'
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $root 'legacy-was-executed.txt'))) 'An elevated user-controlled uninstaller was executed.'
        Assert-True (-not (Test-Path -LiteralPath "$app/freergbd.exe")) 'Setup continued despite the blocked legacy migration.'
    } finally { Remove-Item -LiteralPath $legacyKey -Recurse -Force }
    # The setup window opens (software rendering, no graphics driver needed).
    $env:FREERGB_SETUP_NO_UPDATE = '1'
    $window = Start-Process -FilePath $Installer -PassThru
    try {
        $deadline = [DateTime]::UtcNow.AddSeconds(20)
        do { Start-Sleep -Milliseconds 500; $window.Refresh() } while (-not $window.HasExited -and $window.MainWindowHandle -eq 0 -and [DateTime]::UtcNow -lt $deadline)
        Assert-True (-not $window.HasExited -and $window.MainWindowHandle -ne 0) 'The setup window did not open.'
        Start-Sleep -Seconds 4
        try {
            Add-Type -AssemblyName System.Windows.Forms, System.Drawing
            $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
            $bitmap = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
            [System.Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
            $bitmap.Save("$logs/setup-window.png")
        } catch { "Screenshot not available: $($_.Exception.Message)" }
    } finally { if (-not $window.HasExited) { Stop-Process -Id $window.Id; $window.WaitForExit() } }
    Assert-True (-not (Test-Path -LiteralPath "$app/freergbd.exe")) 'Opening the setup window must not install anything.'
    Install-Test 'fresh-defaults' 'DEFAULT'
    $provenancePath = Join-Path (Split-Path -Parent $Installer) ([IO.Path]::GetFileName($Installer) -replace '-setup\.exe$','-build.json')
    $provenance = Get-Content -LiteralPath $provenancePath -Raw | ConvertFrom-Json
    foreach ($entry in $provenance.payload.PSObject.Properties) {
        Assert-True ((Get-FileHash -LiteralPath (Join-Path $app $entry.Name) -Algorithm SHA256).Hash.ToLowerInvariant() -eq $entry.Value) "Installed payload differs from build manifest: $($entry.Name)"
    }
    foreach ($file in @('freergb.exe','freergbd.exe','freergb-gui.exe','freergb-gui-legacy.exe','freergb-launcher.exe','freergb-tray.exe','freergb-mainboard.exe','freergb-mainboard-service.exe','freergb-keyboard-input.exe','unins000.exe')) {
        Assert-True (Test-Path -LiteralPath (Join-Path $app $file)) "Missing installed file $file"
    }
    Assert-True (Test-Path -LiteralPath "$group/freeRGB.lnk") 'Start Menu should default on.'
    Assert-True (-not (Test-Path -LiteralPath $desktop)) 'Desktop should default off.'
    Assert-True ((Get-Startup) -eq ('"' + (Join-Path $app 'freergb-launcher.exe') + '" --daemon-only --autostart')) 'Autostart should start only the daemon and quote spaces.'
    Assert-True (Test-Path -LiteralPath "$app/freergb-gui.exe") 'Native GUI executable missing.'
    Assert-True (-not (Test-Path -LiteralPath "$app/freergb-desktop.exe")) 'Retired Tauri GUI must not be installed.'
    foreach ($file in @('install-mainboard.ps1','remove-mainboard.ps1','stop-installed-tray.ps1','mainboard-prerequisites.psm1','mainboard-packages.json')) {
        Assert-True (Test-Path -LiteralPath (Join-Path $app $file)) "Missing optional prerequisite bootstrap file $file"
    }
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $app 'mainboard-provider.json'))) 'Default/silent setup must not enable optional motherboard access.'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $config 'keyboard-reactive.json'))) 'Default setup must not enable keyboard capture.'
    Assert-True (-not (Get-Process freergb-keyboard-input -ErrorAction SilentlyContinue)) 'Default setup unexpectedly started keyboard input capture.'
    Assert-True (-not (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard')) 'Default/silent setup must not create a privileged service.'
    Assert-True (Test-Path -LiteralPath $uninstallKey) 'Per-machine uninstall registration missing.'
    Assert-True (Test-Path -LiteralPath "$app/setup.log") 'Setup left no log.'
    # The virtual service answers first, so the launcher never opens hardware.
    $daemon = Start-Virtual $app
    & "$PSScriptRoot/test-open-app.ps1" -InstallRoot $app
    $startLog = Get-Content -LiteralPath "$config/start.log" -Raw
    $startLog | Out-File "$logs/start.log"
    Assert-True ($startLog -match 'freergb-launcher: freergb-gui started' -and $startLog -match 'freergb-gui: window is open') "The app left no start log: $startLog"
    Install-Test 'upgrade-options-off' 'desktopicon'
    Assert-True ($daemon.WaitForExit(10000)) 'Upgrade did not gracefully stop its installed daemon.'
    Assert-True ($daemon.ExitCode -eq 0) 'Installed daemon did not exit cleanly.'
    $daemon = $null
    Assert-True (-not (Test-Path -LiteralPath "$group/freeRGB.lnk")) 'Deselected Start Menu shortcut remains.'
    Assert-True (Test-Path -LiteralPath $desktop) 'Selected desktop shortcut missing.'
    Assert-True ((Get-Startup) -eq ('"' + (Join-Path $app 'freergb-launcher.exe') + '" --daemon-only --autostart')) 'Service autostart must always stay registered.'
    $daemon = Start-Virtual $BinDir
    Install-Test 'upgrade-other-copy-running' 'startmenu'
    Assert-True (-not $daemon.HasExited) 'Setup stopped a daemon from another checkout.'
    & (Join-Path $BinDir 'freergb.exe') stop-installed-daemon --directory $BinDir
    Assert-True ($LASTEXITCODE -eq 0 -and $daemon.WaitForExit(10000)) 'Unrelated test daemon cleanup failed.'
    $daemon = $null
    Assert-True (-not (Test-Path -LiteralPath $desktop)) 'Deselected desktop shortcut remains.'
    # Real uninstall hook with an owned synthetic service; never load hardware/driver code.
    Assert-True (-not (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard')) 'An unrelated broker exists before installer acceptance.'
    $fixtureDirectory = Join-Path $root 'synthetic broker maintenance'
    & "$PSScriptRoot/build-mainboard-helper.ps1" -OutputDirectory $fixtureDirectory -Mode FixtureV1
    $maintenance = Join-Path $fixtureDirectory 'freergb-mainboard-service.exe'
    $manifest = Get-Content -LiteralPath "$workspace/packaging/windows/mainboard-packages.json" -Raw | ConvertFrom-Json
    $cache = Join-Path $workspace 'target/prerequisite-tests/downloads'
    $archive = Join-Path $cache $manifest.packages.lhm.file
    $ownerSid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $hash = (Get-FileHash -LiteralPath $maintenance).Hash
    & $maintenance --install --consent $ownerSid $hash $archive $cache
    Assert-True ($LASTEXITCODE -eq 0) 'Owned synthetic broker installation failed.'
    $fixtureBrokerInstalled = $true
    Assert-True (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard') 'Synthetic broker not registered.'
    $daemon = Start-Virtual $app
    Invoke-TestProcess "$app/unins000.exe" @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/LOG="{0}"' -f (Join-Path $logs 'uninstall.log')))
    Assert-True ($daemon.WaitForExit(10000) -and $daemon.ExitCode -eq 0) 'Uninstall did not gracefully stop its daemon.'
    $daemon = $null
    foreach ($file in @('freergb.exe','freergbd.exe','freergb-gui.exe','freergb-gui-legacy.exe','freergb-launcher.exe','freergb-mainboard.exe','freergb-mainboard-service.exe','freergb-keyboard-input.exe','remove-mainboard.ps1')) {
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $app $file))) "Installed file remains: $file"
    }
    Assert-True (-not (Test-Path -LiteralPath $uninstallKey)) 'Uninstall registry entry remains.'
    Assert-True (-not (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard')) 'Uninstall did not remove its owned broker registration.'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'freeRGB/MainboardBroker'))) 'Uninstall did not remove owned protected broker files.'
    Assert-True ($null -eq (Get-Startup)) 'Startup entry remains after uninstall.'
    Assert-True (-not (Test-Path -LiteralPath "$group/freeRGB.lnk")) 'Start Menu shortcut remains after uninstall.'
    Assert-True ((Get-Content -LiteralPath $sentinel -Raw) -eq 'preserve user data') 'Uninstall deleted profiles.'
    # The program folder goes as well (cmd removes it after the uninstaller exits).
    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    while ((Test-Path -LiteralPath $app) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 500 }
    Assert-True (-not (Test-Path -LiteralPath $app)) "Program folder remains: $((Get-ChildItem -LiteralPath $app -Recurse -Name -ErrorAction SilentlyContinue) -join ', ')"

    # Nobody gets locked in: with damaged service records the guarded removal
    # refuses, but freeRGB no longer starts with Windows and the next attempt
    # after a restart removes everything.
    Install-Test 'reinstall-for-recovery' 'DEFAULT'
    & $maintenance --install --consent $ownerSid $hash $archive $cache
    Assert-True ($LASTEXITCODE -eq 0) 'Synthetic broker reinstallation failed.'
    $serviceKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard'
    Set-ItemProperty -LiteralPath "$serviceKey\Parameters" -Name AllowedUserSid -Value 'S-1-5-21-1-2-3-1001'
    Invoke-TestProcess "$app/unins000.exe" @('/VERYSILENT',('/LOG="{0}"' -f (Join-Path $logs 'uninstall-refused.log'))) @(1) 120000
    Assert-True ($null -eq (Get-Startup)) 'Autostart must be gone even when removal is refused.'
    Assert-True ((Get-ItemProperty -LiteralPath $serviceKey).Start -eq 4) 'The service must be disabled when removal is refused.'
    Assert-True (Test-Path -LiteralPath "$app/unins000.exe") 'A refused removal must stay repeatable.'
    Invoke-TestProcess "$app/unins000.exe" @('/VERYSILENT',('/LOG="{0}"' -f (Join-Path $logs 'uninstall-same-boot.log'))) @(1) 120000
    # Simulate the restart: the service is not running and the boot time differs.
    Stop-Service -Name freeRGBMainboard -Force
    [IO.File]::WriteAllText("$app/mainboard-removal-pending.txt", '200001010000')
    Invoke-TestProcess "$app/unins000.exe" @('/VERYSILENT','/REMOVEDATA',('/LOG="{0}"' -f (Join-Path $logs 'uninstall-recovered.log'))) @(0) 120000
    Assert-True (-not (Test-Path -LiteralPath $serviceKey)) 'Recovered removal left the service registered.'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'freeRGB/MainboardBroker'))) 'Recovered removal left protected files.'
    Assert-True (-not (Test-Path -LiteralPath $uninstallKey)) 'Recovered removal left the Windows app entry.'
    Assert-True (-not (Test-Path -LiteralPath $config)) '/REMOVEDATA left profiles and settings.'
    'PASS: per-machine install, default tasks, reinstall/upgrade path, option removal, scoped shutdown, uninstall and preserved profiles.' | Tee-Object -FilePath "$logs/lifecycle-result.txt"
} finally {
    if ($null -ne $daemon -and -not $daemon.HasExited) { Stop-Process -Id $daemon.Id -ErrorAction SilentlyContinue }
    if ($fixtureBrokerInstalled -and (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard')) {
        & $maintenance --remove --consent $ownerSid
    }
}
