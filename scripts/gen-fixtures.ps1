<#
.SYNOPSIS
    Generates reproducible fixture trees for Cajonera tests and benchmarks (Windows host).

.DESCRIPTION
    Creates the standard fixture sets under an explicitly passed target directory:
      empty/  small-N/  medium-N/  large-N/  deep/  mixed/  photos/

    Sizes are parameterized. The run is idempotent: a set whose parameters did not
    change since the last run is skipped, unless -Recreate is passed.

    Safety: the target must be an explicit path. It is refused when it is a drive
    root, the user profile, the Windows directory, Program Files/ProgramData, or a
    parent of any of those. Nothing is written outside the target directory.

.EXAMPLE
    .\scripts\gen-fixtures.ps1 -Target D:\fixtures\cajonera

.EXAMPLE
    .\scripts\gen-fixtures.ps1 -Target D:\fixtures\cajonera -Sets small,deep -SmallCount 10 -DeepLevels 5 -Recreate
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [string]$Target,

    [ValidateSet('empty', 'small', 'medium', 'large', 'deep', 'mixed', 'photos')]
    [string[]]$Sets = @('empty', 'small', 'medium', 'large', 'deep', 'mixed', 'photos'),

    [ValidateRange(0, 5000000)]
    [int]$SmallCount = 100,

    [ValidateRange(0, 5000000)]
    [int]$MediumCount = 10000,

    [ValidateRange(0, 5000000)]
    [int]$LargeCount = 100000,

    [ValidateRange(1, 500)]
    [int]$DeepLevels = 50,

    [ValidateRange(0, 10000)]
    [int]$PhotoCount = 200,

    [ValidateRange(0, 1024)]
    [int]$LargeFileMb = 10,

    [switch]$Recreate
)

$ErrorActionPreference = 'Stop'

# --------------------------------------------------------------------------
# helpers
# --------------------------------------------------------------------------

function Write-Note([string]$Text) {
    Write-Host ("  note: " + $Text) -ForegroundColor DarkYellow
}

