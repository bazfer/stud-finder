#!/usr/bin/env bash
# Prints the licence of every crate linked into the stud-finder binary.
# Usage: scripts/third-party-licenses.sh TARGET
#
# Crates published without a licence file use a copy in licenses/. A crate
# with neither is an error.
set -euo pipefail
cd "$(dirname "$0")/.."

used=$(cargo tree --locked -p sf-cli -e normal --target "$1" --prefix none --format '{p}' |
  awk '{ sub(/^v/, "", $2); print $1 "@" $2 }' | sort -u)

cargo metadata --locked --format-version 1 --filter-platform "$1" |
  jq -r '.packages[] | select(.source) | [.name, .version, .license // "", .manifest_path] | @tsv' |
  sort -u |
  while IFS=$'\t' read -r name version license manifest; do
    grep -qxF "$name@$version" <<<"$used" || continue
    files=$(find "$(dirname "$manifest")" -maxdepth 1 -type f \
      \( -iname 'license*' -o -iname 'licence*' -o -iname 'copying*' -o -iname 'notice*' \) | sort)
    if [ -z "$files" ]; then
      case $name in
        oxc_index | assert-unchecked) files=licenses/$name ;;
        oxc_*) files=licenses/oxc ;;
        ruby-prism | ruby-prism-sys) files=licenses/ruby-prism ;;
        *)
          echo "No licence text for $name $version: add it to licenses/" >&2
          exit 1
          ;;
      esac
    fi
    printf '==== %s %s (%s) ====\n\n' "$name" "$version" "$license"
    while read -r file; do cat "$file"; echo; done <<<"$files"
  done
