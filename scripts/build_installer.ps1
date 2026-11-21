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
& $CargoPath build --release --manifest-path $manifest --bin rust-xmind
if ($LASTEXITCODE -ne 0) { throw "RustXmind 编译失败，退出代码 $LASTEXITCODE。" }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$binary = Join-Path $targetRoot 'release\rust-xmind.exe'
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "编译完成但找不到程序文件：$binary" }
Copy-Item -LiteralPath $binary -Destination (Join-Path $dist 'rust-xmind.exe') -Force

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
if (-not $OutputDirectory) { $OutputDirectory = Split-Path -Parent $root }
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null
$output = Join-Path $OutputDirectory "RustXmind-$version-Setup-x64.exe"

Push-Location (Join-Path $root 'installer')
try {
    & $NsisPath "/DAPP_VERSION=$version" "/DOUTPUT_FILE=$output" 'setup.nsi'
    if ($LASTEXITCODE -ne 0) { throw "NSIS 打包失败，退出代码 $LASTEXITCODE。" }
} finally {
    Pop-Location
}

$hashFile = "$output.sha256"
$hash = (Get-FileHash -LiteralPath $output -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  $(Split-Path -Leaf $output)" | Set-Content -LiteralPath $hashFile -Encoding ascii
Write-Output "安装包：$output"
Write-Output "校验文件：$hashFile"
