#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$ohRepo = Split-Path -Parent $PSScriptRoot
$ohManifest = Join-Path $ohRepo 'crates/harness-cli/Cargo.toml'
$ohTarget = Join-Path $ohRepo 'crates/harness-cli/target'
$ohOutput = Join-Path $ohRepo 'artifacts/open-harness-cli'
$ohExe = Join-Path $ohTarget 'x86_64-pc-windows-msvc/release/open-harness.exe'
$ohZip = Join-Path $ohOutput 'open-harness-cli-0.1.0-windows-x64.zip'
Push-Location -LiteralPath $ohRepo
try {
    & cargo.exe build --locked --release --target x86_64-pc-windows-msvc --target-dir $ohTarget --manifest-path $ohManifest
    if ($LASTEXITCODE) { throw "CLI build failed ($LASTEXITCODE)." }
    New-Item -ItemType Directory -Path $ohOutput -Force | Out-Null
    $ohHelp = Join-Path $ohRepo 'docs/cli.md'
    Compress-Archive -LiteralPath $ohExe,$ohHelp -DestinationPath $ohZip -Force
    Get-Item -LiteralPath $ohZip | Select-Object FullName,Length
} finally {
    Pop-Location
}

