#!/usr/bin/env bash
# Print a markdown results matrix (step x distro) from run.sh output.
# Usage: scripts/portability/matrix.sh [RESULTS_DIR]
set -euo pipefail
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
DIR="${1:-${PORTABILITY_RESULTS:-$HERE/../../target/portability}}"
mapfile -t distros < <(find "$DIR" -mindepth 2 -maxdepth 2 -name steps.tsv -printf '%h\n' | xargs -r -n1 basename | sort)
[ "${#distros[@]}" -gt 0 ] || { echo "no results in $DIR" >&2; exit 1; }
mapfile -t steps < <(for d in "${distros[@]}"; do cut -f1 "$DIR/$d/steps.tsv"; done | awk '!seen[$0]++')
printf '| step |'; printf ' %s |' "${distros[@]}"; printf '\n|---|'; printf -- '---|%.0s' "${distros[@]}"; printf '\n'
for s in "${steps[@]}"; do
    printf '| %s |' "$s"
    for d in "${distros[@]}"; do
        r="$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$DIR/$d/steps.tsv")"
        printf ' %s |' "${r:--}"
    done
    printf '\n'
done
