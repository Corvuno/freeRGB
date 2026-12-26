#!/usr/bin/env bash
# Sourced. Imports FREERGB_REPO_GPG_KEY, or makes a throwaway key for tests,
# into a private keyring. Sets KEYID. The key never leaves that keyring.
GNUPGHOME=$(mktemp -d)
export GNUPGHOME
if [ -n "${FREERGB_REPO_GPG_KEY:-}" ]; then
    printf '%s\n' "$FREERGB_REPO_GPG_KEY" | gpg --batch --quiet --import
else
    gpg --batch --quiet --passphrase '' --quick-generate-key 'freeRGB test only' rsa3072 sign never
fi
unset FREERGB_REPO_GPG_KEY
KEYID=$(gpg --list-secret-keys --with-colons | awk -F: '$1=="fpr"{print $10; exit}')
[ -n "$KEYID" ] || { echo 'No signing key' >&2; exit 1; }
