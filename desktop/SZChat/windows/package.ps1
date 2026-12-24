# Makes the installer from a finished build: package.ps1 <build folder> <build> <version> <output folder>
param([string]$Built, [string]$Build, [string]$Version, [string]$Output)
$ErrorActionPreference = 'Stop'
$files = Join-Path $Built 'package'
if (Test-Path $files) { Remove-Item $files -Recurse -Force }
New-Item -ItemType Directory -Force $files, $Output | Out-Null
Copy-Item (Join-Path $Built 'SZ Chat.exe'), (Join-Path $Built 'szchat-helper.exe') $files
windeployqt --release --no-translations --no-system-d3d-compiler --no-system-dxc-compiler --no-opengl-sw --no-compiler-runtime `
    --skip-plugin-types generic,networkinformation (Join-Path $files 'SZ Chat.exe')
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$runtime = Get-ChildItem (Join-Path $env:VCToolsRedistDir 'x64') -Directory -Filter 'Microsoft.VC*.CRT' | Select-Object -First 1
Copy-Item (Join-Path $runtime.FullName '*.dll') $files
Copy-Item (Join-Path $PSScriptRoot '..\..\LICENSE'), (Join-Path $PSScriptRoot '..\..\LEGAL') $files
foreach ($needed in 'platforms\qwindows.dll', 'tls\qschannelbackend.dll', 'imageformats\qjpeg.dll', 'imageformats\qwebp.dll',
    'iconengines\qsvgicon.dll', 'vcruntime140_1.dll') {
    if (-not (Test-Path (Join-Path $files $needed))) { Write-Error "Missing from the package: $needed" }
}
$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
& $iscc /Qp "/DBuild=$Build" "/DVersion=$Version" "/DSource=$files" "/DOutput=$Output" (Join-Path $PSScriptRoot 'setup.iss')
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Get-FileHash (Join-Path $Output 'SZChat-windows-x64.exe') -Algorithm SHA256 | Format-List
