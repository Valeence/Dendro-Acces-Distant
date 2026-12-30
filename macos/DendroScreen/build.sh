#!/bin/sh
set -eu
cd "$(dirname "$0")"
umask 077
. ./signing.sh
test "$#" -le 1 || fail 'Lance sh build.sh avec ou sans --init-signing.'
case "${1:-}" in
    --init-signing)
        test ! -e "$signing_pin" && test ! -L "$signing_pin" ||
            fail 'Identité déjà enregistrée. Lance sh build.sh.'
        team='' developer=''
        ;;
    '') read_signer ;;
    *) fail 'Option de compilation inconnue.' ;;
esac
test ! -L Build || fail 'Le dossier Build est un lien symbolique.'
mkdir -p Build
work=$(mktemp -d 'Build/.compile.XXXXXXXX')
trap 'rm -rf "$work"' EXIT
select_signer "$work"
installed="$HOME/Applications/Dendro Ecran.app"
if test -e "$installed" || test -L "$installed"; then
    verify_bundle "$installed"
    if ! codesign -dv "$installed" 2>&1 | grep -qx 'Signature=adhoc'; then
        verify_signer "$installed"
    fi
fi
app="$work/Dendro Ecran.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp Info.plist "$app/Contents/"
icon=Icon.icns
cp "$icon" "$app/Contents/Resources/Icon.icns"
plutil -lint "$app/Contents/Info.plist"
xcrun clang -Wall -Werror -fobjc-arc -O2 -target arm64-apple-macosx14.0 -c Sources/VirtualDisplay.m -o "$work/VirtualDisplay.o"
xcrun swiftc -swift-version 5 -parse-as-library -target arm64-apple-macosx14.0 -O -warnings-as-errors \
  -import-objc-header Sources/VirtualDisplay.h Sources/*.swift "$work/VirtualDisplay.o" -o "$app/Contents/MacOS/DendroScreen"
codesign --force --sign "$identity" --options runtime --identifier "$bundle_id" \
    --timestamp=none -r="designated => $requirement" "$app" ||
    fail 'Signature impossible. Lance la compilation dans Terminal sur le Mac avec le trousseau déverrouillé.'
verify_signer "$app"
if test "${1:-}" = --init-signing; then remember_signer; fi
output='Build/Dendro Ecran.app'
if test -e "$output" || test -L "$output"; then
    verify_bundle "$output"
    mv "$output" "$work/previous"
fi
if ! mv "$app" "$output"; then
    if test -d "$work/previous"; then mv "$work/previous" "$output"; fi
    exit 1
fi
shasum -a 256 "$output/Contents/MacOS/DendroScreen"
