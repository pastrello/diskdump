#!/usr/bin/env bash
# Assemble a local portable Windows ZIP from installed, verified MSYS2 UCRT64 packages.
# Optional third argument collects exact MSYS2 source archives for review.
# Public releases still require complete corresponding-source/license review.
set -euo pipefail
die(){ printf 'Error: %s\n' "$*" >&2; exit 1; }
[[ $# == 2 || $# == 3 ]] || die "Usage (UCRT64 shell): bash scripts/package-full.sh /path/diskdump.exe /path/diskdump-full.zip [source-directory]"
[[ ${MSYSTEM:-} == UCRT64 && ${MINGW_PREFIX:-} == /ucrt64 ]] || die "Use an MSYS2 UCRT64 shell"
for c in objdump pacman bsdtar sha256sum cygpath realpath; do command -v "$c" >/dev/null || die "Missing tool: $c"; done
src=$(realpath "$1")
out=$(realpath -m "$2")
[[ -f "$src" && "$out" == *.zip && ! -e "$out" && ! -L "$out" ]] || die "Require existing diskdump.exe and new .zip output"
[[ -d "$(dirname "$out")" ]] || die "Output directory must exist"
sources=""
if [[ $# == 3 ]]; then
    sources=$(realpath -m "$3")
    [[ ! -e "$sources" && ! -L "$sources" ]] || die "Source directory must not exist"
fi
prefix=/ucrt64
qemu=$prefix/bin/qemu-img.exe
[[ -f "$qemu" ]] || die "Install mingw-w64-ucrt-x86_64-qemu-image-util using pacman"
winroot=$(cygpath -u "${SYSTEMROOT:-${SystemRoot:-C:\\Windows}}")
stage=$(mktemp -d "$(dirname "$out")/.diskdump-bundle.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
pkg=$stage/package
tools=$pkg/tools/qemu
mkdir -p "$tools/licenses"
cp -- "$src" "$pkg/diskdump.exe"
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cp -- "$repo/README.md" "$repo/docs/FORMAT.md" "$repo/docs/PORTABLE-NATIVE-MOUNT.md" "$pkg/"
cp -- "$qemu" "$tools/qemu-img.exe"
declare -A seen=() owners=()
queue=(qemu-img.exe)
while (( ${#queue[@]} )); do
    name=${queue[0]}
    queue=("${queue[@]:1}")
    key=${name,,}
    [[ ! ${seen[$key]+x} ]] || continue
    seen[$key]=1
    owner=$(pacman -Qoq "$prefix/bin/$name")
    [[ -n "$owner" && "$owner" != *$'\n'* ]] || die "Unknown package owner: $name"
    owners["$owner"]=1
    imports=$(objdump -p "$tools/$name")
    while IFS= read -r dll; do
        [[ -n "$dll" ]] || continue
        [[ "$dll" =~ ^[A-Za-z0-9_.+-]+$ && "${dll,,}" == *.dll ]] || die "Unexpected import: $dll"
        if [[ -f "$prefix/bin/$dll" ]]; then
            if [[ ! -f "$tools/$dll" ]]; then cp -- "$prefix/bin/$dll" "$tools/$dll"; fi
            queue+=("$dll")
        elif [[ -f "$winroot/System32/$dll" || "${dll,,}" == api-ms-win-* || "${dll,,}" == ext-ms-win-* ]]; then
            : # Windows system/runtime API; never redistribute system DLLs
        else
            die "Missing dependency: $name -> $dll"
        fi
    done < <(printf '%s\n' "$imports" | awk '/DLL Name:/ {gsub(/\r/,"",$3);print $3}')
done
# The common QEMU package carries notices/data shared across split binaries.
owners[mingw-w64-ucrt-x86_64-qemu-common]=1
manifest=$tools/PACKAGES.txt
printf 'Local assembly from installed MSYS2 UCRT64 packages. Exact versions:\n' > "$manifest"
for owner in $(printf '%s\n' "${!owners[@]}" | sort); do
    pacman -Q "$owner" >> "$manifest"
    pacman -Qi "$owner" >> "$tools/PACKAGE-METADATA.txt"
    listing=$(pacman -Qlq "$owner")
    while IFS= read -r file; do
        [[ "$file" == "$prefix"/share/licenses/* && -f "$file" ]] || continue
        rel=${file#"$prefix/share/licenses/"}
        mkdir -p "$tools/licenses/$owner/$(dirname "$rel")"
        cp -- "$file" "$tools/licenses/$owner/$rel"
    done <<< "$listing"
done
# Version information comes from the binaries actually being shipped.
diskdump_version=$(env -u DISKDUMP_QEMU_IMG PATH="$winroot/System32:$winroot" "$pkg/diskdump.exe" --version | tr -d '\r')
qemu_version=$(env PATH="$winroot/System32:$winroot" "$tools/qemu-img.exe" --version | tr -d '\r')
qemu_package=$(pacman -Q mingw-w64-ucrt-x86_64-qemu-image-util)
printf '%s\n%s\nMSYS2: %s\nGit commit: %s\n' "$diskdump_version" "$qemu_version" "$qemu_package" "$(git -C "$repo" rev-parse HEAD)" > "$pkg/VERSION.txt"
printf '%s\nMSYS2: %s\n' "$qemu_version" "$qemu_package" > "$tools/VERSION.txt"
cat "$pkg/VERSION.txt"
if [[ -n "$sources" ]]; then
    bash "$repo/scripts/collect-qemu-sources.sh" "$manifest" "$stage/sources"
    cp -- "$stage/sources/SOURCE-MAP.tsv" "$tools/SOURCE-MAP.tsv"
    cp -- "$pkg/VERSION.txt" "$stage/sources/VERSION.txt"
fi
cat > "$tools/SOURCE.md" <<'EOF'
# Third-party component provenance
Assembled from installed MSYS2 UCRT64 packages. See VERSION.txt, PACKAGES.txt,
PACKAGE-METADATA.txt and licenses/. When SOURCE-MAP.tsv is present, exact-version
MSYS2 source archives accompany the lab bundle in the same Actions run.
Keep both artifacts together. Complete corresponding-source and license review
is still required before public release.
- https://packages.msys2.org/
- https://github.com/msys2/MINGW-packages
- https://mirror.msys2.org/mingw/sources/
- https://www.qemu.org/
EOF
# Do not rely on the MSYS2 prefix or user's override during the portable smoke test.
env -u DISKDUMP_QEMU_IMG PATH="$winroot/System32:$winroot" "$pkg/diskdump.exe" qemu --check
env PATH="$winroot/System32:$winroot" "$tools/qemu-img.exe" create -f vhdx "$stage/test.vhdx" 8M
env PATH="$winroot/System32:$winroot" "$tools/qemu-img.exe" info -f vhdx "$stage/test.vhdx"
rm -- "$stage/test.vhdx"
dd if=/dev/zero of="$stage/test.raw" bs=1M count=8 status=none
printf DISKDUMP | dd of="$stage/test.raw" bs=1 seek=1048576 conv=notrunc status=none
env PATH="$winroot/System32:$winroot" "$tools/qemu-img.exe" convert -f raw -O vhdx "$stage/test.raw" "$stage/test.vhdx"
env PATH="$winroot/System32:$winroot" "$tools/qemu-img.exe" compare -f raw -F vhdx "$stage/test.raw" "$stage/test.vhdx"
rm -- "$stage/test.raw" "$stage/test.vhdx"
( cd "$pkg"; find . -type f -print0 | sort -z | xargs -0 sha256sum ) > "$stage/SHA256SUMS.txt"
mv -- "$stage/SHA256SUMS.txt" "$pkg/SHA256SUMS.txt"
bsdtar -a -cf "$stage/full.zip" -C "$pkg" .
if [[ -n "$sources" ]]; then
    mkdir -- "$sources" || die "Cannot publish source directory"
    cp -a -- "$stage/sources/." "$sources/"
    (cd "$sources"; sha256sum -c SHA256SUMS.txt)
fi
# Never publish the binary ZIP before the requested source copy succeeds.
ln -- "$stage/full.zip" "$out" || die "Cannot publish ZIP (existing file or unsupported hard links)"
printf 'Local full package: %s\n' "$out"
printf 'Redistribution requires corresponding-source and license review.\n'
