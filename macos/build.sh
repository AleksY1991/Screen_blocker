#!/bin/bash
set -euo pipefail

if [[ $(uname -s) != Darwin ]]; then
    echo "Run this script on a Mac with Xcode Command Line Tools and Rust." >&2
    exit 1
fi

cd "$(dirname "$0")/.."
root=$PWD
SDKROOT=$(xcrun --sdk macosx --show-sdk-path)
export SDKROOT
export MACOSX_DEPLOYMENT_TARGET=11.0

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --locked --release -p screen-blocker-macos \
        --target "$target" --target-dir "$root/target"
done

out="$root/dist/macos"
mkdir -p "$out"
stage=$(mktemp -d "$out/.screen-blocker.XXXXXXXX")
name="Screen Blocker.app"
bundle="$stage/$name"
destination="$out/$name"
previous="$stage/previous.app"

cleanup() {
    if [[ -e "$previous" && ! -e "$destination" ]]; then
        if ! mv "$previous" "$destination"; then
            echo "The previous bundle is at $previous." >&2
            return
        fi
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"

executable="$bundle/Contents/MacOS/screen-blocker-macos"
xcrun lipo -create \
    "$root/target/aarch64-apple-darwin/release/screen-blocker-macos" \
    "$root/target/x86_64-apple-darwin/release/screen-blocker-macos" \
    -output "$executable"
xcrun lipo "$executable" -verify_arch arm64 x86_64
chmod 755 "$executable"
cp "$root/macos/Info.plist" "$bundle/Contents/Info.plist"
cp "$root/macos/AppIcon.icns" "$bundle/Contents/Resources/"
cp "$root/assets/lucide-license.txt" "$bundle/Contents/Resources/"
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle"

if [[ -e "$destination" ]]; then
    mv "$destination" "$previous"
fi
mv "$bundle" "$destination"
printf '%s\n' "$destination"
