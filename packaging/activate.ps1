# Activate a trusted, already tested portable kit. Use the same installer and
# Installed apps registration path as the public download. Do not import
# catalogs, stop applications or change automatic sharing behind the caller.
param([Parameter(Mandatory=$true)][string]$Stage, [switch]$VerifyOnly, [switch]$PreflightOnly)
$ErrorActionPreference = 'Stop'
$Stage = (Resolve-Path -LiteralPath $Stage).ProviderPath
$manifest = Get-Content -LiteralPath "$Stage\manifest.json" -Raw | ConvertFrom-Json
$hash = (Get-FileHash -LiteralPath "$Stage\manifest.json" -Algorithm SHA256).Hash
$base = Join-Path $env:LOCALAPPDATA 'NVSwitchboard'
if (!(Test-Path -LiteralPath $base -PathType Container)) { $base = Join-Path $env:LOCALAPPDATA 'VRAMShift' }
$target = Join-Path "$base\versions" $hash.Substring(0,16).ToLowerInvariant()
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift'
$helper = Join-Path $base 'setup\Uninstall.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'VRAMShift Unified Memory Preview.lnk'

function Test-ControllerKit([string]$Folder) {
    $check = & "$Folder\vramshiftctl.exe" check | ConvertFrom-Json
    if ($LASTEXITCODE -or !$check.result.passed -or $check.protocol -ne 2 -or
        $check.protocol -ne $manifest.protocol -or $check.result.manifest_sha256 -ne $hash) {
        throw 'Unexpected controller or kit identity'
    }
}
if (!$VerifyOnly) {
    Test-ControllerKit $Stage
    $auto = & "$Stage\vramshiftctl.exe" auto status | ConvertFrom-Json
    if ($LASTEXITCODE -or $null -eq $auto.result.apps -or $auto.result.apps.Count -or $auto.result.enabled -or $auto.result.login) {
        throw 'Finish active GPU work and turn off the previous registration before switching kits.'
    }
    $state = & "$Stage\vramshiftctl.exe" status | ConvertFrom-Json
    if ($LASTEXITCODE -or !$state.result -or $state.result.session -or $state.result.recovery -or
        (Get-Process -Name 'VRAMShift' -ErrorAction SilentlyContinue)) {
        throw 'Finish sessions and quit the tray before upgrading.'
    }
    if ($PreflightOnly) { return }
    $process = Start-Process -FilePath "$Stage\Setup.exe" -ArgumentList '--install' -WindowStyle Hidden -PassThru
    if (!$process.WaitForExit(60000) -or $process.ExitCode) { throw 'Setup did not confirm installation' }
}
$r = Get-ItemProperty -LiteralPath $registration
if ($r.DisplayName -ne 'VRAMShift Unified Memory' -or $r.DisplayVersion -ne $manifest.version -or
    $r.InstallLocation -ne $target -or $r.UninstallString -ne ('"' + $helper + '" --uninstall') -or
    $r.QuietUninstallString -ne ('"' + $helper + '" --uninstall-quiet') -or
    (Get-FileHash -LiteralPath $helper).Hash -ne (Get-FileHash -LiteralPath "$Stage\Setup.exe").Hash -or
    !(Test-Path -LiteralPath $shortcut) -or
    (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath -ne "$target\VRAMShift.exe") {
    throw 'Windows installation or uninstall registration is incomplete'
}
Test-ControllerKit $target
Write-Output $target
