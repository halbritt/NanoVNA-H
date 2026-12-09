#!/usr/bin/env bash
# Extract and verify a read-only copy of the later-C reference commit (4837afc)
# under $HOME/.cache (never /tmp). Prints its absolute path.
# Separate from rust/checks/c-baseline (which remains pinned at cb6427c).
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "pin-source: $*" >&2; exit 1; }
[ $# -eq 0 ] || die "usage: pin-source.sh"

# shellcheck disable=SC2046
unset $(git rev-parse --local-env-vars)

commit=$(awk '$1 == "commit" { print $2 }' "$here/c-4837afc.pin")
tree=$(awk '$1 == "tree" { print $2 }' "$here/c-4837afc.pin")
expected_listing=$(awk '$1 == "listing" { print $2 }' "$here/c-4837afc.pin")
[[ $commit =~ ^[0-9a-f]{40}$ && $tree =~ ^[0-9a-f]{40}$ && $expected_listing =~ ^[0-9a-f]{64}$ ]] \
    || die "c-4837afc.pin must name commit, tree and listing hashes"

if [ -n "${NANOVNA_C_4837AFC_REPOSITORY:-}" ]; then
    repository=$(git -C "$NANOVNA_C_4837AFC_REPOSITORY" rev-parse --absolute-git-dir) \
        || die "NANOVNA_C_4837AFC_REPOSITORY is not a git repository: $NANOVNA_C_4837AFC_REPOSITORY"
else
    repository=$(git -C "$here" rev-parse --absolute-git-dir) \
        || die "$here is in no git repository; set NANOVNA_C_4837AFC_REPOSITORY"
fi
[ "$(git --git-dir="$repository" rev-parse --verify --quiet "$commit^{tree}")" = "$tree" ] \
    || die "commit $commit is not in $repository or tree does not match $tree"

parent=${NANOVNA_C_4837AFC_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/build/nanovna-rust-port/c-4837afc}
parent=$(realpath -m -- "$parent")
for cleaned in /tmp /var/tmp; do
    cleaned=$(realpath -m -- "$cleaned")
    case "$parent/" in "$cleaned"/*) die "cache must not be under $cleaned: $parent" ;; esac
done
dir=$parent/$commit
[ ! -L "$dir" ] || die "$dir is a symbolic link"

found() {
    local list files
    list=$(cd "$1" && find . -printf '%y\t%m\t%P\n')
    files=$(printf '%s\n' "$list" | awk -F'\t' '$1 == "f"')
    {
        printf '%s\n' "$list" | awk -F'\t' '$1 != "f" {
            kind = $1 != "d" ? "not-a-file" : $2 ~ /^(555|550|500)$/ ? "dir" : "dir-with-mode-" $2
            print kind, $3 == "" ? "." : $3
        }'
        [ -z "$files" ] || paste <(printf '%s\n' "$files" | cut -f2) \
              <(printf '%s\n' "$files" | cut -f3 | (cd "$1" && git --git-dir=/dev/null hash-object --no-filters --stdin-paths)) \
              <(printf '%s\n' "$files" | cut -f3) \
            | awk -F'\t' '{
                mode = $1 ~ /^(444|440|400)$/ ? "100644" : $1 ~ /^(555|550|500)$/ ? "100755" : "file-with-mode-" $1
                print mode, $2, $3
              }'
    } | LC_ALL=C sort
}

verify() {
    local digest
    digest=$(found "$1" | sha256sum | cut -d' ' -f1)
    [ "$digest" = "$expected_listing" ] \
        || die "$1 listing digest is $digest, expected $expected_listing for $commit"
}

new=
discard() {
    [ -z "$new" ] || [ ! -e "$new" ] || { chmod -R u+w "$new" 2>/dev/null || true; rm -rf "$new"; }
    new=
}
trap discard EXIT

if [ ! -d "$dir" ]; then
    mkdir -p "$parent"
    new=$(mktemp -d "$parent/$commit.new.XXXXXXXX")
    git --git-dir="$repository" archive --format=tar "$commit" | tar -x -C "$new"
    chmod -R a+rX,a-w "$new"
    verify "$new"
    mv -T "$new" "$dir" 2>/dev/null || [ -d "$dir" ] || die "cannot place $dir"
    discard
fi
verify "$dir"
printf '%s\n' "$dir"
