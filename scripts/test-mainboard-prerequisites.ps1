param([switch]$VerifyDownloads)
$ErrorActionPreference = 'Stop'
Import-Module "$PSScriptRoot/../packaging/windows/mainboard-prerequisites.psm1" -Force
function Require($Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
$manifest = Read-MainboardPackages "$PSScriptRoot/../packaging/windows/mainboard-packages.json"
foreach ($net in @(0,461808,528040,534296)) {
    foreach ($pawn in @($false,$true)) {
        $plan = Get-MainboardPlan $net $pawn
        Require ($plan.InstallDotNet -eq ($net -lt 528040)) 'Framework detection boundary failed.'
        Require ($plan.InstallPawnIO -eq (-not $pawn)) 'Existing driver must not be reinstalled by default.'
        Require $plan.InstallLibrary 'Runtime deployment must be planned.'
    }
}
foreach ($type in @(8,9,10,11,14,30,31,32)) { Require (Test-PortableChassis @($type) 1) "Portable chassis $type admitted." }
Require ((Test-PortableChassis @(3) 2) -and (Test-PortableChassis @(3) 8)) 'Mobile platform role admitted.'
Require ((Test-PortableChassis @() 0) -and (Test-PortableChassis @(2) 0)) 'Unknown computer admitted.'
Require (-not (Test-PortableChassis @(3) 1) -and -not (Test-PortableChassis @() 1) -and -not (Test-PortableChassis @(7) 0)) 'Desktop refused.'
$null = Test-PortableComputer
$root = [IO.Path]::GetFullPath("$PSScriptRoot/../target/prerequisite-tests")
New-Item -ItemType Directory -Path $root -Force | Out-Null
$bootstrap = (Resolve-Path "$PSScriptRoot/../packaging/windows/install-mainboard.ps1").Path
$powershell = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
$gate = Start-Process -FilePath $powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',('"{0}"' -f $bootstrap),'-InstallRoot',('"{0}"' -f $root)) -WindowStyle Hidden -Wait -PassThru -RedirectStandardError (Join-Path $root 'consent-gate-error.log') -RedirectStandardOutput (Join-Path $root 'consent-gate-output.log')
Require ($gate.ExitCode -ne 0) 'Bootstrap must reject missing installation consent.'
Require (-not (Test-Path (Join-Path $root 'mainboard-provider.json'))) 'Missing consent must not create activation state.'
$removal = (Resolve-Path "$PSScriptRoot/../packaging/windows/remove-mainboard.ps1").Path
$gate = Start-Process -FilePath $powershell -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',('"{0}"' -f $removal),'-InstallRoot',('"{0}"' -f $root)) -WindowStyle Hidden -Wait -PassThru -RedirectStandardError (Join-Path $root 'removal-consent-error.log') -RedirectStandardOutput (Join-Path $root 'removal-consent-output.log')
Require ($gate.ExitCode -ne 0) 'Removal must reject missing consent before inspecting or changing services.'
$fake = Join-Path $root 'fake.exe'
[IO.File]::WriteAllText($fake,'Not an executable; must never be launched.')
$package = [pscustomobject]@{file='fake.exe';size=(Get-Item $fake).Length;sha256=(Get-FileHash $fake).Hash.ToLowerInvariant();signer='Microsoft Corporation';url='https://github.com/unused'}
Require (Test-PackageHash $fake $package) 'Known test hash rejected.'
$rejected = $false
try { $null = Get-VerifiedPackage $package $root } catch { $rejected = $_.Exception.Message -like '*Signature*' }
Require $rejected 'Unsigned payload must be rejected even when its content hash matches.'
[IO.File]::AppendAllText($fake,'changed')
Require (-not (Test-PackageHash $fake $package)) 'Tampered content accepted.'
$invalid = Get-Content "$PSScriptRoot/../packaging/windows/mainboard-packages.json" -Raw | ConvertFrom-Json
$invalid.packages.lhm.url='http://github.com/insecure'
$invalidPath=Join-Path $root 'invalid.json'; $invalid | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $invalidPath
$rejected=$false;try {$null=Read-MainboardPackages $invalidPath} catch {$rejected=$true}
Require $rejected 'Insecure download manifest accepted.'
$pin = Get-LhmPin $manifest
Require ($pin.Version -eq $manifest.packages.lhm.version -and $pin.Assembly -eq "$($pin.Version).0" -and $pin.Backend -eq ('lhm_' + ($pin.Version -replace '\.','_')) -and $pin.LibraryDirectory -eq "providers/lhm-$($pin.Version)") 'LHM pin is not derived from the manifest.'
$pinSource = Get-Content -LiteralPath (Write-LhmPinSource $manifest (Join-Path $root 'LhmPin.g.cs')) -Raw
Require ($pinSource.Contains("Version = `"$($pin.Version)`"") -and $pinSource.Contains("Backend = `"$($pin.Backend)`"")) 'Generated C# pin differs from the manifest.'
$mismatch = Get-Content "$PSScriptRoot/../packaging/windows/mainboard-packages.json" -Raw | ConvertFrom-Json
$mismatch.notices[0].url = $mismatch.notices[0].url -replace '/v[0-9.]+/','/v0.0.1/'
$mismatchPath=Join-Path $root 'mismatch.json'; $mismatch | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $mismatchPath
$rejected=$false;try {$null=Read-MainboardPackages $mismatchPath} catch {$rejected=$true}
Require $rejected 'LHM notice from another release accepted.'
Write-Output 'PASS: consent gate, prerequisite plans, pinned manifest and single LHM pin, tamper and unsigned-payload rejection. No system changes.'
if ($VerifyDownloads) {
    $cache=Join-Path $root 'downloads'
    foreach ($entry in @($manifest.packages.lhm,$manifest.packages.pawnio,$manifest.packages.dotnet) + @($manifest.notices)) {
        $null=Get-VerifiedPackage $entry $cache
    }
    $runtime=Join-Path $root 'runtime'
    Install-LhmRuntime (Join-Path $cache $manifest.packages.lhm.file) $runtime $manifest $cache
    Require (Test-Path (Join-Path $runtime 'LibreHardwareMonitorLib.dll')) 'Runtime was not staged.'
    Require (-not (Test-Path (Join-Path $runtime 'LibreHardwareMonitor.exe'))) 'Reference GUI must not be installed.'
    Require (Test-Path (Join-Path $runtime 'PawnIO.Modules-LGPL-2.1.txt')) 'Embedded module license missing.'
    Require (Test-Path (Join-Path $runtime 'SOURCES.txt')) 'Source provenance missing.'
    Write-Output 'PASS: official downloads, hashes, signatures, runtime staging and notices. No installers executed; no driver loaded.'
}
