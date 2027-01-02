# Runs this copy of freeRGB from its own folder. Nothing is installed.
# -Quiet is how freeRGB.exe calls this: no console, so questions appear as message boxes.
# -Boot is the start with Windows: only the lights, no window and no questions.
# freeRGB.exe calls it with -Close before an update, and with -Trial and a file to write
# once the new version runs. It ends with 3 when that does not come up.
param([switch]$Stop, [switch]$Quiet, [switch]$Boot, [switch]$Close, [string]$Trial)
$ErrorActionPreference = 'Stop'
$app = Join-Path $PSScriptRoot 'app'
$modules = Join-Path $PSScriptRoot 'modules'
$key = 'd68d44208f959ab2de8135ceba0d1a8d9e1d3262e4650fd8567a26dad583e085'

$settings = Join-Path $env:APPDATA 'freeRGB\mainboard-rgb.json'
# The header setup of this version, kept while the normal freeRGB runs.
$mine = Join-Path $env:APPDATA 'freeRGB\tryout-setup.json'
$state = Join-Path $env:APPDATA 'freeRGB\state.json'
$poisonDone = Join-Path $env:APPDATA 'freeRGB\tryout-poison-1.1.0'
$before = Join-Path $env:APPDATA 'freeRGB\before-tryout.json'

$autostart = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$autostartName = 'freeRGB try-out'

# The normal freeRGB starts 45 seconds after sign-in and does not know this setup. It
# leaves a service that already runs alone, so this version only has to be there first.
function Set-Autostart {
    $null = New-Item -Path $autostart -Force:$false -ErrorAction SilentlyContinue
    Set-ItemProperty -Path $autostart -Name $autostartName -Value ('"' + (Join-Path $PSScriptRoot 'freeRGB.exe') + '" --autostart') -ErrorAction SilentlyContinue
}

function Start-Lights {
    $arguments = '--module-source "{0}" --module-dev-key {1}' -f $modules, $key
    $null = Start-Process (Join-Path $app 'freergbd.exe') -ArgumentList $arguments -WorkingDirectory $PSScriptRoot -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $PSScriptRoot 'log.txt') -RedirectStandardError (Join-Path $PSScriptRoot 'log-errors.txt')
}

# The helper that reaches the memory sticks. It asks first, then Windows asks for
# permission; both once, and again only when the helper itself changed.
function Install-Ram {
    if ($Boot) { return }
    $helper = Join-Path $PSScriptRoot 'ram\ram-service.exe'
    $installed = Join-Path $env:ProgramFiles 'freeRGB RAM\ram-service.exe'
    $declined = Join-Path $env:APPDATA 'freeRGB\tryout-ram-declined'
    if (-not (Test-Path $helper) -or -not (Test-Path (Join-Path $env:ProgramFiles 'PawnIO\PawnIOLib.dll'))) { return }
    $current = { (Test-Path $installed) -and (Get-FileHash $installed).Hash -eq (Get-FileHash $helper).Hash }
    if (& $current) { return }
    $hash = (Get-FileHash $helper).Hash
    if ((Test-Path $declined) -and ([IO.File]::ReadAllText($declined) -eq $hash)) { return }
    $question = "Do you want freeRGB to light your RAM as well?`n`nThis installs a small Windows service. RAM sticks that share one address after a cold start get their own, as other RGB programs do. There are rare reports of RAM that stopped working after using such programs."
    try {
        $answer = Show-Box $question 'YesNo'
        # The question can stay open for long, and be answered elsewhere meanwhile.
        if (& $current) { return }
        if ($answer -ne 'Yes') { throw 'declined' }
        Unblock-File $helper
        Start-Process $helper -ArgumentList '--install --give-addresses' -Verb RunAs -Wait
    } catch {
        # The answer was no: do not ask again for this version.
        [IO.File]::WriteAllText($declined, $hash)
    }
}

function Add-WindowCalls {
    if ('FreeRgb.Window' -as [type]) { return }
    Add-Type -Namespace FreeRgb -Name Window -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
'@
}

