# DiskDump 0.3.2 (experimental)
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
Run `diskdump vss check` to list services, writers, providers and shadow storage. Inspect writer status manually. Run `diskdump vss test C: --confirm-snapshot` only after checking available shadow storage. Creates one temporary Win32_ShadowCopy ClientAccessible snapshot (no writer coordination), reads its NTFS boot sector and bitmap, and removes only its own snapshot ID, verifying removal. This is not a backup or a guarantee of application consistency. Creation may consume shadow storage and existing provider policies may purge older snapshots under pressure. No changes to storage limits are made. Hard termination/power loss or creation response failure can leave a snapshot; inspect `vssadmin list shadows` and the logged ID; never delete all snapshots. If raw snapshot access is unsupported the test fails and attempts cleanup. Do not run on production. No online dump yet.
