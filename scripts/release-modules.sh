#!/usr/bin/env bash
# Release steps for downloadable hardware modules, used by
# .github/workflows/modules.yml. Nothing here uploads anything.
# See docs/HARDWARE_MODULES.md ("Build, sign and release").
#
#   select  <all|module-id...>                  allowlisted ids, one per line
#   tables  <openrgb-checkout> <commit> <id>... generated tables are up to date
#   pack    <target> <out-dir> <id>...          packages from target/release
#   source  <out-dir> <id>...                   source archives, each built alone
#   unpublished <dist> <previous-dir> <id>...   ids whose version is not in the
#           current release; deletes the packages of all others from dist
#   catalog <dist> <key-file> <public-key> <previous-dir|-> <id>...
#           adds the modules, signs and verifies. previous-dir is the current
#           release (catalog, signature, every referenced file); its other
#           modules and its sequence are carried forward.
set -euo pipefail
cd "$(dirname "$0")/.."
tool=$PWD/target/release/freergb-module-tool
allowlist=packaging/modules/release-allowlist.txt

die() { echo "::error::$*" >&2; exit 1; }
version() { python3 -c 'import sys,tomllib; print(tomllib.load(open(sys.argv[1],"rb"))["package"]["version"],end="")' "modules/$1/Cargo.toml"; }
license() { python3 -c 'import sys,tomllib; print(tomllib.load(open(sys.argv[1],"rb"))["package"]["license"],end="")' "modules/$1/Cargo.toml"; }
# The standalone workspace manifest. Derived from the razer-chroma one, which
# scripts/check-release.py keeps equal to the root workspace; the copies in the
# other modules are not maintained.
workspace_manifest() {
  sed "s/razer-chroma/$1/g" modules/razer-chroma/source-workspace.toml |
    case $1 in
      razer-keyboard) sed 's|"modules/razer-keyboard",|&\n    "modules/razer-chroma",|' ;;
      logitech-lightspeed-receiver) sed 's|"modules/logitech-lightspeed-receiver",|&\n    "modules/logitech-hidpp-mouse",|' ;;
      *) cat ;;
    esac
}
info() { jq -r "$2" "modules/$1/module-info.json" | tr -d '\r'; }

select_modules() {
  local ids id
  ids=$(tr -d '\r' < "$allowlist" | grep -Ev '^\s*(#|$)')
  if [ "$1" = all ]; then echo "$ids"; return; fi
  for id in "$@"; do
    grep -qxF -- "$id" <<< "$ids" || die "$id is not on $allowlist"
    echo "$id"
  done
}

check_tables() {
  local openrgb=$1 commit=$2 id name script; shift 2
  for id in "$@"; do
    case $id in
      razer-chroma) name=razer ;;
      razer-keyboard) echo "$id: uses the razer-chroma table"; continue ;;
      redragon-mouse) name=redragon ;;
      msi-motherboard) name=msi ;;
      *) name=$id ;;
    esac
    script=scripts/openrgb/port-$name-devices.mjs
    if [ ! -e "$script" ]; then echo "$id: hand-written table, no generator"; continue; fi
    node "$script" "$openrgb" "$commit" > /dev/null
    cargo fmt --package "freergb-module-$id"
    git diff --exit-code -- "modules/$id" || die "$id: committed table differs from the generator output"
    echo "$id: table matches OpenRGB $commit"
  done
}

pack() {
  local target=$1 out=$2 id exe suffix=''; shift 2
  case $target in *windows*) suffix=.exe ;; esac
  mkdir -p "$out"
  for id in "$@"; do
    # The GPL requires the licence text itself, not a pointer to it.
    cmp -s "modules/$id/COPYING" modules/razer-chroma/COPYING || die "$id: COPYING is not the full GPL-2.0 text"
    exe=target/release/freergb-module-$id$suffix
    "$exe" --list-devices > "$out/devices.json"
    # A module that ships a read-only identity probe policy keeps it in its package (docs/HARDWARE_MODULES.md).
    local probe=()
    if [ -f "modules/$id/probe-policy.json" ]; then probe=(--probe-policy "modules/$id/probe-policy.json"); fi
    # Further interfaces of the same device (API 5).
    local companion=()
    if [ -f "modules/$id/companion-policy.json" ]; then companion=(--companion-policy "modules/$id/companion-policy.json"); fi
    "$tool" pack --id "$id" --version "$(version "$id")" --family "$id" --license "$(license "$id")" \
      --target "$target" --executable "$exe" --devices "$out/devices.json" \
      --file "modules/$id/COPYING" --file "modules/$id/PROVENANCE.md" \
      --file packaging/modules/THIRD_PARTY_NOTICES.md \
      "${probe[@]}" "${companion[@]}" \
      --out "$out/freergb-module-$id-$(version "$id")-$target.zip"
  done
  rm "$out/devices.json"
}

