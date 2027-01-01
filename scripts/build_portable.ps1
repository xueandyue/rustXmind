param([Parameter(Mandatory)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'Missing version' }
$name = "RustXmind-$($Matches[1])-Windows-x64-Portable.zip"
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
$output = Join-Path (Resolve-Path -LiteralPath $OutputDirectory).ProviderPath $name
$temp = "$output.$([guid]::NewGuid()).tmp"
$hashes = @{}
try {
    $zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
    try {
        foreach ($path in @('dist/rust-xmind.exe','LICENSE','installer/package/README.md','installer/package/README.zh-CN.md',
                            'THIRD_PARTY_NOTICES.md','THIRD_PARTY_LICENSES.txt','vendor/PATCHES.md')) {
            $entry = $path -replace '^(dist|installer/package)/', ''
            $source = Join-Path $root $path
            $hashes[$entry] = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $zip, $source, $entry
            ) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }

    # Verify the finalized archive before replacing a previous good build.
    $zip = [IO.Compression.ZipFile]::OpenRead($temp)
    try {
        foreach ($item in $zip.Entries) {
            $stream = $item.Open()
            try {
                if ((Get-FileHash -InputStream $stream -Algorithm SHA256).Hash -ne $hashes[$item.FullName]) {
                    throw "Invalid portable file: $($item.FullName)"
                }
                $hashes.Remove($item.FullName)
            } finally {
                $stream.Dispose()
            }
        }
        if ($hashes.Count) { throw 'Incomplete portable archive.' }
    } finally {
        $zip.Dispose()
    }
    if ([IO.File]::Exists($output)) {
        [IO.File]::Replace($temp, $output, "$temp.bak")
        [IO.File]::Delete("$temp.bak")
    } else {
        [IO.File]::Move($temp, $output)
    }
} finally {
    [IO.File]::Delete($temp)
}
