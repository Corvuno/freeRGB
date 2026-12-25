# Uses the packaged setup the way a person does: real mouse clicks in its window.
# Without -From it is a new installation whose first attempt to open the app is
# made to fail, so that "Open" has to be pressed. With -From the setup updates
# that published version while its app is running, and must open the new one.
# The virtual machine has no RGB or fan hardware.
param([ValidateSet('','0.1.0-beta.10')][string]$From = '', [string]$Installer)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or -not $env:RUNNER_TEMP) { throw 'This test runs only on an ephemeral GitHub Windows runner.' }
$workspace = (Resolve-Path "$PSScriptRoot/..").Path
if (-not $Installer) { $Installer = (Get-ChildItem "$workspace/target/dist/freeRGB-*-windows-x86_64-setup.exe" | Select-Object -First 1).FullName }
$version = [regex]::Match((Split-Path $Installer -Leaf), '^freeRGB-(.+)-windows').Groups[1].Value
$text = Get-Content -LiteralPath "$workspace/crates/freergb-installer/locales/en.json" -Raw | ConvertFrom-Json -AsHashtable
$logs = (New-Item -ItemType Directory -Force "$workspace/target/installer-acceptance").FullName
$name = if ($From) { "window-from-$From" } else { 'window-new' }
$app = Join-Path $env:ProgramFiles 'freeRGB'
$service = 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard'
$block = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\freergb-launcher.exe'
# Removal leaves the protected folder's lock file behind, so the folder alone says nothing.
# After an earlier test the uninstaller needs a moment to delete itself.
$end = [DateTime]::UtcNow.AddSeconds(30)
while (((Test-Path "$app\*.exe") -or (Test-Path $service)) -and [DateTime]::UtcNow -lt $end) { Start-Sleep -Milliseconds 500 }
if ((Test-Path "$app\*.exe") -or (Test-Path $service)) { throw "freeRGB is already installed: service $(Test-Path $service), $((Get-ChildItem $app -Name -ErrorAction SilentlyContinue) -join ', ')" }

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type -Namespace FreeRgbSetup -Name Mouse -ReferencedAssemblies System.Drawing.Primitives -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, System.UIntPtr extra);
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr window, System.IntPtr after, int x, int y, int width, int height, uint flags);
[DllImport("user32.dll")] public static extern System.IntPtr WindowFromPoint(System.Drawing.Point point);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr window, out uint process);
'@
function Save-Screen([string]$Step) {
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    [System.Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $image.Save("$logs/$name-$Step.png")
}
# Everything a screen reader finds in the windows of a process.
function Get-Elements([int]$ProcessId) {
    $own = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
    foreach ($window in [System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $own)) {
        $window.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)
    }
}
function Get-Names([int]$ProcessId) { @(Get-Elements $ProcessId | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique) }
function Wait-Element([System.Diagnostics.Process]$Process, [string]$Name, [int]$Seconds) {
    $end = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $end) {
        if ($Process.HasExited) { throw "The setup ended before '$Name' appeared." }
        foreach ($element in @(Get-Elements $Process.Id)) {
            if ($element.Current.Name -eq $Name -and $element.Current.IsEnabled) { return $element }
        }
        Start-Sleep -Milliseconds 300
    }
    Save-Screen 'missing'
    throw "'$Name' did not appear. The window shows: $((Get-Names $Process.Id) -join ' | ')"
}
# One click, never repeated: a button that ignores it has to fail the test.
function Click([System.Diagnostics.Process]$Process, [string]$Name, [int]$Seconds = 20, [switch]$Stays) {
    # Late hints on the first page move the buttons, so wait until they rest.
    $box = $null
    for ($calm = 0; $calm -lt 6; Start-Sleep -Milliseconds 300) {
        $now = (Wait-Element $Process $Name $Seconds).Current.BoundingRectangle
        $calm = if ($now -eq $box) { $calm + 1 } else { 0 }
        $box = $now
    }
    $Process.Refresh()
    # Above every other window (-1), without moving or resizing it (3).
    $null = [FreeRgbSetup.Mouse]::SetWindowPos($Process.MainWindowHandle, [IntPtr]-1, 0, 0, 0, 0, 3)
    $point = [System.Drawing.Point]::new([int]($box.X + $box.Width / 2), [int]($box.Y + $box.Height / 2))
    $null = [FreeRgbSetup.Mouse]::SetCursorPos($point.X, $point.Y)
    Start-Sleep -Milliseconds 300
    $owner = [uint32]0
    $null = [FreeRgbSetup.Mouse]::GetWindowThreadProcessId([FreeRgbSetup.Mouse]::WindowFromPoint($point), [ref]$owner)
    if ($owner -ne $Process.Id) { Save-Screen 'covered'; throw "'$Name' at $point is covered by $((Get-Process -Id $owner).Name)." }
    [FreeRgbSetup.Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 80
    [FreeRgbSetup.Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Write-Host "clicked '$Name' at $point"
    if ($Stays) { return }
    $end = [DateTime]::UtcNow.AddSeconds(10)
    while (-not $Process.HasExited -and (Get-Names $Process.Id) -contains $Name) {
        if ([DateTime]::UtcNow -gt $end) { Save-Screen 'ignored'; throw "The click on '$Name' did nothing. The window shows: $((Get-Names $Process.Id) -join ' | ')" }
        Start-Sleep -Milliseconds 200
    }
}
function Get-AppWindow { Get-Process freergb-gui -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$app\*" -and $_.MainWindowHandle -ne 0 } }
function Get-DaemonVersion { (& "$app\freergb.exe" ctl daemon.version 2>&1 | Out-String).Trim() }
function Show-Log { Get-Content "$app\setup.log" -ErrorAction SilentlyContinue | Where-Object { $_ -notlike 'Unpacking*' } | Out-Host }
function Invoke-Silent([string]$File, [string[]]$Arguments) {
    $process = Start-Process $File -ArgumentList $Arguments -PassThru
    if (-not $process.WaitForExit(180000)) { $process.Kill(); throw "Timed out: $File $Arguments" }
    if ($process.ExitCode -ne 0) { throw "$File $Arguments ended with code $($process.ExitCode)." }
}

$setup = $null
try {
    if ($From) {
        $old = Join-Path $env:RUNNER_TEMP "freeRGB-$From-setup.exe"
        Invoke-WebRequest -Uri "https://github.com/leotrax3d/freeRGB/releases/download/v$From/freeRGB-$From-windows-x86_64-setup.exe" -OutFile $old
        if ((Get-FileHash $old -Algorithm SHA256).Hash -ne 'b1b33de09fa591577e5a0356a2d28f73232ce7a25701003193dfd3fba660d35e') { throw "The published $From setup has an unexpected checksum." }
        Invoke-Silent $old @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART')
        Start-Process "$app\freergbd.exe" -ArgumentList '--no-hardware','--virtual-device' -WindowStyle Hidden
        Start-Sleep 3
        Start-Process "$app\freergb-gui.exe"
        Start-Sleep 8
        if (-not (Get-AppWindow) -or -not (Get-DaemonVersion).Contains($From)) { throw "$From is not running." }
    } else {
        # Windows starts this harmless program instead, so no window can open.
        New-Item $block -Force | Out-Null
        Set-ItemProperty $block Debugger "$env:WINDIR\System32\systray.exe"
    }
    $setup = Start-Process $Installer -PassThru
    if ($From) {
        Click $setup $text['setup.update.action'] 40
    } else {
        Click $setup "$($text['setup.terms.accept']) $($text['setup.terms.link'])" 40 -Stays
        Save-Screen 'accepted'
        Click $setup $text['setup.install.action']
        $null = Wait-Element $setup $text['setup.done.open'] 400
        Write-Host "after the failed start: $((Get-Names $setup.Id) -join ' | ')"
        Save-Screen 'not-opened'
        if (Get-AppWindow) { throw 'The start was not blocked; the test proves nothing.' }
        Remove-Item $block -Recurse
        Click $setup $text['setup.done.open']
    }
    $end = [DateTime]::UtcNow.AddSeconds($(if ($From) { 240 } else { 60 }))
    do { Start-Sleep 1; $window = Get-AppWindow; $answer = if ($window) { Get-DaemonVersion } } until (($answer -and $answer.Contains($version)) -or [DateTime]::UtcNow -gt $end)
    Save-Screen 'opened'
    if (-not $window) { throw "The app window did not open. The setup shows: $(if (-not $setup.HasExited) { (Get-Names $setup.Id) -join ' | ' })" }
    if (-not $answer.Contains($version)) { throw "The background service answers: $answer" }
    if (-not $setup.WaitForExit(30000)) { throw "The setup stays open: $((Get-Names $setup.Id) -join ' | ')" }
    Start-Sleep 5
    $window = @(Get-AppWindow)
    Save-Screen 'app'
    if ($window.Count -ne 1) { throw "Expected one app window, found $($window.Count)." }
    $shown = Get-Names $window[0].Id
    Write-Host "the app shows: $($shown -join ' | ')"
    if ($shown.Count -lt 3) { throw 'The app window is empty.' }
    if (-not $From -and -not (Test-Path $service)) { throw 'Motherboard support was preselected but is not installed.' }
    "PASS: $version $(if ($From) { "updates the running $From" } else { 'installs' }) by mouse, and its window opens."
} finally {
    Show-Log
    if (Test-Path $block) { Remove-Item $block -Recurse }
    if ($setup -and -not $setup.HasExited) { $setup.Kill() }
    if (Test-Path "$app\unins000.exe") { Invoke-Silent "$app\unins000.exe" @('/VERYSILENT','/REMOVEDATA') }
    $driver = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO' -ErrorAction SilentlyContinue).UninstallString
    if ($driver -match '^"([^"]+)"') { Start-Process $Matches[1] -ArgumentList '-uninstall -silent' -Wait }
}
$end = [DateTime]::UtcNow.AddSeconds(20)
while ((Test-Path "$app\*.exe") -and [DateTime]::UtcNow -lt $end) { Start-Sleep -Milliseconds 500 }
if ((Test-Path "$app\*.exe") -or (Test-Path $service)) { throw "Removal left the service or programs: $((Get-ChildItem $app -Recurse -Name) -join ', ')" }