source_archives() {
  local out=$1 id archive work; shift
  mkdir -p "$out"; out=$(cd "$out" && pwd)
  work=$(mktemp -d)
  for id in "$@"; do
    archive=$out/freergb-module-$id-$(version "$id")-source.zip
    local paths=(--path Cargo.lock --path rust-toolchain.toml --path packaging/windows/mainboard-packages.json
      --path .cargo/config.toml --path LICENSE-MIT --path LICENSE-APACHE --path packaging/modules/THIRD_PARTY_NOTICES.md --path crates/freergb-core --path crates/freergb-module-api
      --path "modules/$id" --path scripts/openrgb)
    # razer-keyboard builds on the tables and reports of razer-chroma.
    if [ "$id" = razer-keyboard ]; then paths+=(--path modules/razer-chroma); fi
    if [ "$id" = logitech-lightspeed-receiver ]; then paths+=(--path modules/logitech-hidpp-mouse); fi
    rm -rf "$work/check"; mkdir "$work/check"
    workspace_manifest "$id" > "$work/manifest.toml"
    "$tool" source --root . --manifest "$work/manifest.toml" "${paths[@]}" --out "$archive"
    unzip -q "$archive" -d "$work/check"
    python3 scripts/freeze-module-source.py "$work/check"
    # A shared target directory only reuses registry dependencies.
    (cd "$work/check" && CARGO_TARGET_DIR="$work/target" cargo build --release --locked -p "freergb-module-$id")
    # Ship the exact normalized lock that was built, not the full parent
    # workspace lock (which would require updates on a fresh extraction).
    "$tool" source --root "$work/check" --manifest "$work/check/Cargo.toml" "${paths[@]}" --out "$archive"
  done
  rm -rf "$work"
}

unpublished() {
  local dist=$1 previous=$2 id v; shift 2
  for id in "$@"; do
    # The exact version: a pattern would also match ids that go on with a digit
    # (hyperx-alloy-origins and hyperx-alloy-origins-60-65).
    v=$(version "$id")
    if [ ! -e "$previous/freergb-module-$id-$v-source.zip" ]; then echo "$id"; continue; fi
    echo "::notice::$id $v is already published and stays unchanged" >&2
    rm "$dist/freergb-module-$id-$v-source.zip" "$dist/freergb-module-$id-$v"-x86_64-*.zip
  done
}

catalog() {
  local dist=$1 key=$2 pubkey=$3 previous=$4 id v name p url; shift 4
  if [ "$previous" != - ]; then
    # Never continue a catalog that was not signed with the pinned key.
    "$tool" verify --pubkey "$pubkey" --dir "$previous"
    # Modules that left the allowlist leave the catalog, too.
    select_modules all | jq -R . | jq -s . > "$dist/allowed.json"
    jq --slurpfile allowed "$dist/allowed.json" \
      '.modules |= map(select(.id as $id | $allowed[0] | index($id)))' "$previous/catalog.json" > "$dist/catalog.json"
    rm "$dist/allowed.json"
    while IFS= read -r name; do
      cp "$previous/$name" "$dist/$name"
    done < <(jq -r '.modules[] | select(.id as $id | $ARGS.positional | index($id) | not) | (.artifacts[], .source) | .url' \
      "$dist/catalog.json" --args "$@")
  fi
  for id in "$@"; do
    v=$(version "$id")
    local packages=() vendors=()
    for p in "$dist/freergb-module-$id-$v"-x86_64-*.zip; do packages+=(--package "$p"); done
    # Entries without a USB vendor id cannot be matched and are left out; they
    # would only mark further devices of that vendor as "not yet supported".
    while IFS= read -r name; do vendors+=(--vendor "$name"); done < <(info "$id" '.vendors // [] | .[] | select(contains("="))')
    url=$(info "$id" '.origin.url // (if .origin.project == "OpenRGB" then "https://gitlab.com/CalcProgrammer1/OpenRGB" else empty end)')
    [ -n "$url" ] || die "$id: module-info.json has no origin.url"
    FREERGB_CATALOG_DATE=${FREERGB_CATALOG_DATE:-$(date -u +%F)} "$tool" add --catalog "$dist/catalog.json" \
      --name "$(info "$id" .name)" "${packages[@]}" --source-package "$dist/freergb-module-$id-$v-source.zip" \
      --origin-project "$(info "$id" .origin.project)" --origin-url "$url" \
      --origin-commit "$(info "$id" .origin.commit)" "${vendors[@]}"
  done
  "$tool" sign --key "$key" --catalog "$dist/catalog.json"
  "$tool" verify --pubkey "$pubkey" --dir "$dist"
}

command=${1:-}; shift || true
case $command in
  select) select_modules "$@" ;;
  tables) check_tables "$@" ;;
  pack) pack "$@" ;;
  source) source_archives "$@" ;;
  unpublished) unpublished "$@" ;;
  catalog) catalog "$@" ;;
  *) die "unknown command '$command'" ;;
esac
