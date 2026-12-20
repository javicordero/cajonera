param(
    [string]$Iscc = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'

# Repository root: this script lives in packaging\.
$RepoRoot = Split-Path $PSScriptRoot -Parent
Set-Location $RepoRoot

# Runs a native command without its stderr output (cargo, ISCC) aborting the
# script under ErrorActionPreference = 'Stop'. Leaves the code in
# NativeExitCode.
function Invoke-Native {
    param([scriptblock]$Command)
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Command
    } finally {
        $ErrorActionPreference = $previous
    }
    $script:NativeExitCode = $LASTEXITCODE
}

if (-not $SkipBuild) {
    Write-Host 'Building the release binary: cargo build --release --locked -p cajonera'
    Invoke-Native { cargo build --release --locked -p cajonera }
    if ($script:NativeExitCode -ne 0) {
        Write-Error "cargo build failed with code $script:NativeExitCode." -ErrorAction Continue
        exit $script:NativeExitCode
    }
}

# Locate ISCC.exe: explicit parameter, per-user install, shared installs,
# and finally PATH.
$isccPath = $null
if ($Iscc) {
    if (Test-Path -LiteralPath $Iscc -PathType Leaf) {
        $isccPath = (Resolve-Path -LiteralPath $Iscc).Path
    } else {
        Write-Error "The ISCC path does not exist: $Iscc" -ErrorAction Continue
        exit 1
    }
} else {
    $candidates = @()
    if ($env:LOCALAPPDATA) {
        $candidates += Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'
    }
    if (${env:ProgramFiles(x86)}) {
        $candidates += Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
    }
    if ($env:ProgramFiles) {
        $candidates += Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'
    }
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $isccPath = $candidate
            break
        }
    }
    if (-not $isccPath) {
        $command = Get-Command iscc -ErrorAction SilentlyContinue
        if ($command) {
            $isccPath = $command.Source
        }
    }
    if (-not $isccPath) {
        Write-Error 'ISCC.exe not found. Install Inno Setup 6 or pass -Iscc <path>.' -ErrorAction Continue
        exit 1
    }
}

Write-Host "Compiling the installer with ISCC: $isccPath"
Invoke-Native { & $isccPath 'packaging\cajonera.iss' }
if ($script:NativeExitCode -ne 0) {
    Write-Error "ISCC failed with code $script:NativeExitCode." -ErrorAction Continue
    exit $script:NativeExitCode
}

# Newest artifact produced in packaging\out\.
$outDir = Join-Path $RepoRoot 'packaging\out'
$artifact = $null
if (Test-Path -LiteralPath $outDir) {
    $artifact = Get-ChildItem -LiteralPath $outDir -Filter '*.exe' -File |
        Sort-Object LastWriteTime -Descending |
        Select-Object -First 1
}
if (-not $artifact) {
    Write-Error "ISCC succeeded but there is no .exe in $outDir." -ErrorAction Continue
    exit 1
}

$hash = (Get-FileHash -LiteralPath $artifact.FullName -Algorithm SHA256).Hash
Write-Host ''
Write-Host 'Installer built:'
Write-Host ("  FullName: {0}" -f $artifact.FullName)
Write-Host ("  Length:   {0}" -f $artifact.Length)
Write-Host ("  SHA256:   {0}" -f $hash)
exit 0
