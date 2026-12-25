# Opens the installed app as the signed-in user and waits for its window.
# Setup runs as administrator. `explorer.exe <file>` is not reliable from there:
# an elevated Explorer hands over to a normal one and can drop the file name. So
# the running desktop is asked to open it, then Task Scheduler as a second way.
# Windows may check every new program before its first start, which took 28
# seconds on a real PC. So this waits as long as freeRGB is still starting.
# Exit codes: 0 window is open, 3 nothing started, 4 started without a window.
param(
    [Parameter(Mandatory=$true)][string]$InstallRoot,
    [ValidateSet('Open-FromDesktop','Open-FromTask')][string[]]$Ways = @('Open-FromDesktop','Open-FromTask')
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($InstallRoot).TrimEnd('\') + '\'
$launcher = Join-Path $root 'freergb-launcher.exe'
function Write-Step([string]$Text) { Write-Output "LOG:$Text" }
function Get-Installed([string[]]$Names) {
    @(Get-Process -Name $Names -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($root, [StringComparison]::OrdinalIgnoreCase) })
}
$windows = @('freergb-gui','freergb-gui-legacy')
$startSeconds = 30   # until the launcher runs
$windowSeconds = 180 # until the window is there, while a program is running
$goneSeconds = 5     # without any program: the start has failed
function Wait-Started([int]$Seconds) {
    $end = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $end) {
        if ((Get-Installed ($windows + 'freergb-launcher')).Count -gt 0) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return $false
}
function Open-FromDesktop {
    $handle = 0
    # 8 = SWC_DESKTOP, 1 = SWFO_NEEDDISPATCH: the desktop of the signed-in user.
    $desktop = (New-Object -ComObject Shell.Application).Windows().FindWindowSW(0, 0, 8, [ref]$handle, 1)
    if ($null -eq $desktop) { throw 'No desktop found.' }
    $desktop.Document.Application.ShellExecute($launcher, '', $root, 'open', 1)
}
function Open-FromTask {
    $session = (Get-Process -Id $PID).SessionId
    $shell = Get-CimInstance Win32_Process -Filter "Name='explorer.exe' AND SessionId=$session" | Select-Object -First 1
    if ($null -eq $shell) { throw 'Nobody is signed in.' }
    $sid = (Invoke-CimMethod -InputObject $shell -MethodName GetOwnerSid).Sid
    $name = 'freeRGB open ' + [guid]::NewGuid().ToString('N')
    $null = Register-ScheduledTask -TaskName $name `
        -Action (New-ScheduledTaskAction -Execute $launcher -WorkingDirectory $root) `
        -Principal (New-ScheduledTaskPrincipal -UserId $sid -LogonType Interactive -RunLevel Limited) `
        -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries)
    try { Start-ScheduledTask -TaskName $name; $null = Wait-Started $startSeconds }
    finally { Unregister-ScheduledTask -TaskName $name -Confirm:$false }
}
# The desktop would answer with a message box and wait for it to be closed.
if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) { Write-Step "missing: $launcher"; exit 3 }
$started = $false
foreach ($way in $Ways) {
    # The task has already been waited for.
    $seconds = if ($way -eq 'Open-FromTask') { 1 } else { $startSeconds }
    try { & $way; $started = Wait-Started $seconds } catch { Write-Step "${way}: $($_.Exception.Message)" }
    Write-Step "${way}: started=$started"
    if ($started) { break }
}
if (-not $started) { exit 3 }
$clock = [Diagnostics.Stopwatch]::StartNew()
$seen = 0
while ($clock.Elapsed.TotalSeconds -lt $windowSeconds) {
    $now = $clock.Elapsed.TotalSeconds
    $running = Get-Installed ($windows + 'freergb-launcher')
    if (@($running | Where-Object { $_.Name -in $windows -and $_.MainWindowHandle -ne 0 }).Count -gt 0) {
        Write-Step ('window is open after {0:0} seconds' -f $now)
        exit 0
    }
    if ($running.Count -gt 0) { $seen = $now }
    elseif ($now - $seen -gt $goneSeconds) { Write-Step ('the app ended without a window after {0:0} seconds' -f $now); exit 4 }
    Start-Sleep -Milliseconds 250
}
Write-Step "no window after $windowSeconds seconds"
exit 4
