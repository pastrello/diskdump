# DiskDump 0.3.6 (experimental)
Portable Rust disk imaging tool. Not for production. Regular-file dump/restore on Windows and Linux; physical capture restricted to offline, already read-only whole disks. No physical writes, no live system capture, no automatic disk state changes. Windows additionally rejects boot/system disks and checks disk identity and size before and after opening. Do not change production disk flags. A privileged concurrent change remains outside the consistency guarantee.
 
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
