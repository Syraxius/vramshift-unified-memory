# Destructive installation checks run only in a disposable Windows runner.
param([Parameter(Mandatory=$true)][string]$Kit)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_ACTIONS -ne 'true') {
    throw 'Use an empty GitHub-hosted Windows runner'
}
$Kit = (Resolve-Path -LiteralPath $Kit).Path
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift'
$profileRoot = Join-Path $env:LOCALAPPDATA 'VRAMShift'
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'VRAMShift Unified Memory Preview.lnk'
$catalog = Join-Path $profileRoot 'apps.v2.json'
$legacy = Join-Path $profileRoot 'apps.v1.json'
$target = Join-Path "$profileRoot\versions" (Get-FileHash -LiteralPath "$Kit\manifest.json").Hash.ToLowerInvariant().Substring(0,16)
$helper = Join-Path $profileRoot 'setup\Uninstall.exe'
$manifest = Get-Content -LiteralPath "$Kit\manifest.json" -Raw | ConvertFrom-Json
foreach ($p in $registration,"$env:LOCALAPPDATA\NVSwitchboard",$profileRoot,$link) {
    if (Test-Path -LiteralPath $p) {throw 'Expected a fresh Windows profile'}
}
function Invoke-FixtureBinary([string]$Exe, [string]$Option) {
    $process = Start-Process -FilePath $Exe -ArgumentList $Option -PassThru -WindowStyle Hidden
    if (!$process.WaitForExit(60000) -or $process.ExitCode) {throw "Failed to run $Exe $Option"}
}
function Test-InstallationRecord {
    $r = Get-ItemProperty -LiteralPath $registration
    if ($r.DisplayName -ne 'VRAMShift Unified Memory' -or $r.DisplayVersion -ne $manifest.version -or
        $r.InstallLocation -ne $target -or $r.UninstallString -ne ('"' + $helper + '" --uninstall') -or
        $r.QuietUninstallString -ne ('"' + $helper + '" --uninstall-quiet') -or
        (Get-FileHash -LiteralPath $helper).Hash -ne (Get-FileHash -LiteralPath "$Kit\Setup.exe").Hash -or
        !(Test-Path -LiteralPath $link)) {throw 'Incomplete Windows registration'}
}
function Test-RemovedKit {
    foreach ($p in $registration,$link,$target,$helper) {
        if (Test-Path -LiteralPath $p) {throw "Setup left $p installed"}
    }
    if ((Get-FileHash -LiteralPath $catalog).Hash -ne $original) {throw 'Uninstaller changed the catalog'}
}
Invoke-FixtureBinary "$Kit\Setup.exe" --install
try {
    Test-InstallationRecord
    $ctl = "$target\vramshiftctl.exe"
    $check = & $ctl check | ConvertFrom-Json
    if ($LASTEXITCODE -or !$check.result.passed -or $check.protocol -ne $manifest.protocol) {throw 'Invalid controller'}
    $state = & $ctl status | ConvertFrom-Json
    if ($LASTEXITCODE -or $state.result.rows.Count) {throw 'Unexpected applications'}
    @{Name='Test app'; File=$ctl; Folder=$target; Standalone='true'} | ConvertTo-Json -Compress | & $ctl add - --revision $state.result.revision
    if ($LASTEXITCODE -or (Test-Path -LiteralPath $legacy)) {throw 'Wrong catalog generation'}
    $original = (Get-FileHash -LiteralPath $catalog).Hash
    Invoke-FixtureBinary "$target\VRAMShift.exe" --check-controller
    Invoke-FixtureBinary $helper --uninstall-quiet
    Test-RemovedKit
    Invoke-FixtureBinary "$Kit\Setup.exe" --install
    Test-InstallationRecord
} finally {
    Invoke-FixtureBinary "$Kit\Setup.exe" --remove
}
Test-RemovedKit
