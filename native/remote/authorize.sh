# Run over this account's authenticated SSH channel, never as an administrator.
set -eu
export LC_ALL=C PATH=/usr/bin:/bin:/usr/sbin:/sbin
umask 077
[ "$(uname -s)" = Darwin ] && [ "$(id -u)" != 0 ] || exit 1
done_ok() { printf 'dendro-key-ok\n'; exit 0; }
cd -P "$HOME"
[ ! -L .ssh ] || exit 1
if [ ! -d .ssh ]; then
    [ "$action" = add ] || done_ok
    mkdir -m 700 .ssh
fi
cd -P .ssh
[ -O . ] || exit 1
file=authorized_keys
[ ! -L "$file" ] || exit 1
if [ ! -e "$file" ]; then
    [ "$action" = add ] || done_ok
    ( set -C; printf '%s\n' "$entry" > "$file" )
    done_ok
fi
[ -f "$file" ] && [ -O "$file" ] && [ "$(stat -f %l "$file")" = 1 ] || exit 1
if grep -Fqx "$entry" "$file"; then
    [ "$action" = remove ] || done_ok
    # Remove this exact line only. Abandon the change if the original changed.
    tmp=$(mktemp .dendro.XXXXXXXX)
    trap 'rm -f "$tmp" "$tmp.orig"' EXIT
    ( set -C; cat "$file" > "$tmp.orig" )
    awk -v key="$entry" '$0 != key {print}' "$tmp.orig" > "$tmp"
    [ ! -L "$file" ] && cmp -s "$file" "$tmp.orig" || exit 1
    mv -f "$tmp" "$file"
else
    [ "$?" = 1 ] || exit 1
    [ "$action" = add ] || done_ok
    # A previous key need not end with a newline.
    if [ -s "$file" ] && [ -n "$(tail -c 1 "$file")" ]; then printf '\n' >> "$file"; fi
    printf '%s\n' "$entry" >> "$file"
fi
done_ok
