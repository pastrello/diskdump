# Virtual disk engine 0.4.1 (candidate)
Branch derived from fix/ddr-v3-recovery-validation; no merge into main. This increment adds file-only VHDX/VHD creation and native read-only Windows mounting, using QEMU's mature image codec rather than writing an untested disk format or attaching a writable virtual disk to the host. QEMU is an optional external dependency for these new operations only; existing DDR/clone commands do not require it. No automatic installation or network access.

## Prerequisites
Use a trusted qemu-img executable (Windows or Linux), available in absolute PATH or configured via DISKDUMP_QEMU_IMG. Example PowerShell:
~~~powershell
$env:DISKDUMP_QEMU_IMG = 'C:\Program Files\qemu\qemu-img.exe'
& $env:DISKDUMP_QEMU_IMG --version
~~~
Run Windows capture/mount elevated in disposable VM. Use a separate local disk with NTFS/sparse and hard-link support and sufficient free space. Linux exports require sparse/hard-link-capable local filesystem. Temporary RAW occupies allocated data and some metadata; budget for staging plus final image (fixed VHD logical size + 512 bytes). Space allocation is implementation/filesystem dependent. No automatic shrink. File output is published without replacing existing files, only after successful capture/cleanup and comparison. A hard interruption can leave a .diskdump-* staging directory containing sensitive plaintext; inspect and remove only your own abandoned directory manually. No guarantee of secure erasure.

## CLI
~~~powershell
diskdump dump disk0 E:\windows.vhdx --online --smart
diskdump dump disk0 E:\windows.vhd --online --smart --fixed
diskdump export E:\windows-full.ddr E:\windows.vhdx
diskdump export E:\windows-full.ddr E:\windows.vhd --fixed
diskdump mount E:\windows.vhdx --readonly
diskdump unmount E:\windows.vhdx
diskdump mount E:\windows-full.ddr --readonly --output E:\inspect.vhdx
diskdump unmount E:\inspect.vhdx
~~~
Disk number and drive letters are examples; inspect real identity before capture. Direct dump currently requires whole diskN with supported GPT EFI/MSR/NTFS VSS source; no intermediate DDR, with temporary sparse RAW only when --stage-raw is requested. Compression level/threads apply only to DDR, not virtual dump. VHDX defaults dynamic, --fixed optional; VHD always fixed. Export supports verified DDR v3 complete disks and DDR v2 NTFS volume (wrap into new data-only MBR partition at 1 MiB, no system boot guarantee); DDR v1 is untyped and rejected for virtual export. Old restore/read/verify paths unchanged. Mounting a DDR with --output converts first and retains the specified output after unmount. Mount existing VHD/VHDX does not require QEMU; native Mount-DiskImage with ReadOnly, optional --no-drive-letter. Native Windows policy can keep duplicate GPT IDs offline; use isolated helper VM and never force online alongside original. No mounting on Linux in this increment. Do not mount untrusted images on a production machine.

## Verification and scope
Use source/archive integrity checks, source layout validation, qemu-img convert with explicit formats, exact virtual size check, VHD file length check, qemu-img compare of decoded disk content against staging, then no-overwrite publication. VHD requires 1 MiB alignment, <=2040 GiB (conservative limit) and 512-byte sectors; QEMU VPC fixed force_size. These are Azure format prerequisites, not a guarantee of Azure guest compatibility. Guest boot generation, drivers, licensing and Azure provisioning preparation remain separate. VHDX preserves logical capacity; dynamic allocation is not shrink. No new physical writes, no direct DDR virtual driver, no image-level encryption. Capture is still crash-consistent VSS without writer coordination. 
CI adds real QEMU conversions on Linux fixtures (DDR v3 VHD/VHDX, v2 wrapper, existing-file rejection); Windows compile/unit tests, native mounting and actual VSS virtual dump require real VM validation. Test mount data-only DDR v2 first; compare representative file hashes against source backup, unmount, then test v3 in isolated VM, direct VHDX capture, direct fixed VHD and isolated boot. Do not conflate fixture conversions with Windows lab or Azure validation.

References:
- https://www.qemu.org/docs/master/tools/qemu-img.html
- https://www.qemu.org/docs/master/system/images.html
- https://learn.microsoft.com/en-us/azure/virtual-machines/windows/prepare-for-upload-vhd-image
- https://learn.microsoft.com/en-us/azure/virtual-machines/linux/create-upload-generic
- https://learn.microsoft.com/en-us/powershell/module/storage/mount-diskimage
- https://learn.microsoft.com/en-us/powershell/module/storage/dismount-diskimage

