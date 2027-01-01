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
$record = Join-Path $root 'dist\release.sha256'
$requiredFiles = @(
    $record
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

# Works in a reviewed source archive without a Git checkout.
$files = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'source-files.txt') -Encoding UTF8
if (!$files -or $files -notcontains 'Cargo.toml') { throw 'Incomplete source manifest.' }
$files += 'dist/rust-xmind.exe'
$seen = @{}
foreach ($relative in $files) {
    if ($relative -match '(^|/)(\.{1,2}|)(/|$)|[:\\*?]' -or $seen.ContainsKey($relative)) {
        throw "Invalid or duplicate archive path: $relative"
    }
    $seen[$relative] = $true
    $source = $root
    foreach ($part in $relative.Split('/')) {
        $source = Join-Path $source $part
        if ([IO.File]::GetAttributes($source) -band [IO.FileAttributes]::ReparsePoint) {
            throw "Refusing linked source path: $relative"
        }
    }
    if (![IO.File]::Exists($source)) { throw "Missing project file: $relative" }
}
# Pin the exact reviewed bytes and compare every entry after closing the ZIP.
$expected = @{}
foreach ($line in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'public-assets.sha256') -Encoding UTF8) {
    if ($line -notmatch '^([0-9a-f]{64})  (.+)$' -or $expected.ContainsKey($Matches[2])) {
        throw 'Invalid or duplicate public asset digest.'
    }
    $expected[$Matches[2]] = $Matches[1]
}

$hashes = @{}
function Add-VerifiedEntry([string]$path, [string]$name, [string]$digest) {
    $inputFile = [IO.File]::OpenRead($path)
    try {
        $actual = (Get-FileHash -InputStream $inputFile -Algorithm SHA256).Hash
        if ($digest -and $actual -ne $digest) {
            if ($name -eq $installerName) { throw "SHA-256 mismatch: $name" }
            throw "Unreviewed public asset: $name"
        }
        $hashes.Add($name, $actual)
        $inputFile.Position = 0
        $entry = $archive.CreateEntry($name).Open()
        try { $inputFile.CopyTo($entry) } finally { $entry.Dispose() }
    } finally {
        $inputFile.Dispose()
    }
}

$temp = "$OutputPath.$([guid]::NewGuid()).tmp"
try {
    $archive = [IO.Compression.ZipFile]::Open($temp, 'Create')
    try {
        foreach ($relative in $files) {
            $digest = ''
            if ($relative -match '^(docs/screenshots/|examples/)' -and $relative -ne 'examples/generate.rs') {
                $digest = $expected[$relative]
                if (!$digest) { throw "Unreviewed public asset: $relative" }
                $expected.Remove($relative)
            }
            Add-VerifiedEntry (Join-Path $root $relative) "rustXmind/$relative" $digest
        }
        if ($expected.Count) { throw 'Public asset list differs from source manifest.' }

        $bytes = [IO.File]::ReadAllBytes($checksum)
        $line = [Text.Encoding]::ASCII.GetString($bytes)
        if ($line -cnotmatch '\A([0-9a-fA-F]{64})  ([^\r\n]+)(?:\r?\n)?\z' -or $Matches[2] -cne $installerName) {
            throw "Invalid installer checksum file: $checksumName"
        }
        Add-VerifiedEntry $installer $installerName $Matches[1]
        $pair = "$($hashes['rustXmind/dist/rust-xmind.exe']) $($hashes[$installerName])"
        if ([IO.File]::ReadAllText($record).TrimEnd([char[]]"`r`n") -ne $pair) {
            throw 'Application and installer do not match the same build. Run scripts/build_installer.ps1 again.'
        }
        $entry = $archive.CreateEntry($checksumName).Open()
        try { $entry.Write($bytes, 0, $bytes.Length) } finally { $entry.Dispose() }
        $memory = [IO.MemoryStream]::new($bytes)
        try { $hashes.Add($checksumName, (Get-FileHash -InputStream $memory -Algorithm SHA256).Hash) }
        finally { $memory.Dispose() }
    } finally {
        $archive.Dispose()
    }

    $archive = [IO.Compression.ZipFile]::OpenRead($temp)
    try {
        foreach ($item in $archive.Entries) {
            $stream = $item.Open()
            try {
                if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $hashes[$item.FullName]) {
                    throw "Invalid packaged file: $($item.FullName)"
                }
                $hashes.Remove($item.FullName)
            } finally { $stream.Dispose() }
        }
        if ($hashes.Count) { throw 'Incomplete package.' }
    } finally { $archive.Dispose() }

    if ([IO.File]::Exists($OutputPath)) {
        [IO.File]::Replace($temp, $OutputPath, "$temp.bak")
        [IO.File]::Delete("$temp.bak")
    } else {
        [IO.File]::Move($temp, $OutputPath)
    }
} finally {
    [IO.File]::Delete($temp)
}

Write-Output ('Package created: ' + $OutputPath)