# The icon that reaches the lights while the window is closed. A second one ends by itself.
function Start-Tray {
    $tray = Join-Path $app 'freergb-tray.exe'
    if (Test-Path $tray) { $null = Start-Process $tray -WorkingDirectory $PSScriptRoot -PassThru }
}

# Asks the icon to go, so that it does not stay behind as an empty spot.
function Stop-Tray {
    $icons = @(Get-Process -Name 'freergb-tray' -ErrorAction SilentlyContinue)
    if (-not $icons) { return }
    $tray = Join-Path $app 'freergb-tray.exe'
    if (Test-Path $tray) {
        Start-Process $tray -ArgumentList '--quit' -Wait
        $icons | ForEach-Object { $null = $_.WaitForExit(3000) }
    }
    $icons | Where-Object { -not $_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
}

# Opens the window, or brings the one that is open to the front.
function Open-Window {
    $own = Join-Path $app 'freergb-gui.exe'
    $open = @(Get-Process -Name 'freergb-gui' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $own -and $_.MainWindowHandle -ne 0 })
    if ($open) {
        Add-WindowCalls
        $window = $open[0].MainWindowHandle
        if ([FreeRgb.Window]::IsIconic($window)) { $null = [FreeRgb.Window]::ShowWindowAsync($window, 9) }
        $null = [FreeRgb.Window]::SetForegroundWindow($window)
        return
    }
    $process = Start-Process $own -ArgumentList '--started' -WorkingDirectory $PSScriptRoot -PassThru
    # Without this, Windows PowerShell does not know the exit code later.
    $null = $process.Handle
    $process
}

# Goes on once the lights and the window are there.
function Confirm-Start($window) {
    for ($i = 0; -not (Invoke-Service 'daemon.version'); $i++) {
        if ($i -ge 30) { throw 'freeRGB did not start. What went wrong is in log.txt and log-errors.txt.' }
        Start-Sleep -Seconds 1
    }
    if ($window) {
        Start-Sleep -Seconds 3
        if ($window.HasExited -and $window.ExitCode) { throw 'The window of freeRGB closed right after it opened.' }
    }
    if ($Trial) { [IO.File]::WriteAllText($Trial, 'started') }
    $script:confirmed = $true
}

# The normal freeRGB cannot read a header setup with separate parts.
function Test-Parts($file) { (Test-Path $file) -and ([IO.File]::ReadAllText($file) -match '"parts"') }

