# Portable & Native Mount — 0.4.2 candidate

This branch extends feat/virtual-disk-engine and preserves both earlier draft PRs. It is an experimental candidate; CI compilation/protocol tests do not prove real filesystem mounting or Windows packaging.

## Portable Windows QEMU component

DiskDump searches for qemu-img in this order:
1. Explicit absolute DISKDUMP_QEMU_IMG override (invalid override fails, no silent fallback).
2. tools/qemu/qemu-img.exe relative to the running DiskDump executable.
3. Absolute PATH entries.
4. Known Windows Program Files QEMU directories.

Only use trusted executables/folders; the bundled executable is a separate process, not linked QEMU code. Existing DDR operations and Linux native NBD do not require QEMU.

To assemble a full ZIP locally on a Windows packaging workstation, install MSYS2 from https://www.msys2.org/ and open its UCRT64 terminal. Update the package database/system using the official MSYS2 instructions, reopening the terminal if required. Then:

~~~bash
pacman -S --needed mingw-w64-ucrt-x86_64-qemu-image-util mingw-w64-ucrt-x86_64-binutils
cd /c/software/diskdump
bash scripts/package-full.sh /c/software/diskdump/target/release/diskdump.exe /c/software/diskdump-full.zip
~~~

Use a previously built 0.4.2 diskdump.exe (the script does not compile Rust). The script resolves transitive PE DLL imports using objdump, copies files owned by MSYS2 packages, records package versions and metadata/licenses, and smoke-tests QEMU discovery and VHDX creation with the original MSYS2 PATH removed. It publishes a new ZIP only after checks succeed. Full package assembly still requires a Windows lab run; delay-loaded or optional libraries may require additional validation. Installations and downloads are never performed automatically by DiskDump. Extract into a trusted directory; qemu --check should work without setting PATH.

QEMU's GPL and other dependency licenses apply separately. Local ZIP generation does not establish redistribution compliance. Before publishing a public Full package, archive and make available the complete corresponding source of exact bundled builds (including applicable patches/build scripts), verify licenses/notices and dependency provenance, and test clean Windows x64. Do not upload public Full binaries solely on the basis of the links in SOURCE.md. The existing CI Lite package remains independent. The Full portable lab workflow now collects exact-version MSYS2 source archives and uploads them as a companion artifact before the binary ZIP. The ZIP includes VERSION.txt at its root and tools/qemu/VERSION.txt with actual executable version output; PACKAGES.txt, source map, licenses and SHA256 checksums identify the shipped builds. A clean runner must pass QEMU discovery, VHDX creation, conversion and compare. These lab artifacts expire after seven days; preserve both together. A public stable release remains subject to complete source/license review. Update bundled QEMU when required for security fixes.

## Native DDR read-only on Linux (NBD)

Supports DDR v2 NTFS volume (512-byte sectors) and DDR v3 whole disk. Entire archive is verified first; build an in-memory index of offsets and original block digests, then read/decompress blocks on demand with a 4 MiB last-block cache. The file is opened read-only, with a cooperative shared lock (uncooperative or privileged modifications are not prevented); every loaded block checks the original verified digest. No RAW/VHD/VHDX staging, no QEMU dependency, no network listener. The private Unix socket accepts one local client. Do not start as root unless necessary; use a trusted local filesystem and keep backup immutable. Do not mount untrusted filesystems on a production host.

On Debian/Ubuntu install nbd-client. Other distributions need kernel NBD support and a suitable nbd-client package; availability varies (especially RHEL derivatives). Use disposable lab VM. Load NBD only with operator approval:

~~~bash
sudo modprobe nbd max_part=16
lsblk -o NAME,SIZE,RO,TYPE,MOUNTPOINTS
~~~

In terminal 1:
~~~bash
diskdump mount backup.ddr --readonly --socket-dir /tmp/ddr-session
~~~
The socket directory must not exist. The service is foreground and remains until the client disconnects. In terminal 2, confirm /dev/nbd0 is disconnected and unused (otherwise choose another explicitly identified free NBD device). Only attach that device:

