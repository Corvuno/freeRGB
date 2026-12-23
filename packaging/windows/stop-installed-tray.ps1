param([Parameter(Mandatory=$true)][string]$InstallRoot)
$ErrorActionPreference = 'Stop'
# Open windows keep the program files in use, so they end together with the tray.
foreach ($name in @('freergb-tray','freergb-gui','freergb-gui-legacy')) {
    $expected = [IO.Path]::GetFullPath((Join-Path $InstallRoot "$name.exe"))
    foreach ($process in @(Get-Process -Name $name -ErrorAction SilentlyContinue)) {
        try {
            # Capture the handle before inspecting the path, so Kill targets this
            # process object rather than a recycled numeric process ID.
            $null = $process.Handle
            if ($process.HasExited) { continue }
            if ($process.Path -and [string]::Equals([IO.Path]::GetFullPath($process.Path), $expected, [StringComparison]::OrdinalIgnoreCase)) {
                $process.Kill()
                if (-not $process.WaitForExit(5000)) { throw "Installed $name did not stop." }
            }
        } finally { $process.Dispose() }
    }
}
