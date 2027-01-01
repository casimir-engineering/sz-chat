param(
    [Parameter(Mandatory)][string] $BuildDirectory,
    [Parameter(Mandatory)][string] $Scratch,
    [Parameter(Mandatory)]
    [ValidateSet('radio-seam-fake', 'radio-pair-fake', 'radio-native-sdk', 'radio-native-link')]
    [string] $Target
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_OS -ne 'Windows') { return 'LAUNCH' }

function Get-FixtureDiagnostic([string[]] $Files) {
    $kind = 'NO_CODE'
    $seen = $false
    $codePattern = '(?i)\b(?:fatal\s+)?error\s+(?<code>C[1-9][0-9]{3}|D[89][0-9]{3}|LNK[1-4][0-9]{3})\s*:'
    $linePattern = '^(?:.*[\\/])?(?<name>[A-Za-z-]+\.(?:cpp|h))\((?<line>[1-9][0-9]{0,2})(?:,[1-9][0-9]{0,2})?\)\s*:\s*(?:fatal\s+)?error\s'
    $labels = @{
        'WinRtCentral.cpp' = 'NATIVE'
        'WinRtCentral.h' = 'NATIVE_H'
        'WinBitchatRadio.cpp' = 'SEAM'
        'WinBitchatRadio.h' = 'SEAM_H'
        'CentralPair.h' = 'PAIR_H'
        'ChatBitchat.h' = 'CONTRACT'
        'fake.cpp' = 'FAKE'
        'fake-pair.cpp' = 'PAIR_TEST'
        'native-link.cpp' = 'LINK_TEST'
    }
    foreach ($file in $Files) {
        foreach ($row in [IO.File]::ReadLines($file)) {
            if ($row.Trim()) { $seen = $true }
            $code = [regex]::Match($row, $codePattern)
            if ($code.Success) {
                $identifier = $code.Groups['code'].Value.ToUpperInvariant()
                $at = [regex]::Match($row, $linePattern, [Text.RegularExpressions.RegexOptions]::IgnoreCase)
                $name = $at.Groups['name'].Value
                if ($at.Success -and $labels.ContainsKey($name)) {
                    return "$identifier $($labels[$name]) $($at.Groups['line'].Value)"
                }
                return $identifier
            }
            if ($row -cmatch '^ninja: error: unknown target\b') { $kind = 'NINJA_TARGET' }
            elseif ($kind -eq 'NO_CODE' -and $row -cmatch '^ninja: (?:error:|build stopped:)') { $kind = 'NINJA' }
            elseif ($kind -eq 'NO_CODE' -and $row -cmatch '^CMake Error\b') { $kind = 'CMAKE' }
        }
    }
    if (!$seen) { return 'EMPTY' }
    return $kind
}

$phase = 'LAUNCH'
$stdout = Join-Path $Scratch "$Target.stdout"
$stderr = Join-Path $Scratch "$Target.stderr"
$outFile = $null
$errFile = $null
$process = $null
try {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = (Get-Command cmake.exe -ErrorAction Stop).Source
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in @('--build', $BuildDirectory, '--target', $Target, '--parallel', '2', '--verbose')) {
        $start.ArgumentList.Add($argument)
    }
    $outFile = [IO.File]::Open($stdout, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    $errFile = [IO.File]::Open($stderr, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    $process = [Diagnostics.Process]::Start($start)
    if ($null -eq $process) { return 'LAUNCH' }
    $phase = 'CAPTURE'
    $outTask = $process.StandardOutput.BaseStream.CopyToAsync($outFile)
    $errTask = $process.StandardError.BaseStream.CopyToAsync($errFile)
    if (!$process.WaitForExit(360000)) { return 'TIMEOUT' }
    $outTask.GetAwaiter().GetResult() | Out-Null
    $errTask.GetAwaiter().GetResult() | Out-Null
    $status = $process.ExitCode
} catch {
    return $phase
} finally {
    if ($process) {
        try {
            if (!$process.HasExited) {
                $process.Kill($true)
                $process.WaitForExit()
            }
        } catch {}
        $process.Dispose()
    }
    if ($outFile) { $outFile.Dispose() }
    if ($errFile) { $errFile.Dispose() }
}

if ($status -eq 0) { return 'OK' }
try {
    return Get-FixtureDiagnostic -Files @($stdout, $stderr)
} catch {
    return 'CAPTURE'
}