~~~bash
sudo nbd-client -c /dev/nbd0
# exit code 1 is disconnected; do not continue on 0 or 2
sudo nbd-client -unix /tmp/ddr-session/ddr.sock /dev/nbd0 -readonly
lsblk -o NAME,SIZE,RO,FSTYPE,MOUNTPOINTS /dev/nbd0
~~~

Confirm RO=1 and identify the actual NTFS partition. DDR v2 is a volume directly at /dev/nbd0; DDR v3 is a disk and typically NTFS is /dev/nbd0p3, but inspect instead of assuming. For NTFS use the available Linux read-only NTFS driver, e.g.:

~~~bash
sudo mkdir -p /mnt/ddr
sudo mount -t ntfs3 -o ro,norecover /dev/nbd0p3 /mnt/ddr
# or for DDR v2 use /dev/nbd0 instead, after confirming type and RO.
~~~

If the NTFS driver refuses a dirty filesystem, do not force recovery or writes. Use a clean isolated copy or a suitable read-only NTFS tool. To detach:
~~~bash
sudo umount /mnt/ddr
sudo nbd-client -d /dev/nbd0
~~~
Never disconnect a device you did not attach. The server normally exits and removes its owned socket/directory; if interrupted, confirm client disconnected and manually remove only the abandoned owned socket/directory. No automatic kernel attachment, detach or driver setup. Native mounting is not a backup boot test. Single connection; no reconnect/persistence/multi-connection or remote TCP. CI runs socket protocol tests including writes rejected and bounds checks, and QEMU client interoperability test in Linux CI. Actual NBD kernel attach, filesystem navigation and file comparison are pending lab validation.

## Windows native DDR — remaining work

Use installed, signed WinSpd driver and SDK, not a new kernel driver. Evaluate exact release/license and support on Windows 11/Server before integrating. Design a user-mode adapter to the shared verified v2/v3 random-access reader; v2 needs synthetic read-only partition container (or volume-aware presentation); use write-protected storage unit, bounded reads, explicit teardown and error reporting, no writes/trim. Test pipe-only interface first, then isolated VM with driver installed by operator. Ensure no duplicate GPT disks brought online alongside original. No driver installation or native Windows DDR mount in this candidate. Windows fallback remains diskdump mount backup.ddr --readonly --output inspect.vhdx (or mount an existing VHDX).

References:
- https://packages.msys2.org/packages/mingw-w64-ucrt-x86_64-qemu-image-util
- https://github.com/NetworkBlockDevice/nbd/blob/master/doc/proto.md
- https://manpages.debian.org/testing/nbd-client/nbd-client.8.en.html
- https://github.com/winfsp/winspd

## Direct DDR conversion — 0.4.2 candidate
Default DDR v2/v3 export and Windows DDR mount with --output now stream the verified archive into qemu-img using read-only NBD, without an intermediate RAW. DDR v2 uses a synthetic MBR prefix and zero padding in memory. Full archive verification precedes conversion; logical size check and a second NBD session compare output sectors to the original DDR before no-overwrite hard-link publication. Only the output-format temporary file exists on the destination. No extra copy. Linux uses a private local Unix socket; Windows binds an ephemeral IPv4 loopback listener only, verifies the connecting client TCP tuple/PID using GetExtendedTcpTable against the launched qemu-img child, and closes the listener before serving. No firewall rules or external network listeners. No TLS; trusted local machine/processes only. Conversion uses one coroutine for bounded cache locality. Explicit --staging-dir or --keep-raw selects the earlier RAW staging mode; do not use them to test the streaming path. No automatic fallback on failure. Direct live Windows disk dump still uses sparse RAW staging; native Windows DDR mount without VHDX remains pending. Linux CI and Windows Full QEMU fixture tests must pass; large Windows lab conversion and mount remain pending. Do not assume the prior 80 GiB failure was confirmed disk exhaustion. Existing Windows VSS and physical write gates unchanged.
