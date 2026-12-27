# Destructive installation checks run only in a disposable Windows runner.
param([Parameter(Mandatory=$true)][string]$Kit)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_ACTIONS -ne 'true') {
    throw 'Use an empty GitHub-hosted Windows runner'
}
$Kit = (Resolve-Path -LiteralPath $Kit).Path
$registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift'
$profileRoot = Join-Path $env:LOCALAPPDATA 'VRAMShift'
$programs = [Environment]::GetFolderPath('Programs')
$link = Join-Path $programs 'VRAMShift Unified Memory.lnk'
$oldLinks = 'VRAMShift Unified Memory Preview.lnk','VRAMShift Preview.lnk' | ForEach-Object {Join-Path $programs $_}
function Test-NoPreviewLinks {
    foreach ($oldLink in $oldLinks) {
        if (Test-Path -LiteralPath $oldLink) { throw "Unexpected legacy shortcut $oldLink" }
    }
}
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
function Test-RemovedKit {
    Test-NoPreviewLinks
    foreach ($p in $registration,$link,$target,$helper) {
        if (Test-Path -LiteralPath $p) {throw "Setup left $p installed"}
    }
    if ((Get-FileHash -LiteralPath $catalog).Hash -ne $original) {throw 'Uninstaller changed the catalog'}
}
Test-NoPreviewLinks
& "$PSScriptRoot\activate.ps1" -Stage $Kit
try {
    Test-NoPreviewLinks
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
    & "$PSScriptRoot\activate.ps1" -Stage $Kit
    Test-NoPreviewLinks
} finally {
    Invoke-FixtureBinary "$Kit\Setup.exe" --remove
}
Test-RemovedKit