function Get-NormalizedPath([string]$Path) {
    $full = [System.IO.Path]::GetFullPath($Path)
    if ($full.Length -gt 3) { $full = $full.TrimEnd('\', '/') }
    return $full
}

function Assert-SafeTarget([string]$Path) {
    $full = Get-NormalizedPath $Path
    $root = [System.IO.Path]::GetPathRoot($full)
    if ($root -and ($full.TrimEnd('\', '/') -eq $root.TrimEnd('\', '/'))) {
        throw "Refusing to use a drive root as fixture target: $full"
    }
    $protected = @()
    foreach ($candidate in @($env:USERPROFILE, $env:WINDIR, $env:ProgramData, ${env:ProgramFiles}, ${env:ProgramFiles(x86)})) {
        if ($candidate) { $protected += (Get-NormalizedPath $candidate) }
    }
    foreach ($p in $protected) {
        if ($full -ieq $p) {
            throw "Refusing to use a protected directory as fixture target: $full"
        }
        if ($p.StartsWith($full + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing fixture target $full because it contains protected directory $p"
        }
    }
    if ($env:WINDIR) {
        $windows = Get-NormalizedPath $env:WINDIR
        if ($full.StartsWith($windows + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing fixture target inside the Windows directory: $full"
        }
    }
    return $full
}

function Format-Count([long]$Count) {
    if (($Count -ge 1000) -and (($Count % 1000) -eq 0)) {
        $k = $Count / 1000
        if (($k -ge 1000) -and (($k % 1000) -eq 0)) { return ('{0}m' -f ($k / 1000)) }
        return ('{0}k' -f $k)
    }
    return [string]$Count
}

function New-FixtureFiles([string]$Dir, [int]$Count) {
    [void][System.IO.Directory]::CreateDirectory($Dir)
    for ($i = 0; $i -lt $Count; $i++) {
        $name = 'file-{0:D6}.dat' -f $i
        [System.IO.File]::WriteAllText([System.IO.Path]::Combine($Dir, $name), "fixture $name`n")
    }
    return $Count
}

function New-ZeroFile([string]$Path, [int]$Megabytes) {
    $chunk = [byte[]]::new(1MB)
    $stream = [System.IO.File]::Create($Path)
    try {
        for ($i = 0; $i -lt $Megabytes; $i++) { $stream.Write($chunk, 0, $chunk.Length) }
    }
    finally { $stream.Dispose() }
}

function New-DeepTree([string]$Dir, [int]$Levels) {
    [void][System.IO.Directory]::CreateDirectory($Dir)
    $path = $Dir
    for ($l = 1; $l -le $Levels; $l++) {
        $path = Join-Path $path ('level-{0:D2}' -f $l)
        [void][System.IO.Directory]::CreateDirectory($path)
        [System.IO.File]::WriteAllText((Join-Path $path 'level.txt'), "level $l`n")
    }
    [System.IO.File]::WriteAllText((Join-Path $path 'deepest.txt'), "bottom`n")
    return ($Levels + 1)
}

function New-Mixed([string]$Dir, [int]$LargeFileMb) {
    [void][System.IO.Directory]::CreateDirectory($Dir)
    $count = 0
    $names = @(
        'file with spaces.txt',
        'Ünïcødé-ñ.txt',
        '日本語-ファイル.txt',
        ('emoji-' + [char]::ConvertFromUtf32(0x1F600) + '.txt'),
        'plain.txt',
        '.hidden-file',
        '.env'
    )
    foreach ($name in $names) {
        [System.IO.File]::WriteAllText((Join-Path $Dir $name), "mixed fixture: $name`n")
        $count++
    }
    [void][System.IO.Directory]::CreateDirectory((Join-Path $Dir '.hidden-dir'))
    [System.IO.File]::WriteAllText((Join-Path $Dir '.hidden-dir\inside.txt'), "hidden dir`n")
    $count++
    [void][System.IO.Directory]::CreateDirectory((Join-Path $Dir 'dir with spaces'))
    [System.IO.File]::WriteAllText((Join-Path $Dir 'dir with spaces\inside.txt'), "spaces`n")
    $count++
    New-ZeroFile (Join-Path $Dir 'large-a.bin') $LargeFileMb
    $count++
    New-ZeroFile (Join-Path $Dir 'large-b.bin') $LargeFileMb
    $count++
    $readonly = Join-Path $Dir 'readonly.txt'
    [System.IO.File]::WriteAllText($readonly, "read-only`n")
    (Get-Item -LiteralPath $readonly).IsReadOnly = $true
    $count++
    try {
        New-Item -ItemType SymbolicLink -Path (Join-Path $Dir 'link-to-file.txt') -Target 'plain.txt' -ErrorAction Stop | Out-Null
        $count++
    }
    catch { Write-Note 'mixed: file symlinks skipped (needs Developer Mode or admin)' }
    try {
        New-Item -ItemType Junction -Path (Join-Path $Dir 'link-to-dir') -Target (Join-Path $Dir '.hidden-dir') -ErrorAction Stop | Out-Null
        $count++
    }
    catch { Write-Note 'mixed: directory junction skipped' }
    return $count
}

function New-Photos([string]$Dir, [int]$Count) {
    [void][System.IO.Directory]::CreateDirectory($Dir)
    $method = $null
    try {
        Add-Type -AssemblyName System.Drawing -ErrorAction Stop
        $probe = New-Object System.Drawing.Bitmap -ArgumentList @(2, 2)
        $probe.Dispose()
        $method = 'System.Drawing'
    }
    catch { $method = $null }

    if ($method) {
        for ($i = 0; $i -lt $Count; $i++) {
            $bmp = New-Object System.Drawing.Bitmap -ArgumentList @(64, 64)
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $color = [System.Drawing.Color]::FromArgb(255, (($i * 37) % 256), (($i * 91) % 256), (($i * 53) % 256))
                $g.Clear($color)
            }
            finally { $g.Dispose() }
            $name = 'photo-{0:D3}.png' -f $i
            try { $bmp.Save((Join-Path $Dir $name), [System.Drawing.Imaging.ImageFormat]::Png) }
            finally { $bmp.Dispose() }
        }
        return $Count
    }

    # Fallback: no image API available. Write minimal valid 1x1 PNGs plus a note.
    $png = [Convert]::FromBase64String('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==')
    for ($i = 0; $i -lt $Count; $i++) {
        $name = 'photo-{0:D3}.png' -f $i
        [System.IO.File]::WriteAllBytes((Join-Path $Dir $name), $png)
    }
    [System.IO.File]::WriteAllText((Join-Path $Dir 'NOTE.txt'), "No image generation tool was available; wrote $Count identical 1x1 PNG placeholders.`n")
    Write-Note 'photos: no image tool available; wrote identical 1x1 PNG placeholders'
    return $Count
}

function Remove-FixtureDir([string]$Dir) {
    if (-not (Test-Path -LiteralPath $Dir)) { return }
    try {
        Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction Stop
    }
    catch {
        Get-ChildItem -LiteralPath $Dir -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object {
            try {
                if ($_.Attributes -band [System.IO.FileAttributes]::ReadOnly) {
                    $_.Attributes = $_.Attributes -bxor [System.IO.FileAttributes]::ReadOnly
                }
            }
            catch { }
        }
        Remove-Item -LiteralPath $Dir -Recurse -Force
    }
}

# --------------------------------------------------------------------------
# main
# --------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($Target)) {
    throw 'Usage: gen-fixtures.ps1 -Target <fixture-root> [-Sets <names>] [-SmallCount N] [-MediumCount N] [-LargeCount N] [-DeepLevels N] [-PhotoCount N] [-LargeFileMb N] [-Recreate]'
}

$root = Assert-SafeTarget $Target
[void][System.IO.Directory]::CreateDirectory($root)

$manifestPath = Join-Path $root '.cajonera-fixtures.json'
$manifest = @{}
if (Test-Path -LiteralPath $manifestPath) {
    try {
        $stored = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
        foreach ($prop in $stored.PSObject.Properties) { $manifest[$prop.Name] = $prop.Value }
    }
    catch { Write-Note "ignoring unreadable manifest: $manifestPath" }
}

$specs = @{
    empty  = @{ Dir = 'empty'; Desc = 'empty' }
    small  = @{ Dir = ('small-' + (Format-Count $SmallCount)); Desc = "files=$SmallCount" }
    medium = @{ Dir = ('medium-' + (Format-Count $MediumCount)); Desc = "files=$MediumCount" }
    large  = @{ Dir = ('large-' + (Format-Count $LargeCount)); Desc = "files=$LargeCount" }
    deep   = @{ Dir = 'deep'; Desc = "levels=$DeepLevels" }
    mixed  = @{ Dir = 'mixed'; Desc = "largeMb=$LargeFileMb" }
    photos = @{ Dir = 'photos'; Desc = "photos=$PhotoCount" }
}

$results = New-Object System.Collections.Generic.List[object]

foreach ($set in $Sets) {
    $spec = $specs[$set]
    $dirName = $spec.Dir
    $dirPath = Join-Path $root $dirName
    $desc = $spec.Desc
    $current = $manifest[$set]

    $upToDate = $false
    if ((-not $Recreate) -and $current -and ($current.dir -eq $dirName) -and ($current.desc -eq $desc) -and (Test-Path -LiteralPath $dirPath -PathType Container)) {
        $upToDate = $true
    }

    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    if ($upToDate) {
        $status = 'skipped'
        $items = $current.items
    }
    else {
        if ($current -and $current.dir -and ($current.dir -match '^[A-Za-z0-9._-]+$')) {
            $oldPath = Join-Path $root $current.dir
            if (Test-Path -LiteralPath $oldPath) { Remove-FixtureDir $oldPath }
        }
        if (Test-Path -LiteralPath $dirPath) { Remove-FixtureDir $dirPath }

        Write-Host ("generating {0} ({1}) ..." -f $dirName, $desc)
        [void][System.IO.Directory]::CreateDirectory($dirPath)

        switch ($set) {
            'empty'  { $items = 0 }
            'small'  { $items = New-FixtureFiles $dirPath $SmallCount }
            'medium' { $items = New-FixtureFiles $dirPath $MediumCount }
            'large'  { $items = New-FixtureFiles $dirPath $LargeCount }
            'deep'   { $items = New-DeepTree $dirPath $DeepLevels }
            'mixed'  { $items = New-Mixed $dirPath $LargeFileMb }
            'photos' { $items = New-Photos $dirPath $PhotoCount }
        }

        $manifest[$set] = [pscustomobject]@{ dir = $dirName; desc = $desc; items = $items }
        $status = 'created'
    }
    $watch.Stop()

    $results.Add([pscustomobject]@{
        Set       = $set
        Directory = $dirName
        Items     = $items
        Status    = $status
        Seconds   = [math]::Round($watch.Elapsed.TotalSeconds, 2)
    })
}

$json = $manifest | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText($manifestPath, $json, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ''
Write-Host ("Fixture root: $root") -ForegroundColor Cyan
Write-Host ($results | Format-Table -AutoSize | Out-String).TrimEnd()
$total = ($results | Measure-Object -Property Seconds -Sum).Sum
Write-Host ("Done: {0} set(s), total {1:N2}s. Manifest: {2}" -f $results.Count, $total, $manifestPath) -ForegroundColor Green