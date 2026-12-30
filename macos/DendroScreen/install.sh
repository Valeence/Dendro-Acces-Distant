#!/bin/sh
# Install in the signed-in user's Applications folder. Never install a
# launch agent, change privacy settings or replace a different application.
set -eu
cd "$(dirname "$0")"
umask 077
. ./signing.sh
read_signer
app='Build/Dendro Ecran.app'
to="$HOME/Applications/Dendro Ecran.app"
bin='Contents/MacOS/DendroScreen'
test ! -L Build && test ! -L "$HOME/Applications" || fail 'Dossier de destination invalide.'
verify_signer "$app"
mkdir -p "$HOME/Applications"
stage=$(mktemp -d "$HOME/Applications/.dendro-screen.XXXXXXXX")
previous=''
finish() {
    result=$?
    trap - EXIT
    if test "$result" != 0 && test -n "$previous" && test -d "$previous"; then
        if test -e "$to" && test ! -e "$stage/Screen.app"; then mv "$to" "$stage/Screen.app"; fi
        if test ! -e "$to"; then mv "$previous" "$to"; fi
    fi
    rm -rf "$stage"
    exit "$result"
}
trap finish EXIT
ditto "$app" "$stage/Screen.app"
verify_signer "$stage/Screen.app"
cmp "$app/$bin" "$stage/Screen.app/$bin"
if [ -e "$to" ] || [ -L "$to" ]; then
    verify_bundle "$to"
    if codesign -dv "$to" 2>&1 | grep -qx 'Signature=adhoc'; then
        test "${1:-}" = --migrate-adhoc ||
            fail 'Ancienne signature locale. Consulte la procédure de migration avant de remplacer cette version.'
        shift
    else
        verify_signer "$to"
    fi
    if [ "$#" != 1 ] || [ "$(shasum -a 256 "$to/$bin" | cut -d' ' -f1)" != "$1" ]; then
        echo 'Dendro Écran existe déjà. Vérifie la version à remplacer.' >&2
        exit 1
    fi
    if pgrep -u "$(id -u)" -x DendroScreen >/dev/null; then
        echo 'Ferme Dendro Écran avant la mise à jour.' >&2
        exit 1
    fi
    backup="Build/Screen-$(date +%Y%m%d-%H%M%S)-$$.previous"
    test ! -e "$backup" && test ! -L "$backup" || fail 'La sauvegarde existe déjà.'
    previous=$backup
    mv "$to" "$previous"
elif test "$#" != 0; then
    fail 'Version à remplacer introuvable.'
fi
mv "$stage/Screen.app" "$to"
verify_signer "$to"
cmp "$app/$bin" "$to/$bin"
shasum -a 256 "$to/$bin"