function Get-Installed {
    $id = '{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1'
    foreach ($root in 'HKLM:', 'HKCU:') {
        $entry = Get-ItemProperty "$root\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id" -ErrorAction SilentlyContinue
        if ($entry -and $entry.InstallLocation) { $entry.InstallLocation.TrimEnd('\') }
    }
    Join-Path $env:ProgramFiles 'freeRGB'
}

# An earlier try-out version runs from its own folder and kept these two files there.
function Get-Running {
    foreach ($process in @(Get-Process -Name 'freergbd' -ErrorAction SilentlyContinue)) {
        if (-not $process.Path) { continue }
        $folder = Split-Path $process.Path
        $folder
        foreach ($pair in @('my-setup.json', $mine), @('before.json', $before)) {
            $old = Join-Path (Split-Path $folder) $pair[0]
            if ((Test-Path $old) -and -not (Test-Path $pair[1])) { Copy-Item $old $pair[1] }
        }
    }
}

function Show-Box($text, $buttons) {
    Add-Type -AssemblyName System.Windows.Forms
    # In front of the window that has just opened.
    $front = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true }
    "$([System.Windows.Forms.MessageBox]::Show($front, $text, 'freeRGB', [System.Windows.Forms.MessageBoxButtons]$buttons, [System.Windows.Forms.MessageBoxIcon]::Warning))"
}

function Stop-FreeRgb {
    foreach ($folder in @($app) + @(Get-Running) + @(Get-Installed) | Select-Object -Unique) {
        if (-not (Test-Path (Join-Path $folder 'freergbd.exe'))) { continue }
        & (Join-Path $app 'freergb.exe') stop-installed-daemon --directory $folder
        if ($LASTEXITCODE -ne 0) { throw 'freeRGB did not stop. Restart the PC and run this again.' }
    }
}

function Invoke-Service($method, $json) {
    $cli = Join-Path $app 'freergb.exe'
    # Windows PowerShell drops plain quotes when it calls a program.
    try {
        $answer = if ($json) { & $cli ctl $method $json.Replace('"', '\"') 2>$null } else { & $cli ctl $method 2>$null }
        $answer = $answer | Out-String | ConvertFrom-Json
    } catch { return $null }
    if ($answer.result) { $answer.result } else { $answer }
}

# Puts the new Poison in the effect list, once, so that removing it there lasts.
# If the older one was on, the new one takes its place with its own colours.
function Add-Poison($wasOn) {
    if (Test-Path $poisonDone) { return }
    $asked = $false
    for ($i = 0; $i -lt 20; $i++) {
        $status = Invoke-Service 'marketplace.status'
        if ($status.packages) {
            $new = @($status.packages.installed | Where-Object { $_.id -eq 'poison' -and $_.version -eq '1.5.1' })
            if ($new) {
                if ($wasOn) {
                    $defaults = @{}
                    foreach ($p in $new[0].parameters) { $defaults[$p.key] = $p.default }
                    $effect = @{ type = 'marketplace'; id = 'poison'; version = '1.5.1'; parameters = $defaults }
                    $null = Invoke-Service 'effects.set' ($effect | ConvertTo-Json -Compress)
                }
                [IO.File]::WriteAllText($poisonDone, 'done')
                return
            }
            if (-not $status.packages.job -and -not $asked) {
                $asked = $true
                $null = Invoke-Service 'marketplace.install' '{"id":"poison"}'
            }
        }
        Start-Sleep -Seconds 1
    }
    Write-Host 'Poison could not be added. You can still install it from the Marketplace page.'
}

function Write-Drivers($text) {
    Write-Host $text
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'log-drivers.txt'), "$(Get-Date -Format s) $text`r`n")
}

# A driver that another one took over from. Everything saved for its devices moves along.
$replaced = @{ 'logitech-hidpp20' = 'logitech' }

function Move-DeviceSettings {
    foreach ($file in @(Get-ChildItem -LiteralPath (Join-Path $env:APPDATA 'freeRGB') -Filter '*.json' -File -Recurse -ErrorAction SilentlyContinue)) {
        $text = [IO.File]::ReadAllText($file.FullName)
        $moved = $text
        foreach ($id in $replaced.Keys) { $moved = $moved.Replace("module:${id}:", "module:$($replaced[$id]):") }
        if ($moved -ne $text) { [IO.File]::WriteAllText($file.FullName, $moved) }
    }
}

# The drivers in use: a replaced one no longer counts once its successor is installed.
function Get-Drivers($status) {
    @($status.installed | Where-Object { $_.id -and ($wanted.ContainsKey($_.id) -or
        ($replaced.ContainsKey($_.id) -and @($status.installed.id) -notcontains $replaced[$_.id])) })
}

