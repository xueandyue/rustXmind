param([string]$OutputPath = '')

$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$manifest = Join-Path $root 'Cargo.toml'
$cargoText = Get-Content -LiteralPath $manifest -Raw
$versionMatch = [regex]::Match($cargoText, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $versionMatch.Success) { throw 'Cargo.toml has no project version.' }
$version = $versionMatch.Groups[1].Value

$installerName = "RustXmind-$version-Setup-x64.exe"
$checksumName = "$installerName.sha256"
$parent = Split-Path -Parent $root
$installer = Join-Path $parent $installerName
$checksum = Join-Path $parent $checksumName
$requiredFiles = @(
    (Join-Path $root 'dist\rust-xmind.exe')
    $installer
    $checksum
)
foreach ($file in $requiredFiles) {
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
        throw ('Missing package file: ' + $file + '. Run scripts/build_installer.ps1 first.')
    }
}

if (-not $OutputPath) {
    $OutputPath = Join-Path $parent "RustXmind-$version-windows-x64.zip"
}
$OutputPath = [System.IO.Path]::GetFullPath($OutputPath)
$rootPrefix = $root.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if ($OutputPath.StartsWith($rootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'ZIP output cannot be inside the project directory.'
}
if ($requiredFiles -contains $OutputPath) {
    throw 'ZIP output cannot overwrite a package input.'
}

$outputDirectory = Split-Path -Parent $OutputPath
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$excludedPaths = @(
    'docs/verify-files.local.tsv'
    'docs/真实文件测试.tsv'
    'docs/界面预览.local.png'
)
$archiveStream = $null
$archive = $null
try {
    $archiveStream = [System.IO.File]::Open($OutputPath, 'Create', 'ReadWrite', 'None')
    $archive = New-Object System.IO.Compression.ZipArchive(
        $archiveStream,
        [System.IO.Compression.ZipArchiveMode]::Create,
        $false
    )

    foreach ($name in @('Cargo.toml', 'Cargo.lock', 'README.md', '.gitignore', 'build.rs')) {
        $source = Join-Path $root $name
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw ('Missing project file: ' + $source)
        }
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive, $source, "rustXmind/$name", [System.IO.Compression.CompressionLevel]::Optimal
        ) | Out-Null
    }

    foreach ($folder in @('.github', 'src', 'tests', 'scripts', 'docs', 'installer', 'dist', 'assets', 'vendor')) {
        $folderPath = Join-Path $root $folder
        if (-not (Test-Path -LiteralPath $folderPath -PathType Container)) { continue }
        foreach ($file in Get-ChildItem -LiteralPath $folderPath -File -Recurse -Force) {
            $relative = $file.FullName.Substring($rootPrefix.Length).Replace([char]92, [char]47)
            if ($excludedPaths -contains $relative) { continue }
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, $file.FullName, "rustXmind/$relative", [System.IO.Compression.CompressionLevel]::Optimal
            ) | Out-Null
        }
    }

    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
        $archive, $installer, $installerName, [System.IO.Compression.CompressionLevel]::Optimal
    ) | Out-Null
    [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
        $archive, $checksum, $checksumName, [System.IO.Compression.CompressionLevel]::Optimal
    ) | Out-Null
} finally {
    if ($archive) { $archive.Dispose() }
    if ($archiveStream) { $archiveStream.Dispose() }
}

Write-Output ('Package created: ' + $OutputPath)
