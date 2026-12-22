# Builds the self-written freeRGB setup (crates/freergb-installer): the
# payload is staged into a folder and attached to freergb-setup.exe.
param([string]$BinDir = "$PSScriptRoot/../../target/release", [string]$OutputDir = "$PSScriptRoot/../../target/dist")
$ErrorActionPreference = 'Stop'
$workspace = [IO.Path]::GetFullPath("$PSScriptRoot/../..")
$metadata = cargo metadata --manifest-path "$workspace/Cargo.toml" --format-version 1 --no-deps --locked | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$version = ($metadata.packages | Where-Object { $_.name -eq 'freergb-gui' }).version
if ($env:GITHUB_REF_TYPE -eq 'tag' -and $env:GITHUB_REF_NAME -ne "v$version") { throw 'Release tag must match the Cargo workspace version.' }
$outputPath = [System.IO.Path]::GetFullPath($OutputDir)
New-Item -ItemType Directory -Path $outputPath -Force | Out-Null
if (Get-ChildItem -LiteralPath $outputPath -Force) { throw 'Installer output directory must be empty; use a new OutputDir to avoid uploading stale artifacts.' }
$binPath = (Resolve-Path -LiteralPath $BinDir).Path
& "$PSScriptRoot/../../scripts/build-mainboard-helper.ps1" -OutputDirectory $binPath -Mode Production
& "$PSScriptRoot/../../scripts/build-keyboard-helper.ps1" -OutputDirectory $binPath
Import-Module "$PSScriptRoot/mainboard-prerequisites.psm1" -Force
$packages = Read-MainboardPackages "$PSScriptRoot/mainboard-packages.json"
$lhmPin = Get-LhmPin $packages
# Bundle the verified LHM runtime and its notices (MPL-2.0); PawnIO stays a
# verified download at install time (no stated redistribution permission).
$bundle = [System.IO.Path]::GetFullPath("$PSScriptRoot/../../target/installer-bundle")
if (Test-Path -LiteralPath $bundle) { Remove-Item -LiteralPath $bundle -Recurse -Force }
$null = Get-VerifiedPackage $packages.packages.lhm $bundle
foreach ($notice in $packages.notices) { $null = Get-VerifiedPackage $notice $bundle }
$setup = Join-Path $binPath 'freergb-setup.exe'
if (-not (Test-Path -LiteralPath $setup)) { throw 'freergb-setup.exe missing; build the workspace in release mode first.' }
$stage = [System.IO.Path]::GetFullPath("$PSScriptRoot/../../target/installer-stage")
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path "$stage/licenses", "$stage/prerequisites" -Force | Out-Null
foreach ($file in @('freergb-launcher.exe','freergb-gui.exe','freergb-gui-legacy.exe','freergb-tray.exe','freergbd.exe','freergb-mainboard.exe','freergb-keyboard-input.exe','freergb-mainboard-service.exe','freergb.exe')) {
    Copy-Item -LiteralPath (Join-Path $binPath $file) -Destination $stage
}
foreach ($file in @('install-mainboard.ps1','remove-mainboard.ps1','prepare-mainboard.ps1','mainboard-prerequisites.psm1','mainboard-packages.json','stop-installed-tray.ps1')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $stage
}
$root = [System.IO.Path]::GetFullPath("$PSScriptRoot/../..")
Copy-Item -LiteralPath "$root/LICENSE-MIT", "$root/LICENSE-APACHE" -Destination $stage
Copy-Item -LiteralPath "$root/NOTICE", "$root/THIRD_PARTY_NOTICES.md", "$root/SOURCE_OFFER.md", "$root/vendor/glib/FREERGB_BACKPORT.md" -Destination "$stage/licenses"
Copy-Item -LiteralPath "$root/vendor/glib/LICENSE" -Destination "$stage/licenses/glib-LICENSE.txt"
Copy-Item -Path "$bundle/*" -Destination "$stage/prerequisites" -Recurse
$installer = Join-Path $outputPath "freeRGB-$version-windows-x86_64-setup.exe"
& $setup --pack $stage $installer | Out-Host
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $installer)) { throw 'Installer packing failed' }
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash.ToLowerInvariant()
[System.IO.File]::WriteAllText("$installer.sha256", "$hash  $([System.IO.Path]::GetFileName($installer))`n")
$payload = [ordered]@{}
foreach ($file in @('freergb.exe','freergbd.exe','freergb-launcher.exe','freergb-gui.exe','freergb-gui-legacy.exe','freergb-tray.exe','freergb-mainboard.exe','freergb-mainboard-service.exe','freergb-keyboard-input.exe')) {
    $payload[$file] = (Get-FileHash -LiteralPath (Join-Path $binPath $file) -Algorithm SHA256).Hash.ToLowerInvariant()
}
$commit = (& git -C $workspace rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot determine build commit.' }
$changes = @(& git -C $workspace status --porcelain --untracked-files=normal)
if ($LASTEXITCODE -ne 0) { throw 'Cannot determine source state.' }
$dirty = $changes.Count -ne 0
$manifest = [ordered]@{version=$version;commit=$commit;source_dirty=$dirty;
    rustc=(& rustc --version);node=(& node --version);
    setup_stub_sha256=(Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant();
    authenticode=(Get-AuthenticodeSignature -LiteralPath $installer).Status.ToString();
    installer=@{file=[IO.Path]::GetFileName($installer);size=(Get-Item -LiteralPath $installer).Length;sha256=$hash};payload=$payload}
[IO.File]::WriteAllText((Join-Path $outputPath "freeRGB-$version-windows-x86_64-build.json"),($manifest | ConvertTo-Json -Depth 5) + "`n")
Write-Output $installer
