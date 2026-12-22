#!/usr/bin/env bash
# Adds one built module to the signed catalog and verifies the whole release.
#
#   scripts/module-catalog.sh <module-id> <dist-dir> <key-file> <public-key-hex> [previous-dir]
#
# dist-dir holds the packages and the source archive of exactly this module and
# receives catalog.json and catalog.json.sig. previous-dir is the current
# release (catalog, signature and every referenced file); its other modules and
# its sequence are carried forward. Nothing is uploaded. See
# docs/HARDWARE_MODULES.md ("Build, sign and release").
set -euo pipefail
module=$1 dist=$2 key=$3 pubkey=$4 previous=${5:-}
root=$(cd "$(dirname "$0")/.." && pwd)
tool=${MODULE_TOOL:-$root/target/release/freergb-module-tool}
info=$root/modules/$module/module-info.json

packages=()
for p in "$dist/freergb-module-$module-"*-x86_64-*.zip; do packages+=(--package "$p"); done
source_package=("$dist/freergb-module-$module-"*-source.zip)
vendors=()
while IFS= read -r v; do vendors+=(--vendor "$v"); done < <(jq -r '.vendors[]' "$info")

if [ -n "$previous" ]; then
  # Never continue a catalog that was not signed with the pinned key.
  "$tool" verify --pubkey "$pubkey" --dir "$previous"
  cp "$previous/catalog.json" "$dist/catalog.json"
  while IFS= read -r name; do
    cp "$previous/$name" "$dist/$name"
  done < <(jq -r --arg id "$module" '.modules[] | select(.id != $id) | (.artifacts[], .source) | .url' "$previous/catalog.json")
fi

FREERGB_CATALOG_DATE=${FREERGB_CATALOG_DATE:-$(date -u +%F)} "$tool" add --catalog "$dist/catalog.json" \
  --name "$(jq -r .name "$info")" "${packages[@]}" --source-package "${source_package[0]}" \
  --origin-project "$(jq -r .origin.project "$info")" \
  --origin-url "$(jq -r .origin.url "$info")" \
  --origin-commit "$(jq -r .origin.commit "$info")" "${vendors[@]}"
"$tool" sign --key "$key" --catalog "$dist/catalog.json"
"$tool" verify --pubkey "$pubkey" --dir "$dist"
