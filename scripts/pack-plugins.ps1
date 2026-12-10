# Packs each folder in plugins/ into artifacts/plugins/<id>.zip with `open-harness plugins pack`,
# which checks the plugin the same way installing does (manifest, size, module loads, exports).
# The zips are ready for "Import .zip..." in the app or `open-harness plugins install <zip>`.
param(
    [string]$Output = (Join-Path $PSScriptRoot '..rtifacts\plugins'),
    # An open-harness.exe to use; by default the one on PATH, else `cargo run`.
    [string]$Exe = ''
)

$ErrorActionPreference = 'Stop'
$repo = Join-Path $PSScriptRoot '..'
$source = Join-Path $repo 'plugins'
if (-not $Exe) {
    $found = Get-Command open-harness -ErrorAction SilentlyContinue
    if ($found) { $Exe = $found.Source }
}
function Invoke-Pack([string]$Dir, [string]$Zip) {
    if ($Exe) {
        & $Exe plugins pack $Dir -o $Zip
    } else {
        cargo run --quiet --manifest-path (Join-Path $repo 'crates\harness-cli\Cargo.toml') -- plugins pack $Dir -o $Zip
    }
    if ($LASTEXITCODE -ne 0) { throw "Không đóng gói được $Dir" }
}

New-Item -ItemType Directory -Force $Output | Out-Null
Get-ChildItem $source -Directory | ForEach-Object {
    if (-not (Test-Path (Join-Path $_.FullName 'plugin.json'))) { return }
    $zip = Join-Path $Output "$($_.Name).zip"
    if (Test-Path $zip) { Remove-Item $zip -Confirm:$false }
    Invoke-Pack $_.FullName $zip
}
