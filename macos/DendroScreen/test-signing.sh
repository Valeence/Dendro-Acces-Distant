#!/bin/sh
# Exercise two signed builds without starting an app or changing privacy settings.
set -eu
cd "$(dirname "$0")"
umask 077
. ./signing.sh
read_signer
current='Build/Dendro Ecran.app'
binary=Contents/MacOS/DendroScreen
verify_signer "$current"
test "$#" = 1 || fail 'Indique une autre compilation déjà signée de Dendro Écran.'
verify_signer "$1"
if cmp -s "$1/$binary" "$current/$binary"; then fail 'Les deux exécutables sont identiques.'; fi

check_next() {
    rule=$(codesign -d -r- "$1" 2>&1 | sed -n 's/^designated => //p')
    test -n "$rule"
    codesign --verify --strict -R="$rule" "$2"
}
check_next "$1" "$current"
check_next "$current" "$1"
echo 'PASS les deux versions satisfont leurs règles de signature mutuelles'

tmp=$(mktemp -d "$PWD/Build/.test-signing.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/project/Build" "$tmp/home/Applications"
cp install.sh signing.sh build.sh "$tmp/project"
ditto "$1" "$tmp/home/Applications/Dendro Ecran.app"
ditto "$current" "$tmp/project/Build/Dendro Ecran.app"
saved_pin=$signing_pin
export HOME="$tmp/home"
cd "$tmp/project"
. ./signing.sh
to="$HOME/Applications/Dendro Ecran.app"
expected=$(shasum -a 256 "$to/$binary" | cut -d' ' -f1)
reject() {
    if "$@" > "$tmp/rejected" 2>&1; then fail "Accepté à tort $*"; fi
    test "$(shasum -a 256 "$to/$binary" | cut -d' ' -f1)" = "$expected"
}
reject sh build.sh
reject sh install.sh "$expected"
mkdir -p "$signing_dir"
cp "$saved_pin" "$signing_pin"
reject sh build.sh --init-signing
reject env DENDRO_SCREEN_IDENTITY=0000000000000000000000000000000000000000 sh build.sh
reject sh install.sh --migrate-adhoc "$expected"
reject sh install.sh wrong-hash
printf '%s %s\n' AAAAAAAAAA "$developer" > "$signing_pin"
reject sh install.sh "$expected"
printf '%s %s\n' "$team" AAAAAAAAAA > "$signing_pin"
reject sh install.sh "$expected"
cp "$saved_pin" "$signing_pin"
echo 'PASS identité absente, réinitialisation, certificat, empreinte, équipe ou compte incorrects'

mv "$current" "$tmp/verified.app"
ditto "$tmp/verified.app" "$current"
printf 'x' >> "$current/Contents/Resources/Icon.icns"
reject sh install.sh "$expected"
mv "$current" "$tmp/modified.app"
ditto "$tmp/verified.app" "$current"
codesign --force --sign - --options runtime --identifier "$bundle_id" --timestamp=none "$current"
reject sh install.sh "$expected"
mv "$current" "$tmp/adhoc.app"
mv "$tmp/verified.app" "$current"
echo 'PASS paquet altéré et retour à une signature ad hoc refusés'

sh install.sh "$expected" >/dev/null
verify_signer "$to"
cmp "$to/$binary" "$current/$binary"
mv "$to" "$tmp/updated.app"
mv "$tmp/adhoc.app" "$to"
expected=$(shasum -a 256 "$to/$binary" | cut -d' ' -f1)
reject sh install.sh "$expected"
sh install.sh --migrate-adhoc "$expected" >/dev/null
verify_signer "$to"
cmp "$to/$binary" "$current/$binary"
echo 'PASS mise à jour normale et migration explicite dans un compte simulé'
