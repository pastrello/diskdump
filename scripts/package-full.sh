#!/usr/bin/env bash
# Assemble a local portable Windows ZIP from installed, verified MSYS2 UCRT64 packages.
# Do NOT upload/redistribute the resulting ZIP until corresponding-source and
# license obligations for the exact bundled builds have been reviewed.
set -euo pipefail
die(){ printf 'Error: %s\n' "$*" >&2; exit 1; }
[[ $# == 2 ]] || die "Usage (UCRT64 shell): bash scripts/package-full.sh /path/diskdump.exe /path/diskdump-full.zip"
[[ ${MSYSTEM:-} == UCRT64 && ${MINGW_PREFIX:-} == /ucrt64 ]] || die "Use an MSYS2 UCRT64 shell"
for c in objdump pacman bsdtar sha256sum cygpath realpath; do command -v "$c" >/dev/null || die "Missing tool: $c"; done
src=$(realpath "$1")
out=$(realpath -m "$2")
[[ -f "$src" && "$out" == *.zip && ! -e "$out" && ! -L "$out" ]] || die "Require existing diskdump.exe and new .zip output"
[[ -d "$(dirname "$out")" ]] || die "Output directory must exist"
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
cat > "$tools/SOURCE.md" <<'EOF'
# Third-party component provenance
Locally assembled from signed MSYS2 UCRT64 installed packages. See PACKAGES.txt,
PACKAGE-METADATA.txt and licenses/. The exact corresponding source, including
patches and build scripts, must be made available as required by each license
before redistribution; this local assembly script is not a source-compliance
certificate or a redistribution authorization.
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
( cd "$pkg"; find . -type f -print0 | sort -z | xargs -0 sha256sum ) > "$stage/SHA256SUMS.txt"
mv -- "$stage/SHA256SUMS.txt" "$pkg/SHA256SUMS.txt"
bsdtar -a -cf "$stage/full.zip" -C "$pkg" .
# Atomic no-replace publication, same volume.
ln -- "$stage/full.zip" "$out" || die "Cannot publish ZIP (existing file or unsupported hard links)"
printf 'Local full package: %s\n' "$out"
printf 'Redistribution requires corresponding-source and license review.\n'
