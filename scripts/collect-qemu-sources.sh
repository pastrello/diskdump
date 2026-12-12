#!/usr/bin/env bash
# Gather exact source archives from the MSYS2 sync metadata for the DLL owners.
set -euo pipefail
[[ $# == 2 ]] || { echo "Usage: collect-qemu-sources.sh PACKAGES.txt NEW_DIRECTORY" >&2; exit 1; }
manifest=$1
out=$2
db=/var/lib/pacman/sync/ucrt64.db
mkdir -- "$out"
cp -- "$manifest" "$out/PACKAGES.txt"
entries=$(bsdtar -tf "$db")
printf 'Binary package\tVersion\tSource archive\tURL\n' > "$out/SOURCE-MAP.tsv"
while read -r owner version rest; do
    [[ "$owner" == mingw-w64-ucrt-x86_64-* ]] || continue
    plain=$(printf '%s' "$version" | sed 's/^[0-9]*://')
    entry=$(printf '%s\n' "$entries" | awk -v a="$owner-$version/desc" -v b="$owner-$plain/desc" '$0==a || $0==b')
    [[ -n "$entry" ]] || { echo "Missing exact sync metadata: $owner $version" >&2; exit 1; }
    desc=$(bsdtar -xOf "$db" "$entry")
    base=$(printf '%s\n' "$desc" | awk '$0=="%BASE%"{getline;print;exit}')
    actual=$(printf '%s\n' "$desc" | awk '$0=="%VERSION%"{getline;print;exit}')
    [[ "$actual" == "$version" && "$base" =~ ^[A-Za-z0-9_.+-]+$ && "$plain" =~ ^[A-Za-z0-9_.+~-]+$ ]] || { echo "Invalid source metadata: $owner" >&2; exit 1; }
    file="$base-$plain.src.tar.zst"
    url="https://repo.msys2.org/mingw/sources/$file"
    if [[ ! -f "$out/$file" ]]; then
        curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' --output "$out/$file" "$url"
        listing=$(bsdtar -tf "$out/$file")
        printf '%s\n' "$listing" | grep -E '(^|/)PKGBUILD$' >/dev/null || { echo "No build recipe in $file" >&2; exit 1; }
        printf '%s\n' "$listing" > "$out/$file.contents.txt"
    fi
    printf '%s\t%s\t%s\t%s\n' "$owner" "$version" "$file" "$url" >> "$out/SOURCE-MAP.tsv"
done < "$manifest"
[[ $(wc -l < "$out/SOURCE-MAP.tsv") -gt 1 ]]
(cd "$out"; sha256sum *.src.tar.zst > SHA256SUMS.txt)
