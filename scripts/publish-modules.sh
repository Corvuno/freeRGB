#!/usr/bin/env bash
# Uploads a verified module release to the GitHub release "modules"
# (.github/workflows/modules.yml, publish step). Needs gh, jq and GITHUB_REPOSITORY.
#
#   publish-modules.sh <dist-dir>
#
# Installed apps read this release at any time, so files in use are never
# replaced: new packages go first, then the catalog changes by renaming. An app
# that asks during the renames finds no catalog and keeps its cached one; it
# never sees a catalog with the wrong signature or missing packages. Packages that
# this run replaces stay for apps that still hold the old catalog; the next run
# removes them.
set -euo pipefail
dist=$1
limit=450
grace=${CATALOG_GRACE_SECONDS:-120}
repo=repos/$GITHUB_REPOSITORY
work=$(mktemp -d)

die() { echo "::error::$*" >&2; exit 1; }
release=$(gh release view modules --json databaseId --jq .databaseId)
# id, name and SHA-256 of every file in the release.
refresh() {
  gh api --paginate "$repo/releases/$release/assets?per_page=100" \
    --jq '.[] | [.id, .name, (.digest // "")] | @tsv' > "$work/assets"
}
asset() { awk -F'\t' -v n="$1" -v c="$2" '$2 == n { print $c }' "$work/assets"; }
rename() { gh api -X PATCH "$repo/releases/assets/$1" -f name="$2" --silent; }
remove() { [ -z "$1" ] || gh api -X DELETE "$repo/releases/assets/$1" --silent; }

refresh
# Left over from an interrupted run: bring the old catalog back first.
for name in catalog.json.sig catalog.json; do
  if [ -n "$(asset "old-$name" 1)" ]; then
    if [ -z "$(asset catalog.json 1)" ]; then
      remove "$(asset "$name" 1)"
      rename "$(asset "old-$name" 1)" "$name"
    else
      remove "$(asset "old-$name" 1)"
    fi
  fi
done
for name in catalog.json.sig catalog.json; do remove "$(asset "next-$name" 1)"; done
refresh

# Packages that the live catalog no longer names: replaced by an earlier run, or
# uploaded by a run that stopped before its catalog went live.
if [ -n "$(asset catalog.json 1)" ]; then
  gh release download modules --pattern catalog.json --dir "$work/live"
  jq -r '.modules[] | (.artifacts[], .source) | .url' "$work/live/catalog.json" | tr -d '\r' > "$work/named"
  [ -s "$work/named" ] || die "The live catalog names no packages"
  while IFS=$'\t' read -r id name _; do
    case $name in
      freergb-module-*.zip) grep -qxF -- "$name" "$work/named" || { echo "removing $name"; remove "$id"; } ;;
    esac
  done < "$work/assets"
  refresh
fi

upload=()
for file in "$dist"/freergb-module-*.zip; do
  name=${file##*/}
  if [ -z "$(asset "$name" 1)" ]; then upload+=("$file"); continue; fi
  digest=sha256:$(sha256sum "$file" | cut -d' ' -f1)
  [ "$(asset "$name" 3)" = "$digest" ] || die "$name is in the release with other contents"
done
# freeRGB up to 0.1.0-beta.9 reads at most 1 MiB of release metadata (about 570
# files) when it looks for app updates and finds none beyond that. Two more
# files exist while the catalog changes.
count=$(($(grep -vcE $'\tcatalog\\.json(\\.sig)?\t' "$work/assets" || true) + ${#upload[@]} + 2))
[ "$count" -le "$limit" ] || die "The modules release would hold $count files (limit $limit); publish fewer modules at once"
if [ "$count" -gt 350 ]; then echo "::warning::The modules release holds $count files; the next run removes replaced packages"; fi

if [ "${#upload[@]}" -gt 0 ]; then gh release upload modules "${upload[@]}"; fi
for name in catalog.json.sig catalog.json; do cp "$dist/$name" "$work/next-$name"; done
gh release upload modules "$work/next-catalog.json.sig" "$work/next-catalog.json"
refresh
# Everything the new catalog needs is there with the right contents.
for file in "$dist"/freergb-module-*.zip "$work"/next-catalog.json*; do
  digest=sha256:$(sha256sum "$file" | cut -d' ' -f1)
  [ "$(asset "${file##*/}" 3)" = "$digest" ] || die "${file##*/} was not uploaded correctly"
done

old_catalog=$(asset catalog.json 1)
old_signature=$(asset catalog.json.sig 1)
# The catalog leaves first and returns last, so it always has its signature.
if [ -n "$old_catalog" ]; then rename "$old_catalog" old-catalog.json; fi
if [ -n "$old_signature" ]; then rename "$old_signature" old-catalog.json.sig; fi
rename "$(asset next-catalog.json.sig 1)" catalog.json.sig
rename "$(asset next-catalog.json 1)" catalog.json
# An app that listed the release just before still downloads the old pair by id.
if [ -n "$old_catalog$old_signature" ]; then sleep "$grace"; fi
remove "$old_catalog"
remove "$old_signature"
echo "modules release: $count files, ${#upload[@]} new packages, catalog sequence $(jq .sequence "$dist/catalog.json")"
