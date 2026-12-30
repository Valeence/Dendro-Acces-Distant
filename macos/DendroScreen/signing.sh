#!/bin/sh
# Shared by build.sh and install.sh, both of which run with set -eu.
# Only public identifiers leave Keychain. Keep the local choice outside Git.
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
export LC_ALL=C
bundle_id=fr.dendro.screen
signing_dir="$HOME/Library/Application Support/Dendro/Signature"
signing_pin="$signing_dir/apple-development-v1"

fail() { printf '%s\n' "$*" >&2; exit 1; }

valid_id() {
    case "$1" in ''|*[!0-9A-Z]*) return 1 ;; esac
    test "${#1}" = 10
}

make_requirement() {
    valid_id "$team" && valid_id "$developer" || fail 'Identité Apple invalide.'
    # Match the Mac development certificate type, team AND Apple developer.
    # Certificate fingerprints and build hashes must not enter this rule.
    requirement="identifier \"$bundle_id\" and anchor apple generic"
    requirement="$requirement and certificate 1[field.1.2.840.113635.100.6.2.1] exists"
    requirement="$requirement and certificate leaf[field.1.2.840.113635.100.6.1.12] exists"
    requirement="$requirement and certificate leaf[subject.OU] = \"$team\" and certificate leaf[subject.UID] = \"$developer\""
    designated=$(csreq -r="designated => $requirement" -t)
    test -n "$designated" || fail 'Impossible de vérifier la règle de signature.'
}

check_signing_dir() {
    test ! -L "$HOME/Library/Application Support/Dendro" &&
        test -d "$signing_dir" && test ! -L "$signing_dir" &&
        test "$(stat -f %u "$signing_dir")" = "$(id -u)" &&
        test "$(stat -f %Lp "$signing_dir")" = 700 ||
        fail 'Dossier de signature invalide. Vérifie le propriétaire et les droits.'
}

read_signer() {
    test -f "$signing_pin" && test ! -L "$signing_pin" ||
        fail 'Identité absente. Pour une première signature, lance sh build.sh --init-signing sur le Mac.'
    check_signing_dir
    test "$(stat -f %u "$signing_pin")" = "$(id -u)" &&
        test "$(stat -f %Lp "$signing_pin")" = 600 || fail 'Fichier de signature mal protégé.'
    IFS=' ' read -r team developer < "$signing_pin"
    make_requirement
    printf '%s %s\n' "$team" "$developer" | cmp -s - "$signing_pin" || fail 'Identité locale illisible.'
}

remember_signer() (
    # The first verified build creates this file once, with no overwrite.
    test ! -L "$HOME/Library/Application Support/Dendro" && test ! -L "$signing_dir" ||
        fail 'Lien symbolique refusé dans le chemin de signature.'
    mkdir -p "$signing_dir"
    check_signing_dir
    pending=$(mktemp "$signing_dir/.identity.XXXXXXXX")
    trap 'rm -f "$pending"' EXIT
    printf '%s %s\n' "$team" "$developer" > "$pending"
    ln "$pending" "$signing_pin" || fail 'Une identité est déjà enregistrée.'
    read_signer
)

# Match only usable Apple Development keys. SHA-1 is the selector expected
# by codesign, never the persistent identity or the integrity check.
select_signer() {
    directory=$1
    requested=$(printf '%s' "${DENDRO_SCREEN_IDENTITY:-}" | tr '[:lower:]' '[:upper:]')
    if test -n "$requested"; then
        printf '%s\n' "$requested" | grep -Eq '^[0-9A-F]{40}$' &&
            test "${#requested}" = 40 || fail 'Empreinte de certificat invalide.'
    fi
    security find-identity -v -p codesigning > "$directory/keys"
    security find-certificate -a -p -c 'Apple Development:' > "$directory/public" ||
        fail 'Certificat Apple Development introuvable dans le trousseau.'
    awk -v folder="$directory" '
        /^-----BEGIN CERTIFICATE-----/ { file = folder "/cert-" ++n ".pem" }
        file { print > file }
        /^-----END CERTIFICATE-----/ { close(file); file = "" }
    ' "$directory/public"
    identity=''
    for pem in "$directory"/cert-*.pem; do
        test -f "$pem" || continue
        fingerprint=$(openssl x509 -in "$pem" -noout -fingerprint -sha1 | awk -F= '{gsub(/:/,"",$2); print $2}')
        test -z "$requested" || test "$fingerprint" = "$requested" || continue
        awk -v key="$fingerprint" '$2 == key && /"Apple Development:/ { ok=1 } END { exit !ok }' "$directory/keys" || continue
        subject=$(openssl x509 -in "$pem" -noout -subject -nameopt multiline)
        ou=$(printf '%s\n' "$subject" | awk '$1=="organizationalUnitName" { print $NF }')
        uid=$(printf '%s\n' "$subject" | awk '$1=="userId" || $1=="userID" || $1=="UID" { print $NF }')
        valid_id "$ou" && valid_id "$uid" || continue
        if test -n "${team:-}"; then
            test "$ou" = "$team" && test "$uid" = "$developer" || continue
        fi
        security verify-cert -q -L -p codeSign -c "$pem" || continue
        test -z "$identity" || test "$identity" = "$fingerprint" ||
            fail 'Plusieurs certificats sont utilisables. Choisis leur empreinte avec DENDRO_SCREEN_IDENTITY.'
        identity=$fingerprint
        chosen_team=$ou
        chosen_developer=$uid
    done
    test -n "$identity" || fail 'Aucune identité Apple Development valide ne correspond. Vérifie le trousseau et le renouvellement du certificat.'
    team=$chosen_team
    developer=$chosen_developer
    make_requirement
}

verify_bundle() {
    test -d "$1" && test ! -L "$1" && test ! -L "$1/Contents" &&
        test ! -L "$1/Contents/MacOS" && test ! -L "$1/Contents/Info.plist" &&
        test -f "$1/Contents/MacOS/DendroScreen" && test ! -L "$1/Contents/MacOS/DendroScreen" &&
        test "$(plutil -extract CFBundleExecutable raw "$1/Contents/Info.plist")" = DendroScreen &&
        test "$(plutil -extract CFBundleIdentifier raw "$1/Contents/Info.plist")" = "$bundle_id" ||
        fail 'Paquet Dendro Écran invalide.'
    codesign --verify --strict "$1" || fail 'Signature du paquet invalide.'
}

verify_signer() {
    verify_bundle "$1"
    codesign --verify --strict -R="$requirement" "$1" ||
        fail 'La signature ne correspond pas au compte Apple et à l’équipe choisis.'
    # The current binary must pass the rule AND carry that same rule into
    # the next update. A one-off hash, even on a valid signature, is refused.
    details=$(codesign -d -vv -r- "$1" 2>&1) || fail 'Signature illisible.'
    test "$(printf '%s\n' "$details" | grep '^designated => ')" = "$designated" ||
        fail 'La règle de signature de Dendro Écran a changé.'
    printf '%s\n' "$details" | grep -Eq '^CodeDirectory .*flags=.*[(,]runtime[,)]' ||
        fail 'Protection Hardened Runtime absente.'
}
