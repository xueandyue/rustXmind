param(
    [string]$NsisPath,
    [string]$CargoPath,
    [string]$OutputDirectory = ''
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'
$cargoText = Get-Content -LiteralPath $manifest -Raw
$match = [regex]::Match($cargoText, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $match.Success) { throw 'Cargo.toml 中没有找到项目版本号。' }
$version = $match.Groups[1].Value

if (-not $NsisPath) {
    $command = Get-Command makensis -ErrorAction SilentlyContinue
    if ($command) { $NsisPath = $command.Source }
}
if (-not $NsisPath -or -not (Test-Path -LiteralPath $NsisPath -PathType Leaf)) {
    throw '找不到 NSIS makensis。请安装 NSIS 3.11，或通过 -NsisPath 指定 makensis.exe。'
}

if (-not $CargoPath) {
    $cargo = Get-Command cargo -ErrorAction Stop
    $CargoPath = $cargo.Source
}
if (-not (Test-Path -LiteralPath $CargoPath -PathType Leaf)) { throw "找不到 cargo：$CargoPath" }
& $CargoPath build --locked --release --manifest-path $manifest --bin rust-xmind
if ($LASTEXITCODE -ne 0) { throw "RustXmind 编译失败，退出代码 $LASTEXITCODE。" }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$binary = Join-Path $targetRoot 'release\rust-xmind.exe'
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "编译完成但找不到程序文件：$binary" }


# A missing .rsrc section means the icon never reached the executable, which is how
# 0.1.7 shipped shortcuts with a blank generic icon. Fail the build instead of packaging it.
function Assert-EmbeddedIcon([string]$Path, [string]$Label) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $pe = [BitConverter]::ToInt32($bytes, 0x3C)
    $magic = [BitConverter]::ToUInt16($bytes, $pe + 24)
    $dataDirs = $pe + 24 + $(if ($magic -eq 0x20B) { 112 } else { 96 })
    $resourceRva = [BitConverter]::ToUInt32($bytes, $dataDirs + 16)
    if ($resourceRva -eq 0) {
        throw "$Label 没有资源节（.rsrc），图标缺失。检查 build.rs 是否为当前工具链编译了 installer\rustxmind.rc。"
    }
    Write-Output ("{0}资源节 RVA：0x{1:x}" -f $Label, $resourceRva)
}

Assert-EmbeddedIcon $binary '程序'
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not $OutputDirectory) { $OutputDirectory = Split-Path -Parent $root }
$OutputDirectory = (New-Item -ItemType Directory -Force -Path $OutputDirectory).FullName
$NsisPath = (Resolve-Path -LiteralPath $NsisPath).ProviderPath
$output = Join-Path $OutputDirectory "RustXmind-$version-Setup-x64.exe"

$hashFile = "$output.sha256"
$stage = Join-Path $OutputDirectory ('.installer-' + [guid]::NewGuid().ToString('N'))
$newExe = Join-Path $stage 'setup.exe'
$newHash = Join-Path $stage 'setup.sha256'
$appStage = Join-Path $dist ('.build-' + [guid]::NewGuid().ToString('N'))
$newApp = Join-Path $appStage 'rust-xmind.exe'
$helper = Join-Path $appStage 'InstallTransaction.exe'
$record = Join-Path $appStage 'release.sha256'
$published = [Collections.Stack]::new()
New-Item -ItemType Directory -Path $stage | Out-Null
try {
    New-Item -ItemType Directory -Path $appStage | Out-Null
    [IO.File]::Copy($binary, $newApp)
    $appHash = (Get-FileHash -LiteralPath $newApp -Algorithm SHA256).Hash
    & $compiler /nologo /codepage:65001 /platform:x64 /target:winexe /optimize+ "/out:$helper" (Join-Path $root 'installer\InstallTransaction.cs')
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the Windows installation helper.' }
    Push-Location (Join-Path $root 'installer')
    try {
        & $NsisPath "/DAPP_VERSION=$version" "/DOUTPUT_FILE=$newExe" "/DAPP_BINARY=$newApp" "/DTRANSACTION_EXE=$helper" 'setup.nsi'
        if ($LASTEXITCODE -ne 0) { throw "NSIS build failed: $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
    if ((Get-Item -LiteralPath $newExe).Length -le 0) { throw 'Empty installer.' }
    $hash = (Get-FileHash -LiteralPath $newExe -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $(Split-Path -Leaf $output)" | Set-Content -LiteralPath $newHash -Encoding ascii

    if ((Get-FileHash -LiteralPath $newApp -Algorithm SHA256).Hash -ne $appHash) {
        throw 'Application changed during compilation.'
    }
    "$appHash $hash" | Set-Content -LiteralPath $record -Encoding ascii

    # Stage on each destination volume. Publish the binding record last.
    $files = @(
        @{ New=$newApp; Target=(Join-Path $dist 'rust-xmind.exe') }
        @{ New=$helper; Target=(Join-Path $dist 'InstallTransaction.exe') }
        @{ New=$newExe; Target=$output }
        @{ New=$newHash; Target=$hashFile }
        @{ New=$record; Target=(Join-Path $dist 'release.sha256') }
    )
    try {
        foreach ($file in $files) {
            if ([IO.File]::Exists($file.Target)) {
                $file.Backup = $file.New + '.previous'
                [IO.File]::Replace($file.New, $file.Target, $file.Backup)
            } else {
                [IO.File]::Move($file.New, $file.Target)
            }
            $published.Push($file)
        }
    } catch {
        while ($published.Count) {
            $file = $published.Pop()
            try {
                if ($file.Backup) { [IO.File]::Replace($file.Backup, $file.Target, $file.New) }
                else { [IO.File]::Move($file.Target, $file.New) }
            } catch { Write-Warning "Could not restore $($file.Target): $_" }
        }
        throw
    }
    foreach ($file in $files) {
        if ($file.Backup) { [IO.File]::Delete($file.Backup) }
    }
} finally {
    foreach ($path in @($newExe, $newHash, $newApp, $helper, $record)) {
        [IO.File]::Delete($path)
    }
    foreach ($folder in @($stage, $appStage)) {
        if ([IO.Directory]::Exists($folder)) {
            if ([IO.Directory]::GetFileSystemEntries($folder).Length) {
                Write-Warning "Retained previous release files in $folder"
            } else { [IO.Directory]::Delete($folder) }
        }
    }
}

Write-Output "安装包：$output"
Write-Output "校验文件：$hashFile"
