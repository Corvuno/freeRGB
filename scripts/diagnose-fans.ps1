# Shows at which link the way from the motherboard chip to the Cooling page
# breaks: driver, protected service, reader, freergbd. It only reads. It starts
# nothing with administrator rights, never opens the hardware itself, changes no
# setting, and leaves out user, computer and account names.
# Windows PowerShell 5.1 and newer; works with freeRGB 0.1.0-beta.10 and later.
& {
$ErrorActionPreference = 'Continue'
$lines = New-Object Collections.Generic.List[string]
$verdict = New-Object Collections.Generic.List[string]
function Hide([string]$Text) {
    $Text = $Text -replace '(?i)([a-z]:\\+users\\+)[^\\"/:*?<>|\r\n]+', '$1<user>' -replace 'S-1-[0-9-]{5,}', '<sid>'
    foreach ($name in @($env:USERNAME, (Split-Path $env:USERPROFILE -Leaf), $env:COMPUTERNAME, $env:USERDOMAIN)) {
        if ($name -and $name.Length -gt 2) { $Text = $Text -replace ('(?i)(?<![\w])' + [regex]::Escape($name) + '(?![\w])'), '<name>' }
    }
    $Text
}
function Say([string]$Text) { $safe = Hide $Text; $lines.Add($safe); Write-Host $safe }
function Part([string]$Title, [scriptblock]$Body) {
    Say ''; Say "## $Title"
    try { & $Body } catch { Say "could not be read: $($_.Exception.Message)" }
}
function Version([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return 'missing' }
    try { $hash = (Get-FileHash -LiteralPath $Path -Algorithm SHA256 -ErrorAction Stop).Hash.Substring(0, 12) } catch { $hash = 'hash not readable' }
    '{0}, {1:yyyy-MM-dd HH:mm}, {2}' -f (Get-Item -LiteralPath $Path).VersionInfo.FileVersion, (Get-Item -LiteralPath $Path).LastWriteTime, $hash
}
# Runs a freeRGB program without a window; returns its output, or $null.
function Ask([string]$File, [string]$Arguments, [string]$Request, [int]$Seconds) {
    $info = New-Object Diagnostics.ProcessStartInfo $File, $Arguments
    $info.UseShellExecute = $false; $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true; $info.RedirectStandardInput = $true; $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = New-Object Text.UTF8Encoding $false
    $process = [Diagnostics.Process]::Start($info)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        $null = $process.StandardError.ReadToEndAsync()
        if ($Request) { $process.StandardInput.WriteLine($Request) }
        $process.StandardInput.Close()
        if ($output.Wait($Seconds * 1000)) { $output.Result } else { $null }
    } finally { if (-not $process.HasExited) { try { $process.Kill() } catch { } } }
}
function Call([string]$Method) {
    $text = Ask (Join-Path $app 'freergb.exe') "ctl $Method" '' 15
    if (-not $text) { throw "no answer to $Method" }
    $reply = $text | ConvertFrom-Json
    if ($reply.error) { throw "$Method`: $($reply.error.message)" }
    $reply.result
}

