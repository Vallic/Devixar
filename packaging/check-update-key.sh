#!/usr/bin/env bash
# Checks that packaging/minisign.pub is a real minisign public key, not the placeholder: it is
# compiled into the app, which checks every update against it, so a release built with anything
# else could never be updated (docs/releasing.md). Run by CI and by the release's Plan job.
#
# With MINISIGN_SECRET_KEY set (the secret key file's text; its password in MINISIGN_PASSWORD), it
# also signs a test file with that key and checks the signature with the public key, so a wrong
# secret or password fails before the builds rather than after them. That needs minisign.
set -euo pipefail

key="${1:-packaging/minisign.pub}"
fail() {
  echo "::error file=$key::$1 See \"Update signing key\" in docs/releasing.md."
  exit 1
}

[ -f "$key" ] || fail "$key is missing."
comment=$(sed -n 1p "$key")
encoded=$(sed -n 2p "$key" | tr -d '[:space:]')
case "$comment" in
  "untrusted comment: "*) ;;
  *) fail "$key's first line isn't minisign's \"untrusted comment:\"." ;;
esac
case "$comment" in
  *placeholder*) fail "$key is the placeholder: make the key pair and commit its public key." ;;
esac
# A minisign public key: "Ed" (the algorithm), an 8-byte key id and a 32-byte Ed25519 key.
bytes=$(printf '%s' "$encoded" | base64 -d 2>/dev/null | wc -c) || bytes=0
algorithm=$(printf '%s' "$encoded" | base64 -d 2>/dev/null | head -c 2) || algorithm=
if [ "$bytes" != 42 ] || [ "$algorithm" != Ed ]; then
  fail "$key's second line isn't a minisign public key."
fi
# The key id as minisign writes it: a little-endian number.
id=$(printf '%s' "$encoded" | base64 -d | tail -c +3 | head -c 8 | od -An -tx1 | tr -s ' ' '\n' | sed '/^$/d' | tac | tr -d '\n' | tr a-f A-F)
echo "Update signing key: $key, key id $id."

[ -n "${MINISIGN_SECRET_KEY:-}" ] || exit 0
command -v minisign >/dev/null || fail "minisign isn't installed, so MINISIGN_SECRET_KEY can't be checked."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(umask 077 && printf '%s\n' "$MINISIGN_SECRET_KEY" > "$work/minisign.key")
printf 'Devixar update key check\n' > "$work/probe"
if ! printf '%s\n' "${MINISIGN_PASSWORD:-}" | minisign -S -s "$work/minisign.key" -m "$work/probe" >/dev/null 2>&1; then
  fail "MINISIGN_SECRET_KEY can't sign: it isn't a minisign secret key, or MINISIGN_PASSWORD isn't its password."
fi
if ! minisign -V -H -q -p "$key" -m "$work/probe" >/dev/null 2>&1; then
  fail "MINISIGN_SECRET_KEY isn't the secret key of $key: the app would refuse every update signed with it."
fi
echo "MINISIGN_SECRET_KEY signs what $key verifies."
