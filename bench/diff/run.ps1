param(
    [string]$ExpectFile = "$PSScriptRoot\baseline.json",
    [string]$Binary = "$PSScriptRoot\..\..\target\release\wdconv.exe"
)

$ErrorActionPreference = "Stop"
Write-Host "Running M00 differential gate against: $ExpectFile"
python -u "$PSScriptRoot\runner.py" --binary "$Binary" --expect "$ExpectFile"
if ($LASTEXITCODE -ne 0) {
    Write-Error "M00 Differential Gate FAILED with exit code $LASTEXITCODE"
    exit $LASTEXITCODE
}
