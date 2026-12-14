# Builds the release browser binary and stages a distributable zip
# (ADR-0059, P7-6). An MSI is produced only when WiX is present.
param([string]$OutDir = "dist")

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --release -p rustium-test-browser
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$stage = Join-Path $OutDir "staging"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "target\release\rustium-test-browser.exe" $stage\
Copy-Item "LICENSE-MIT" $stage\
Copy-Item "LICENSE-APACHE" $stage\

$versionLine = Get-Content Cargo.toml | Select-String '^version = "([^"]+)"' | Select-Object -First 1
$version = $versionLine.Matches.Groups[1].Value
if (-not $version) { $version = "0.1.0" }

$zip = Join-Path $OutDir "rustium-$version-windows-x64.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path "$stage\*" -DestinationPath $zip
Write-Host "created $zip"

if (Get-Command wix -ErrorAction SilentlyContinue) {
    Write-Host "WiX detected: MSI packaging is a follow-up; zip is the pre-alpha artifact"
} else {
    Write-Host "WiX not found: skipping MSI (zip only)"
}
