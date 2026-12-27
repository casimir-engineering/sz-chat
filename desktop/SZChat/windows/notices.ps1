# Collects the license texts of what this machine puts into the installer, as they lie here. Nothing is fetched for it.
# notices.ps1 <build folder> <output>
param([string]$Build, [string]$Output)
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force $Output | Out-Null
$found = [System.Collections.Generic.List[string]]::new()
function Take([string]$what, [string]$from, [string[]]$patterns, [switch]$deep) {
    $files = if ($from -and (Test-Path $from)) {
        Get-ChildItem $from -File -Recurse:$deep -ErrorAction SilentlyContinue | Where-Object { $name = $_.Name; $patterns | Where-Object { $name -like $_ } }
    }
    if (-not $files) { $found.Add("$what`tNOTHING FOUND`t$from"); return }
    foreach ($file in $files) {
        $to = Join-Path $Output (Join-Path $what $file.FullName.Substring((Get-Item $from).FullName.TrimEnd('\').Length + 1))
        New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
        Copy-Item $file.FullName $to
        $found.Add("$what`t$($file.Length)`t$($file.FullName)")
    }
}
$words = 'LICEN*', '*license*', 'COPYING*', 'NOTICE*', '*attribution*'
$qt = $env:QT_ROOT_DIR
Take 'qt-records' (Join-Path "$qt" 'sbom') @('*.spdx', '*.json')
Take 'qt-files' $qt $words -deep
Take 'qt-above' (Join-Path "$qt" '..\..\Licenses') @('*') -deep
Take 'zxing' (Join-Path $Build '_deps\zxing-src') $words
Get-ChildItem (Join-Path $Build '_deps') -Directory -Filter '*-src' -ErrorAction SilentlyContinue | ForEach-Object { $found.Add("fetched`t-`t$($_.FullName)") }
$studio = (Get-Item (Join-Path $env:VCToolsRedistDir '..\..\..\..')).FullName
Take 'visual-cpp' (Join-Path $studio 'Licenses') @('*') -deep
Take 'visual-cpp-beside' $env:VCToolsRedistDir @('*license*', '*eula*', '*.rtf', '*.txt') -deep
$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
Take 'inno-setup' (Split-Path $iscc) @('*license*')
$found | Set-Content -Encoding utf8 (Join-Path $Output 'LIST.txt')
$found
