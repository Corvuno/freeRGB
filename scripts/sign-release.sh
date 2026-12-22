#!/usr/bin/env bash
# Usage: sign-release.sh <artifact directory> <version>
# Signs the Windows installer with FREERGB_SIGNING_KEY (64 hex characters), or
# keeps an existing owner-made .sig when no key is set. Either way the signature
# must pass the updater's own check against its compiled-in public key.
# Never publishes anything. FREERGB_MODULE_TOOL overrides the signing tool path.
set -euo pipefail
[ $# -eq 2 ] || { echo 'Usage: sign-release.sh <artifact directory> <version>' >&2; exit 2; }
dir=$(cd "$1" && pwd)
version=$2
key=${FREERGB_SIGNING_KEY:-}
unset FREERGB_SIGNING_KEY # Child processes must not inherit it.
cd "$(dirname "$0")/.."
installer="$dir/freeRGB-$version-windows-x86_64-setup.exe"
[ -f "$installer" ] || { echo "Installer not found: $installer" >&2; exit 1; }
if [ -n "$key" ]; then
  tool=${FREERGB_MODULE_TOOL:-target/release/freergb-module-tool}
  keyfile=$(umask 077 && mktemp)
  trap 'rm -f -- "$keyfile"' EXIT
  printf '%s' "$key" > "$keyfile"
  "$tool" sign-installer --key "$keyfile" --installer "$installer" --version "$version"
  rm -f -- "$keyfile"
elif [ ! -f "$installer.sig" ]; then
  echo "::error::No installer signature: set the secret FREERGB_MODULE_SIGNING_KEY or add $(basename "$installer").sig to the draft release (docs/UPDATES.md), then re-run the failed job." >&2
  exit 1
fi
if ! FREERGB_RELEASE_DIR="$dir" FREERGB_RELEASE_VERSION="$version" \
  cargo test --locked -p freergb-update --lib -- --ignored --exact tests::staged_release_signature_verifies_with_pinned_key; then
  echo "::error::The signature does not match the public key built into the updater. Wrong key, or the installer changed." >&2
  exit 1
fi