$admin = (New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$app = $null
foreach ($key in 'HKLM:', 'HKCU:') {
    $entry = Get-ItemProperty "$key\Software\Microsoft\Windows\CurrentVersion\Uninstall\{A635E27A-ADBF-4DC2-8BF4-4237EC0C96ED}_is1" -ErrorAction SilentlyContinue
    if (-not $app -and $entry) { $app = if ($entry.InstallLocation) { $entry.InstallLocation } else { $entry.'Inno Setup: App Path' } }
}
if (-not $app) { $app = Join-Path $env:ProgramFiles 'freeRGB' }
$app = $app.TrimEnd('\')
$protected = Join-Path $env:ProgramFiles 'freeRGB'
$broker = Join-Path $protected 'MainboardBroker'

Say 'freeRGB fan check 1 (only reads, changes nothing)'
Part 'Computer' {
    $board = Get-CimInstance Win32_BaseBoard; $bios = Get-CimInstance Win32_BIOS; $os = Get-CimInstance Win32_OperatingSystem
    Say "board: $($board.Manufacturer) $($board.Product), BIOS $($bios.SMBIOSBIOSVersion)"
    Say "windows: $($os.Version), up for $([int]((Get-Date) - $os.LastBootUpTime).TotalMinutes) min, elevated: $admin, PowerShell $($PSVersionTable.PSVersion)"
    $chassis = @(Get-CimInstance Win32_SystemEnclosure | ForEach-Object { $_.ChassisTypes })
    Say "chassis type: $($chassis -join ','), system type: $((Get-CimInstance Win32_ComputerSystem).PCSystemTypeEx)"
    foreach ($gpu in Get-CimInstance Win32_VideoController) { Say "graphics: $($gpu.Name), driver $($gpu.DriverVersion)" }
}
Part 'Programs' {
    Say "folder: $app"
    foreach ($file in 'freergbd.exe', 'freergb-gui.exe', 'freergb-mainboard.exe', 'freergb-mainboard-service.exe') { Say "$file`: $(Version (Join-Path $app $file))" }
    $all = Get-Process
    foreach ($p in $all | Where-Object { $_.Name -like 'freergb*' }) { $at = try { $p.StartTime.ToString('MM-dd HH:mm:ss') } catch { 'start not readable' }; Say "running: $($p.Name), session $($p.SessionId), $at" }
    if (-not ($all | Where-Object Name -eq 'freergbd')) { $verdict.Add('freergbd is not running') }
    $others = @($all | Where-Object { $_.Name -match 'iCUE|Corsair|HWiNFO|LibreHardware|OpenHardware|FanControl|SignalRgb|ArmouryCrate|AsusFan|AIDA|MSIAfterburner|OpenRGB|HWMonitor' } | ForEach-Object Name | Sort-Object -Unique)
    Say "other tools that read sensors: $(if ($others) { $others -join ', ' } else { 'none' })"
}
Part 'What Setup left behind' {
    foreach ($file in 'mainboard-provider.json', 'mainboard-install-result.json') {
        $path = Join-Path $app $file
        if (Test-Path -LiteralPath $path) { Say "$file`: $((Get-Content -LiteralPath $path -Raw) -replace '\s+', ' ')" } else { Say "$file`: missing" }
    }
    $path = Join-Path $app 'mainboard-provider.json'
    if (-not (Test-Path -LiteralPath $path)) { $verdict.Add('Setup did not finish motherboard support, so freergbd never asks for fans') }
    else {
        $library = Join-Path $app ((Get-Content -LiteralPath $path -Raw | ConvertFrom-Json).library)
        Say "library: $(Version (Join-Path $library 'LibreHardwareMonitorLib.dll'))"
    }
    $path = Join-Path $protected 'mainboard-maintenance-result.json'
    if (Test-Path -LiteralPath $path) { Say "service setup: $((Get-Content -LiteralPath $path -Raw) -replace '\s+', ' ')" }
}
Part 'Driver and service' {
    $driver = Get-CimInstance Win32_SystemDriver -Filter "Name='PawnIO'"
    if ($driver) {
        $file = $driver.PathName -replace '^\\\?\?\\', '' -replace '^\\SystemRoot', $env:SystemRoot
        Say "PawnIO: $($driver.State), start $($driver.StartMode), version $((Get-Item -LiteralPath $file -ErrorAction SilentlyContinue).VersionInfo.FileVersion)"
        if ($driver.State -ne 'Running') { $verdict.Add('the PawnIO driver is not running') }
    } else { Say 'PawnIO: not installed'; $verdict.Add('the PawnIO driver is not installed') }
    $service = Get-CimInstance Win32_Service -Filter "Name='freeRGBMainboard'"
    if ($service) {
        Say "freeRGBMainboard: $($service.State), start $($service.StartMode), exit code $($service.ExitCode)/$($service.ServiceSpecificExitCode)"
        if ($service.State -ne 'Running') { $verdict.Add('the motherboard service is not running') }
        $owner = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Services\freeRGBMainboard\Parameters' -ErrorAction SilentlyContinue).AllowedUserSid
        $same = if ($owner) { $owner -eq [Security.Principal.WindowsIdentity]::GetCurrent().User.Value } else { 'not readable' }
        Say "service set up for this Windows account: $same"
        if ($same -eq $false) { $verdict.Add('the motherboard service belongs to another Windows account') }
    } else { Say 'freeRGBMainboard: not installed'; $verdict.Add('the motherboard service is not installed') }
    foreach ($file in 'freergb-mainboard.exe', 'freergb-mainboard-service.exe', 'library\LibreHardwareMonitorLib.dll') { Say "protected $file`: $(Version (Join-Path $broker $file))" }
    foreach ($file in 'mainboard-start-pending.json', 'mainboard-start-blocked.json', 'mainboard-control-held.json') { Say "$file`: $(Test-Path -LiteralPath (Join-Path $protected $file))" }
    if (Test-Path -LiteralPath (Join-Path $protected 'mainboard-start-blocked.json')) { $verdict.Add('the start guard blocks access, because Windows went down right after an earlier start') }
}
$fromService = $null
Part 'What the service sees' {
    # Elevated, the helper would open the hardware itself if the service is missing.
    if ($admin) { Say 'skipped: open PowerShell without administrator rights for this part'; return }
    $helper = Join-Path $app 'freergb-mainboard.exe'
    if (-not (Test-Path -LiteralPath $helper)) { Say 'helper missing'; return }
    foreach ($try in 1..4) {
        $text = Ask $helper "--library `"$broker\library`"" 'snapshot' 15
        $reply = if ($text) { $text | ConvertFrom-Json } else { $null }
        # The service answers one program at a time; freergbd asks every second.
        if ($reply -and $reply.message -notmatch 'Win32Exception') { break }
        Start-Sleep -Milliseconds 700
    }
    if (-not $reply) { Say 'no answer'; $verdict.Add('the motherboard service does not answer'); return }
    Say "answer: $($reply.status): $($reply.message)"
    if ($reply.board) { Say "board as seen: $($reply.board.manufacturer) $($reply.board.product)" }
    if ($reply.status -ne 'ready') { $verdict.Add("the motherboard service reports '$($reply.status)': $($reply.message)"); return }
    $seen = @{}; $fans = 0; $controls = 0
    foreach ($hardware in $reply.hardware) {
        Say "$($hardware.name) [$($hardware.id)]: $(@($hardware.sensors).Count) values"
        if ($seen[$hardware.id]) { $verdict.Add("the service names the part $($hardware.id) twice, so freergbd rejects everything") }
        $seen[$hardware.id] = $true
        $ids = @{}
        foreach ($sensor in $hardware.sensors) {
            $value = $sensor.value
            $low = if ($sensor.kind -eq 'temperature') { -100 } else { 0 }
            $high = switch ($sensor.kind) { 'temperature' { 200 } 'fan' { 100000 } default { 100 } }
            $bad = $null -ne $value -and ($value -lt $low -or $value -gt $high)
            if ($ids[$sensor.id]) { $verdict.Add("the service names $($sensor.id) twice, so freergbd rejects everything") }
            $ids[$sensor.id] = $true
            if ($bad) { $verdict.Add("$($sensor.id) ($($sensor.name)) reports $value, so freergbd rejects everything") }
            if (-not $sensor.id -or -not $sensor.name) { $verdict.Add("a sensor of $($hardware.id) has no name, so freergbd rejects everything") }
            if ($sensor.kind -eq 'fan') { $fans++ } elseif ($sensor.kind -eq 'control') { $controls++ }
            if ($bad -or $sensor.kind -ne 'temperature') { Say "  $($sensor.kind) $($sensor.id) '$($sensor.name)' = $value, age $($sensor.age_ms) ms, controllable $($sensor.control_available) $($sensor.support.tier) software $($sensor.support.software_mode)" }
        }
    }
    Say "total: $fans fan speeds, $controls fan outputs"
    $script:fromService = $fans + $controls
    if ($fans + $controls -eq 0) { $verdict.Add('the service runs, but finds no fan on the chip') }
}
Part 'What freergbd passes to the window' {
    Say "version: $((Call 'daemon.version') | ConvertTo-Json -Compress)"
    $ready = 0
    foreach ($try in 1..6) {
        $board = @(Call 'cooling.providers.list') | Where-Object id -like 'mainboard*'
        if ($board.status -eq 'ready') { $ready++ }
        Say "motherboard: $($board.status), age $($board.age_ms) ms, $($board.reason) $($board.message)"
        if ($try -lt 6) { Start-Sleep -Seconds 2 }
    }
    $channels = @(Call 'cooling.channels.list' | ForEach-Object { $_ })
    foreach ($c in $channels) { Say "  $($c.kind) $($c.sensor_id) = $($c.reading.value), controllable $($c.control_available)" }
    Say "total: $($channels.Count) channels, ready $ready of 6 times"
    try { Say "hardware held back after a crash at start: $((Call 'diagnostics.get').hardware_held)" } catch { Say "diagnostics: $($_.Exception.Message)" }
    if ($board.status -eq 'disabled') { $verdict.Add('freergbd runs without motherboard support (started before Setup finished, or not told about it)') }
    elseif ($ready -lt 6) { $verdict.Add("freergbd had readings only $ready of 6 times: $($board.status), $($board.message)") }
    if ($ready -and $channels.Count) { $verdict.Add("freergbd passes on $($channels.Count) fan channels, so what is missing is missing in the window") }
}
Part 'Logs' {
    foreach ($path in (Join-Path $app 'setup.log'), (Join-Path $env:APPDATA 'freeRGB\start.log')) {
        if (-not (Test-Path -LiteralPath $path)) { Say "$(Split-Path $path -Leaf): missing"; continue }
        Say "$(Split-Path $path -Leaf):"
        Get-Content -LiteralPath $path -Encoding UTF8 -Tail 40 | ForEach-Object { Say "  $_" }
    }
    $events = @(Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = 'Service Control Manager'; StartTime = (Get-Date).AddDays(-3) } -ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'freeRGB|PawnIO' } | Select-Object -First 8)
    $events += @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = '.NET Runtime', 'Application Error', 'freeRGBMainboard'; StartTime = (Get-Date).AddDays(-3) } -ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'freergb' -or $_.ProviderName -eq 'freeRGBMainboard' } | Select-Object -First 8)
    foreach ($e in $events) { $text = $e.Message -replace '\s+', ' '; Say ("  {0:MM-dd HH:mm:ss} {1} {2}: {3}" -f $e.TimeCreated, $e.ProviderName, $e.Id, $text.Substring(0, [Math]::Min(300, $text.Length))) }
    if (-not $events) { Say '  Windows event log: nothing about freeRGB in three days' }
}
Part 'Result' { if ($verdict.Count) { $verdict | Select-Object -Unique | ForEach-Object { Say "- $_" } } else { Say '- nothing conspicuous found' } }
try { Set-Clipboard -Value ($lines -join "`r`n"); Write-Host "`n==> Copied to the clipboard. Paste it into the chat with Ctrl+V." -ForegroundColor Green }
catch { Write-Host "`n==> Please select and copy the text above." -ForegroundColor Yellow }
}