# An installed driver is only replaced when its device is set up again, so do that here.
function Update-Drivers {
    $cli = Join-Path $app 'freergb.exe'
    $wanted = @{ 'logitech' = '0.1.4'; 'mountain-keyboard' = '0.1.6' }
    for ($i = 0; $i -lt 15; $i++) {
        Start-Sleep -Seconds 1
        try { $answer = & $cli ctl modules.status 2>$null | Out-String | ConvertFrom-Json } catch { continue }
        $status = if ($answer.result) { $answer.result } else { $answer }
        $known = @(Get-Drivers $status)
        if (-not $known) { if ($i -ge 5) { return } else { continue } }
        $old = @($known | Where-Object { $_.version -ne $wanted[$_.id] } | ForEach-Object { $_.id })
        if (-not $old) { Write-Drivers 'The mouse and keyboard drivers are up to date.'; return }
        $versions = ($known | ForEach-Object { "$($_.id) $($_.version)" }) -join ', '
        $reason = "driver list: $($status.catalog.state) $($status.catalog.message)".Trim()
        $keys = @($status.cards | Where-Object { $_.configured -and ($old -contains $_.module -or @($old | ForEach-Object { $replaced[$_] }) -contains $_.module) -and $_.phase -ne 'not_connected' } | ForEach-Object { $_.key })
        if ($status.catalog.state -ne 'ready' -or -not $keys) { continue }
        # Windows PowerShell drops plain quotes when it calls a program.
        $list = ($keys | ForEach-Object { '\"' + $_ + '\"' }) -join ','
        & $cli ctl modules.setup.retry ('{\"keys\":[' + $list + ']}') | Out-Null
        Write-Drivers "Updating the mouse and keyboard drivers. Before: $versions."
        $asked = $true
        break
    }
    for ($i = 0; $asked -and $i -lt 45; $i++) {
        Start-Sleep -Seconds 1
        try { $answer = & $cli ctl modules.status 2>$null | Out-String | ConvertFrom-Json } catch { continue }
        $status = if ($answer.result) { $answer.result } else { $answer }
        $known = @(Get-Drivers $status)
        if (-not $known) { continue }
        $versions = ($known | ForEach-Object { "$($_.id) $($_.version)" }) -join ', '
        $old = @($known | Where-Object { $_.version -ne $wanted[$_.id] } | ForEach-Object { $_.id })
        if (-not $old) { Write-Drivers "The mouse and keyboard drivers are updated: $versions."; return }
    }
    if (-not $status) { Write-Drivers 'freeRGB did not answer, so the drivers were not checked.' }
    if ($old) {
        $text = "The mouse and keyboard drivers were not updated. In use: $versions; $reason; devices found: $($keys.Count)."
        Write-Drivers $text
        if (($asked -or $status.catalog.state -ne 'ready') -and $Quiet -and -not $Boot) { $null = Show-Box $text 'OK' }
    }
}