### Built-in help (0.4.1 candidate)
`diskdump --help` lists commands; `diskdump <command> --help` describes options and examples. Use `diskdump help qemu` or `diskdump qemu` for Windows/Linux setup and `diskdump qemu --check` to resolve and test the configured executable. The check is read-only and does not install anything. Existing VHD/VHDX mounting does not require QEMU. On Windows use the x64 download linked from https://www.qemu.org/download/; Debian/Ubuntu use `sudo apt install qemu-utils`; Rocky/Alma/Fedora use `sudo dnf install qemu-img` (enabled distribution repositories). Explicit DISKDUMP_QEMU_IMG takes precedence over PATH. See the built-in guide for commands.

## Conversion troubleshooting: space and retry
Windows lab: qemu-img 11.1.0 (v11.1.0-12130-ge470268ff4) located successfully; 80 GiB DDR verified in 3m39s, sparse RAW reconstructed in 21m48s, GPT checked; VHDX conversion failed at logical byte 49702490624 with Invalid argument. Cause not established. Check free space, filesystem and QEMU build before attributing to corruption; RAW and VHDX previously shared destination volume. New export/mount --output flags: --staging-dir EXISTING_DIRECTORY on another volume, --keep-raw (retain completed layout-validated RAW only if later conversion/publication fails, contains plaintext). Space diagnostics show allocated RAW bytes and available destination space before conversion and on QEMU failure; fixed formats enforce minimum capacity, dynamic uses a warning, not an exact allocation estimate. Retained RAW can be reused manually with qemu-img convert -p -m 1 -f raw -O vhdx -o subformat=dynamic,block_state_zero=on SOURCE.raw NEW.vhdx, followed by qemu-img compare -f raw -F vhdx SOURCE.raw NEW.vhdx; require unused output path and exit 0. Never mount partial image. Serial conversion is a diagnostic, not a proven fix. Clean up retained plaintext after use. No automatic retry or physical disk change.

## Direct DDR conversion — 0.4.2 candidate
Default DDR v2/v3 export and Windows DDR mount with --output now stream the verified archive into qemu-img using read-only NBD, without an intermediate RAW. DDR v2 uses a synthetic MBR prefix and zero padding in memory. Full archive verification precedes conversion; logical size check and a second NBD session compare output sectors to the original DDR before no-overwrite hard-link publication. Only the output-format temporary file exists on the destination. No extra copy. Linux uses a private local Unix socket; Windows binds an ephemeral IPv4 loopback listener only, verifies the connecting client TCP tuple/PID using GetExtendedTcpTable against the launched qemu-img child, and closes the listener before serving. No firewall rules or external network listeners. No TLS; trusted local machine/processes only. Conversion uses one coroutine for bounded cache locality. Explicit --staging-dir or --keep-raw selects the earlier RAW staging mode; do not use them to test the streaming path. No automatic fallback on failure. Direct live Windows disk dump now streams by default; native Windows DDR mount without VHDX remains pending. Linux CI and Windows Full QEMU fixture tests must pass; large Windows lab conversion and mount remain pending. Do not assume the prior 80 GiB failure was confirmed disk exhaustion. Existing Windows VSS and physical write gates unchanged.

### Windows mount compatibility — sparse file attributes (2026-12-10)
User confirmed real VHDX mount failure HRESULT 0xc03a001a was caused by SparseFile; clearing it manually resolved mounting. All previous CI/Full runs 48618701363/48618701186 passed, including QEMU 11.1.4 DDR v2/v3 stream conversion and sector comparison on synthetic fixtures. Windows-created VHD/VHDX now normalize the backing file in place before size/content verification and atomic no-overwrite publication, on both streaming and legacy staging/live dump paths. FSCTL_SET_SPARSE clears sparse flag, free space estimate checks potential allocation, file length and attributes rechecked, failure aborts publication. Dynamic virtual allocation remains unchanged; host allocation may grow to file length, not necessarily virtual size. Reject compressed/EFS destinations rather than modifying their settings. Existing images supplied to mount are never modified; actionable attribute error. Mount defaults to eligible drive letters; --no-drive-letter is for inspection, not write protection. Read-only mandatory, never force duplicate disk IDs online. Linux export unaffected; images transferred to Windows may require attribute check there. New regression/CI pending; large archive mount confirmed by user after manual correction, automatic normalization not yet lab-tested.
