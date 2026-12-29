param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path $PSScriptRoot -Parent
Set-Location $RepoRoot
if (-not $SkipBuild) {
    Write-Host 'Building the release binary: cargo build --release --locked -p cajonera'
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & cargo build --release --locked -p cajonera } finally { $ErrorActionPreference = $previous }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$manifest = Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml') -Raw
$match = [regex]::Match($manifest, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([0-9A-Za-z.+-]+)"')
if (-not $match.Success) { throw 'Workspace version not found in Cargo.toml.' }
$binary = Join-Path $RepoRoot 'target\release\cajonera.exe'
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "Binary not found: $binary" }
$outDir = Join-Path $RepoRoot 'packaging\out'
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$artifact = Join-Path $outDir ("Cajonera-{0}-x64-portable.zip" -f $match.Groups[1].Value)
$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ([System.Guid]::NewGuid().ToString())
try {
    New-Item -ItemType Directory -Path $tempDir | Out-Null
    Copy-Item -LiteralPath $binary, (Join-Path $RepoRoot 'LICENSE') -Destination $tempDir
    [System.IO.File]::WriteAllText((Join-Path $tempDir 'portable.txt'), 'This file enables portable storage in the data/ directory next to cajonera.exe. Remove it to use %APPDATA% and %LOCALAPPDATA% instead.' + [Environment]::NewLine)
    Compress-Archive -Path (Join-Path $tempDir '*') -DestinationPath $artifact -Force
} finally {
    if (Test-Path -LiteralPath $tempDir) { Remove-Item -LiteralPath $tempDir -Recurse -Force }
}
$file = Get-Item -LiteralPath $artifact
Write-Host ("Portable archive: {0}`n  Length: {1}`n  SHA256: {2}" -f $file.FullName, $file.Length, (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash)
