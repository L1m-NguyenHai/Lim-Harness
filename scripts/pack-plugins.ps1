# Packs each folder in plugins/ into artifacts/plugins/<id>.zip, ready for
# "Import .zip..." in the app or `open-harness plugins install <zip>`.
param([string]$Output = (Join-Path $PSScriptRoot '..\artifacts\plugins'))

$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot '..\plugins'
New-Item -ItemType Directory -Force $Output | Out-Null
Get-ChildItem $source -Directory | ForEach-Object {
    if (-not (Test-Path (Join-Path $_.FullName 'plugin.json'))) { return }
    $zip = Join-Path $Output "$($_.Name).zip"
    if (Test-Path $zip) { Remove-Item $zip -Confirm:$false }
    # A single top-level folder named after the plugin; the installer accepts both layouts.
    Compress-Archive -Path $_.FullName -DestinationPath $zip
    Write-Output "Đã đóng gói $zip"
}
