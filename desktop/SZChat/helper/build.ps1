# Builds the helper for Windows: build.ps1 <output folder> <local only: ON or OFF> <build> <version>
param([string]$Output, [string]$LocalOnly, [string]$Build, [string]$Version, [string]$Bitchat = "OFF")
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')
# Git for Windows may have changed the line ends. The helper then starts, but has no Friends ID to give.
$words = [IO.File]::ReadAllBytes((Resolve-Path '..\stack\apps\pdf\portable\friends\service\identity\wordlist\friends-id-words-v1.txt'))
if ($words -contains 13) { Write-Error 'Check out the sources with "git config core.autocrlf false".' }
$mode = 'online'
$features = @()
if ($LocalOnly -in 'ON', '1', 'TRUE') { $mode = 'local-only'; $features = @('--no-default-features') }
if ($Bitchat -in 'ON', '1', 'TRUE') { $features += @('--features', 'bitchat-windows-host') }
$env:CARGO_TARGET_DIR = "$Output-helper"
$env:SZFRIENDS_HELPER_BUILD = $Build
$env:SZFRIENDS_HELPER_VERSION = $Version
cargo build --locked --release --manifest-path SZChat/helper/Cargo.toml `
    --config ../stack/apps/pdf/portable/friends/core-rs/.cargo/config.toml @features
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$binary = Join-Path $env:CARGO_TARGET_DIR 'release\szchat-helper.exe'
$found = (& $binary --version | Out-String).Trim()
if ($found -ne "szchat-helper $Version $mode") { Write-Error "Unexpected helper: $found" }
Copy-Item $binary (Join-Path $Output 'szchat-helper.exe') -Force
