# DiskDump 0.4.2 (experimental)

**2026-12-12** Integrated 0.4.2 at cc0ddb0. Windows 41/41 and Linux 34/34 passed. Windows provider dry-run passed without writes. Lite is a draft. Full is for laboratory evaluation only. See [release record](docs/RELEASE-042.md) and [active roadmap](ROADMAP.md#approved-active-roadmap--2026-12-12-supersedes-prior-sequencing). Older status notes below are historical.

Portable Rust disk imaging, cloning and recovery tool. Experimental; not for production. Regular-file backup/restore on Windows and Linux; Windows lab-only offline and VSS online clone, whole-disk DDR v3 backup/restore for the restricted GPT system layout described below. Physical writes require explicit confirmation and a disposable offline target. Do not change production disk flags. A privileged concurrent change remains outside the consistency guarantee.

**Recovery audit branch:** DDR v3 finalization now waits for post-capture EFI/GPT checks and VSS cleanup; failed captures before that point lack the required digest. Smart reads preserve every cluster intersecting the last MiB. See [audit findings and unresolved safety gaps](docs/RECOVERY-AUDIT.md) and [lab protocol](docs/LAB-TESTS.md). Synthetic recovery passed on Windows/Linux. The operator reports DDR v3 restore and isolated boot with only the restored disk in another XCP-ng VM, using the earlier 0.4.0 executable (SHA256 recorded in the lab notes). Capture/readback logs and lab validation of this corrected branch remain pending. The executable version stays 0.4.0: identify test binaries by commit and SHA256.

**Developer/Codex handoff:** [AGENTS.md](AGENTS.md), [PROJECT-STATE.md](PROJECT-STATE.md), [ROADMAP.md](ROADMAP.md), [lab validation](docs/LAB-TESTS.md). Baseline 0.4.0 CI passed Windows 17/17 and Linux 15/15; DDR v3 recovery and boot now reported by the operator (see lab evidence and limitations). Historical sections below describe earlier versions.
 
```
diskdump list
diskdump inspect C:
diskdump dump test.img test.ddr
diskdump verify test.ddr
diskdump info test.ddr
diskdump restore test.ddr restored.img
diskdump read test.ddr 0 4096 first-sector.bin
```
Windows inspect reports filesystem, volume size/free space, partition layout and advisory NTFS supported minimum size. It is not an allocation bitmap or a snapshot. Physical capture: from elevated PowerShell, use `diskdump dump diskN backup.ddr --offline` only for a disposable already offline/read-only non-system disk, replacing N after checking identity. A Windows disk may reject raw access while offline; fail closed. Linux: `sudo diskdump dump /dev/sdX backup.ddr --offline` only for a disposable unmounted kernel-read-only disk. Outputs must not exist; failures may leave partial files. Keep all inputs stable. DDR v1 remains compatible. VSS, NTFS smart capture, persistent index, resume and shrink are pending. Portable packages in Actions. 


**0.4.1 candidate:** see [Virtual Disk Engine](docs/VIRTUAL-DISKS.md) for VHD/VHDX dump, DDR export and native read-only mount. Requires optional trusted qemu-img for conversion; uses sparse RAW staging, no intermediate DDR. No automatic resize. CI/lab status tracked in PROJECT-STATE.md.

## Read-only Windows analysis (elevated PowerShell)
`diskdump bitmap C:` reads the NTFS allocation bitmap with FSCTL_GET_VOLUME_BITMAP, reports cluster counts and last allocated LCN. Live results are advisory, not consistent snapshots. `diskdump plan disk0 --size 75GiB` estimates a fixed-offset layout using NTFS SizeMin and preserves other partitions at full size; it does not relocate partitions or guarantee shrink success. Units GB and GiB differ. Inspect now reports the original minimum-size error. VSS and smart capture remain pending.

## VSS diagnostic (Windows, elevated PowerShell, disposable lab VM)
Run `diskdump vss check` to list services, writers, providers and shadow storage. Inspect writer status manually. Run `diskdump vss test C: --confirm-snapshot` only after checking available shadow storage. Creates one temporary Win32_ShadowCopy ClientAccessible snapshot (no writer coordination), reads its NTFS boot sector and bitmap, and removes only its own snapshot ID, verifying removal. This is not a backup or a guarantee of application consistency. Creation may consume shadow storage and existing provider policies may purge older snapshots under pressure. No changes to storage limits are made. Hard termination/power loss or creation response failure can leave a snapshot; inspect `vssadmin list shadows` and the logged ID; never delete all snapshots. If raw snapshot access is unsupported the test fails and attempts cleanup. Do not run on production. See experimental online volume capture below.

## Experimental online smart volume capture
Elevated PowerShell on a disposable lab VM: `diskdump dump C: D:\windows.ddr --online --smart`. D: must be on a separate local physical/virtual disk, not another partition of the source disk. The destination directory must exist and the file must not exist. No UNC/network support in this version. Check shadow storage and destination free space first. This captures a single NTFS volume from a ClientAccessible VSS snapshot (no writer coordination), not a bootable whole disk. Free clusters are represented as zero except mandatory first/last MiB and trailing sectors. DDR v2 includes bitmap and persistent record offsets. Full verification and cleanup follow capture. Restore writes only a new regular RAW file, not a physical disk. No resizing, application-consistency guarantee, encryption, or production use. Failed capture may leave a partial file; hard termination may leave a snapshot. Verify and restore remain compatible with DDR v1.

## 0.3.4 hotfix
Extended DASD read is enabled only on the read-only VSS snapshot handle. The final MiB is probed before writing the archive. Any failure aborts with offset/length diagnostics; no missing sector is silently zero-filled. Failed 0.3.3 archives are incomplete and must not be restored or resumed. Use a new filename for retesting.

## 0.3.5 performance and progress
`diskdump dump C: E:\\windows.ddr --online --smart --level 3 --threads 4` (use an existing destination on a separate disk). Level 1..19, default 3; threads 0=auto (up to 8), explicit 1..16. DDR v1 and v2 use bounded batches of independent 4 MiB blocks with parallel compression/hash, sequential input and ordered output. Memory grows with worker count and compression level. Capture and full verification display phase-local elapsed time, ETA and logical throughput. Flush and VSS cleanup are separately labeled; total elapsed includes all phases. Verification remains sequential and mandatory for online smart capture; snapshot is released before verification. ETA is estimated, not a guarantee of overall completion. Format unchanged.

## 0.3.6 pipeline and restore
Capture and verification use a reader, Rayon transform stage and ordered writer with two queues of one batch each. Each batch holds up to the configured worker count of 4 MiB blocks; several batches may be in flight. High compression levels increase memory use. `verify image.ddr --threads 4` and `restore image.ddr restored.img --threads 4 --sparse` support DDR v1/v2. Sparse restore skips zero 64 KiB ranges in a new file and preserves exact logical length; Windows requires sparse support, Linux allocation depends on filesystem. Restore still performs full verification before writing and again during extraction. `read image.ddr 0 4096 sector.bin --fast` uses the DDR v2 footer index and checks selected block hashes and record bounds only, not the global digest or unread blocks; use normal read or verify for full integrity. No format change. No production or bootability claims.

## 0.3.7 experimental offline clone (Windows VM lab only)
Use a separate helper Windows VM, attach a disposable source copy of the powered-off guest and an entirely blank uninitialized RAW target virtual disk. Source must already be offline/read-only, target offline/writable, both non-system/non-boot, matching sector geometry, distinct persistent IDs and recognized virtual models. No automatic disk state changes. `diskdump clone disk1 disk2 --dry-run` validates layout and prints confirmation token; `diskdump clone disk1 disk2 --offline --confirm TOKEN` destructively writes the target. Check disk identity independently in hypervisor and Windows first. Target must be at least source size. GPT larger destination relocates backup table/header, recalculates CRCs, zeros old backup and additional space; partitions unchanged. MBR basic primary partitions only. Full destination readback and layout validation; no boot guarantee. Never attach original and clone online together; IDs are retained. Windows providers may reject exclusive offline raw handles; abort rather than bypass. Physical model checks are heuristic, not proof of virtualization. No production, online clone, shrink or partition-only restore. Source filesystem/application consistency depends on clean shutdown. BitLocker and multi-disk boot are not validated; use only basic unencrypted single-disk guests. Test only disposable copies.

## 0.3.8 experimental hot clone (disposable Windows VM only)
`diskdump clone disk0 disk3 --online --overwrite --prepare-target --dry-run` inventories both disks, reports blockers, validates a restricted GPT layout and prints a confirmation token only if preflight passes. Repeat without `--dry-run`, adding `--confirm TOKEN`, to authorize irreversible overwrite and target offlining. `--prepare-target` is optional if target is already offline; `--overwrite` permits existing partitions. The source is never opened for writing. Only recognized virtual disk models, single running system disk with exactly EFI FAT32/MSR/unencrypted NTFS system volume, 512-byte sectors, and equal/larger target are supported online. BitLocker cmdlet must be available and report FullyDecrypted. No recovery/multiple data partitions or multi-disk boot. NTFS copied in full from ClientAccessible VSS, without writer coordination; EFI/GPT captured and compared before/after, not atomic with NTFS; MSR and gaps zero-filled. No smart/resize yet. Destination is left offline, even on failure after preparation; no automatic rollback. Do not use a target containing any needed data, running workloads, pagefiles or VSS storage. No boot guarantee; detach target and test in isolated UEFI VM with original disconnected. Source VSS can consume storage and affect existing snapshots. Do not run during updates or partition changes. Provider may reject offline exclusive handles; fail closed.

## 0.3.9 smart clone
Add `--smart` to online clone to reuse the snapshot NTFS allocation map and selective reader. Free clusters are written as zeros, with essential edge regions retained; destination is still fully written and read back. Raw clone stages overlap through bounded queues. `--resize` requests a larger-disk expansion plan only: actual NTFS expansion is deferred until the cloned system is booted alone, because bringing duplicate GPT IDs online with the original is unsafe. No smaller-disk support yet. Existing target confirmation token binds smart and resize flags. Lab validation required.

## 0.4.0 whole-disk archive and recovery
`diskdump dump disk0 E:\\system.ddr --online --smart` creates DDR v3 for the supported running GPT/EFI/MSR/NTFS system layout. The backup destination must be a different local disk. DDR v3: magic DDR00003, little-endian u64 logical disk size and sector size (512), sequential 4 MiB records (u32 compressed size, 32-byte BLAKE3 plaintext digest, ZSTD bytes or zero record), final BLAKE3 of header and reconstructed bytes. No persistent index yet; full verification builds a bounded in-memory index. `verify`/`info` validate archive and layout; `restore image.ddr disk3 --overwrite --prepare-target --dry-run` verifies entire archive and prints identity/digest-bound token. Repeat without dry-run and with `--confirm TOKEN` only on a disposable target. Backup cannot reside on target. Same/larger disks only, no automatic partition expansion, no shrink. Target remains offline; original must be disconnected before boot. DDR v1/v2 are not accepted for physical recovery; file restoration stays supported. ClientAccessible VSS without writer coordination and separately sampled EFI are not application-atomic. Failed backup may leave a file; do not trust unless capture completed successfully. Windows and Linux CI passed after the Windows entrypoint signature fix; DDR v3 restore and boot in another XCP-ng VM reported by the operator on 2026-12-08; binary identity, raw logs and isolation details pending.

## 0.4.0 safety consolidation branch

Archive disk ownership is checked through retained file handles and native volume extents. Clone/restore bind raw handles to serial/number/length and reject unknown or conflicting pagefile, crash dump and VSS dependencies, including in dry-run. Backup directories are pinned during capture, and archive verification retains the output handle. Missing device serials, spanning volumes and unresolved dependencies are unsupported and fail closed. Tokens from earlier builds are not reusable. These new native checks require Windows lab/provider validation; no production guarantee is implied.

`vss check` now uses CIM for shadowstorage: a successful empty list is reported normally, while query failures still abort. No automatic VSS configuration or disk-state changes are made by inventory. See [current state](PROJECT-STATE.md), [audit](docs/RECOVERY-AUDIT.md) and [shared smaller-disk design](docs/SMALLER-DISKS.md).

Corrected DDR capture/restore (7a0eead) and boot with only the restored disk were explicitly confirmed by the operator using the new F: backup. The later safety build 0914413 passed [Windows/Linux CI](https://github.com/pastrello/diskdump/actions/runs/48200301103); its native identity/dependency checks still require lab validation. See PROJECT-STATE.md for current evidence and binary identities.

### Built-in help (0.4.1 candidate)
`diskdump --help` lists commands; `diskdump <command> --help` describes options and examples. Use `diskdump help qemu` or `diskdump qemu` for Windows/Linux setup and `diskdump qemu --check` to resolve and test the configured executable. The check is read-only and does not install anything. Existing VHD/VHDX mounting does not require QEMU. On Windows use the x64 download linked from https://www.qemu.org/download/; Debian/Ubuntu use `sudo apt install qemu-utils`; Rocky/Alma/Fedora use `sudo dnf install qemu-img` (enabled distribution repositories). Explicit DISKDUMP_QEMU_IMG takes precedence over PATH. See the built-in guide for commands.

## 0.4.2 candidate — Portable & Native Mount
See [portable package and native DDR mounting](docs/PORTABLE-NATIVE-MOUNT.md). QEMU executable discovery now checks tools/qemu relative to DiskDump. A local MSYS2 UCRT64 script assembles a Full ZIP and checks dependencies; public Full distribution is gated on exact source/license review. Linux direct DDR v2/v3 read-only NBD via private Unix socket needs no QEMU or staging image. Real kernel mount and Windows packaging pending validation; native Windows DDR/WinSpd is not implemented. Existing native VHD/VHDX mount remains. No changes to physical writes or source shrinking.

## Direct DDR conversion — 0.4.2 candidate
Default DDR v2/v3 export and Windows DDR mount with --output now stream the verified archive into qemu-img using read-only NBD, without an intermediate RAW. DDR v2 uses a synthetic MBR prefix and zero padding in memory. Full archive verification precedes conversion; logical size check and a second NBD session compare output sectors to the original DDR before no-overwrite hard-link publication. Only the output-format temporary file exists on the destination. No extra copy. Linux uses a private local Unix socket; Windows binds an ephemeral IPv4 loopback listener only, verifies the connecting client TCP tuple/PID using GetExtendedTcpTable against the launched qemu-img child, and closes the listener before serving. No firewall rules or external network listeners. No TLS; trusted local machine/processes only. Conversion uses one coroutine for bounded cache locality. Explicit --staging-dir or --keep-raw selects the earlier RAW staging mode; do not use them to test the streaming path. No automatic fallback on failure. Direct live Windows disk dump now streams by default; native Windows DDR mount without VHDX remains pending. Linux CI and Windows Full QEMU fixture tests must pass; large Windows lab conversion and mount remain pending. Do not assume the prior 80 GiB failure was confirmed disk exhaustion. Existing Windows VSS and physical write gates unchanged.

2026-12-12 audit update: Windows 39/39 with QEMU 11.1.4. See [release review](docs/RELEASE-042.md) for the revised candidate, provider dry-run and Full redistribution gates. No stable release yet.

## 0.4.3 development branch — live Windows virtual capture

For supported Windows GPT system disks, dump to VHDX/VHD with --online --smart now streams directly through local read-only NBD. Explicit --online requests VSS creation and requires operator consent. Use a separate disk and a trusted QEMU installation. Conversion and full comparison keep the snapshot alive longer, so monitor shadow storage. --stage-raw explicitly selects the previous sparse RAW route. No automatic fallback. See [validation plan](docs/PLAN-043.md).

## Selective NTFS recovery (0.4.3 development)

The Windows lab operator reported normal Windows boot in a VM after restoring an 80 GiB DDR v4 image to an equal-sized virtual disk. See [test scope and limitations](docs/LAB-TESTS.md).

Use a trusted local DDR v2 volume or DDR v3/v4 disk. No QEMU, driver, snapshot or virtual disk is needed. V2 and v3 verify the entire archive before browsing. V4 checks its index and accessed blocks. Run verify for a full scan. Use a separate argument for the path inside the backup.

    diskdump partitions backup.ddr
    diskdump ls backup.ddr /Users
    diskdump cp backup.ddr /Windows/System32/drivers/etc/hosts recovered-hosts.txt

Add --partition 3 to ls or cp to select partition 3 when there are multiple NTFS volumes. V2 uses partition 1. The destination must be a new filename in an existing private local directory. Only the unnamed file contents are recovered, without ACLs, alternate streams or timestamps. No recursive copy, reparse traversal, EFS, compressed, sparse or partially initialized files. Treat extracted files as untrusted. The archive digest checks integrity, not authorship.

## Fast recovery in the 0.4.3 development build

New Windows online whole-disk DDR captures use v4. Older binaries cannot read it. Keep legacy backups. Run **diskdump reindex old.ddr new.ddr** to upgrade a verified v3 or rebuild a v4 index in a new file without recompression. No in-place changes. Allow space for another backup. Missing or damaged v4 indexes trigger a warning and full sequential verification before recovery. See [DDR v4](docs/DDR4-DRAFT.md).

### Read-only smaller disk estimate (development)

    diskdump plan-ddr backup.ddr --size 75GiB

Fully verifies a v3/v4 disk archive and estimates the last partition reduction for a smaller GPT disk. UNPROVEN means geometry only. No target, VSS or filesystem changes. See [limits](docs/SMALLER-DISKS.md). Existing Windows plan diskN --size remains available.
