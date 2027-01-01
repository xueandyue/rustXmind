#!/bin/bash
# Build on macOS with Xcode Command Line Tools and Rust installed.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo "macOS is required" >&2; exit 1; }
arch=${1:-$(uname -m)}
case "$arch" in
  arm64) targets=(aarch64-apple-darwin) ;;
  x86_64) targets=(x86_64-apple-darwin) ;;
  universal) targets=(aarch64-apple-darwin x86_64-apple-darwin) ;;
  *) echo "usage: bash scripts/build_macos.sh [arm64|x86_64|universal]" >&2; exit 2 ;;
esac
export MACOSX_DEPLOYMENT_TARGET=11.0
version=$(awk -F '"' '/^version = / {print $2;exit}' Cargo.toml)
[[ -n "$version" ]]
bins=()
for target in "${targets[@]}"; do
  cargo build --locked --release --bin rust-xmind --target "$target"
  bins+=("${CARGO_TARGET_DIR:-target}/$target/release/rust-xmind")
done

out="$PWD/dist/macos/$arch"
mkdir -p "$out"
stage=$(mktemp -d "$out/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/image/RustXmind.app"
contents="$app/Contents"
iconset="$stage/RustXmind.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$iconset"
exe="$contents/MacOS/RustXmind"
if [[ "$arch" == universal ]]; then
  lipo -create "${bins[@]}" -output "$exe"
  lipo "$exe" -verify_arch arm64 x86_64
else
  cp "${bins[0]}" "$exe"
  lipo "$exe" -verify_arch "$arch"
fi
chmod 755 "$exe"
for n in 16 32 128 256 512; do
  sips -z "$n" "$n" assets/rustxmind.png --out "$iconset/icon_${n}x${n}.png" >/dev/null
  sips -z "$((2*n))" "$((2*n))" assets/rustxmind.png --out "$iconset/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/RustXmind.icns"
sed "s/@VERSION@/$version/g" installer/Info.plist > "$contents/Info.plist"
cp LICENSE THIRD_PARTY_NOTICES.md THIRD_PARTY_LICENSES.txt "$contents/Resources/"
mkdir -p "$contents/Resources/vendor"
cp vendor/PATCHES.md "$contents/Resources/vendor/PATCHES.md"
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
ln -s /Applications "$stage/image/Applications"
name="RustXmind-$version-$arch.dmg"
hdiutil create -volname RustXmind -srcfolder "$stage/image" -format UDZO "$stage/$name"
hdiutil verify "$stage/$name"
# Preserve the previous bundle until its replacement is ready.
if [[ -e "$out/RustXmind.app" ]]; then
  mv "$out/RustXmind.app" "$stage/previous.app"
fi
if ! mv "$app" "$out/RustXmind.app"; then
  if [[ -e "$stage/previous.app" ]]; then mv "$stage/previous.app" "$out/RustXmind.app"; fi
  exit 1
fi
mv -f "$stage/$name" "$out/$name"
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")
echo "$out/$name"