try {
    if (-not (Test-Path (Join-Path $app 'freergbd.exe'))) { throw 'Unzip the whole folder first, then run Start from there.' }

    # Whoever started this file has already agreed to run it. Without this, Windows asks
    # again for every program of a downloaded zip, at every start.
    Get-ChildItem -LiteralPath $PSScriptRoot -File -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue
    Get-ChildItem -LiteralPath $app, $modules -File -Recurse -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue

    # Windows is still loading drivers right after sign-in.
    if ($Boot -and -not $Close) { Start-Sleep -Seconds 10 }

    # Two starts at once would both open the devices. The second one waits here, and then
    # finds the service of the first.
    $turn = New-Object System.Threading.Mutex($false, 'Local\freeRGB.Start.v1')
    try { $myTurn = $turn.WaitOne(60000) } catch [System.Threading.AbandonedMutexException] { $myTurn = $true }

    # Already on from this folder: only the window is wanted.
    $own = Join-Path $app 'freergbd.exe'
    if ($Quiet -and -not $Close -and @(Get-Process -Name 'freergbd' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $own }) -and (Invoke-Service 'daemon.version')) {
        if ($Boot) { $window = $null } else { $window = Open-Window }
        Confirm-Start $window
        Start-Tray
        if ($myTurn) { $turn.ReleaseMutex() }
        Install-Ram
        return
    }

    # The window saves its last changes before it goes, so wait for it.
    $windows = @(Get-Process -Name 'freergb-gui' -ErrorAction SilentlyContinue)
    # A minimised one may not react until it is shown again.
    if ($windows) { Add-WindowCalls }
    foreach ($window in $windows) {
        if ([FreeRgb.Window]::IsIconic($window.MainWindowHandle)) { $null = [FreeRgb.Window]::ShowWindowAsync($window.MainWindowHandle, 9) }
        $null = $window.CloseMainWindow()
    }
    $windows | ForEach-Object { $null = $_.WaitForExit(15000) }
    Stop-Tray
    Stop-FreeRgb
    # The service has saved everything by now, so one that still hangs loses nothing.
    $windows | Where-Object { -not $_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
    if ($Close) { return }
    if ($Stop) {
        Remove-ItemProperty -Path $autostart -Name $autostartName -ErrorAction SilentlyContinue
        # The normal freeRGB refuses its whole state when a device is above 100 %.
        if (Test-Path $state) {
            $text = [IO.File]::ReadAllText($state)
            $levels = [regex]::Match($text, '"device_brightness"\s*:\s*\{[^}]*\}').Value
            if ($levels) {
                $capped = $levels -replace '(:\s*)(1\.\d*[1-9]\d*|2(\.0*)?)(?=\s*[,}])', '${1}1.0'
                if ($capped -ne $levels) {
                    [IO.File]::WriteAllText($state, $text.Replace($levels, $capped))
                }
            }
        }
        $normal = Get-Installed | Where-Object { Test-Path (Join-Path $_ 'freergb-launcher.exe') } | Select-Object -First 1
        if ($normal) {
            if (Test-Parts $settings) {
                Move-Item -Force $settings $mine
                if (Test-Path $before) { Move-Item -Force $before $settings }
            }
            Start-Process (Join-Path $normal 'freergb-launcher.exe') -ArgumentList '--daemon-only'
            Write-Host 'The try-out version is off and your normal freeRGB runs again.'
        } else { Write-Host 'freeRGB is off and no longer starts with Windows. Open freeRGB.exe to turn it back on.' }
        return
    }

    $names = 'OpenRGB', 'SignalRgb', 'SignalRgbLauncher', 'iCUE', 'BaseCamp', 'Base Camp', 'Mountain Base Camp',
        'ArmouryCrate', 'ArmouryCrate.Service', 'ArmouryCrateService', 'LightingService'
    while (-not $Boot -and ($running = @(Get-Process -Name $names -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name -Unique))) {
        $text = "These also control your lights, and freeRGB stays off the hardware while they run: $($running -join ', ')"
        if ($Quiet) {
            $answer = Show-Box "$text`n`nClose them, then choose Retry. Ignore carries on anyway." 'AbortRetryIgnore'
            if ($answer -eq 'Abort') { return }
            if ($answer -eq 'Ignore') { break }
        } else {
            Write-Host $text
            $answer = Read-Host 'Close them, then press Enter (or type S to carry on anyway)'
            if ($answer -eq 'S') { break }
        }
    }

    # Back from the normal freeRGB: the setup that was kept aside returns.
    if ((Test-Path $mine) -and -not (Test-Parts $settings)) {
        if (Test-Path $settings) { Copy-Item -Force $settings $before }
        Copy-Item -Force $mine $settings
    }
    $poisonOn = (Test-Path $state) -and ([IO.File]::ReadAllText($state) -match '"effect"\s*:\s*\{[^{}]*"id"\s*:\s*"poison"')

    Move-DeviceSettings
    Start-Lights
    Start-Sleep -Seconds 2
    if ($Boot) { $window = $null } else { $window = Open-Window }
    Confirm-Start $window
    Start-Tray
    if ($myTurn) { $turn.ReleaseMutex() }
    Set-Autostart
    Install-Ram
    Add-Poison $poisonOn
    Update-Drivers
    # A slow sign-in can let the normal freeRGB start first after all.
    for ($i = 0; $Boot -and $i -lt 4; $i++) {
        Start-Sleep -Seconds 15
        $others = @(Get-Process -Name 'freergbd' -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path -ne $own })
        if ($others) { Stop-FreeRgb; Start-Lights }
    }
    Write-Host 'freeRGB is open. The lights stay on when its window is closed; the icon beside the clock opens it again and quits it. It starts with Windows; Stop turns that off.'
} catch {
    if ($Close) { exit 1 }
    if ($Trial -and -not $confirmed) { exit 3 }
    if ($Boot) { [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'log-start.txt'), "$_") }
    elseif ($Quiet) { $null = Show-Box "$($_.Exception.Message)" 'OK' }
    else { Write-Host "Stopped: $($_.Exception.Message)" -ForegroundColor Red }
}
