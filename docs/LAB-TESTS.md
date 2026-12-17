# Laboratory validation and handoff

No live VM connection has been configured by this handoff. The operator must provide access through an approved mechanism and identify exact disposable machines/disks. Never put secrets, tokens, machine credentials or production data in this repository. Cloud Codex environment and local Codex with Windows access are distinct: CI can compile Windows, but VSS/raw-disk/boot validation needs an actual Windows VM.

## Read-only first

The 2026-12-08 review and unresolved safety findings are in [RECOVERY-AUDIT.md](RECOVERY-AUDIT.md). Use the reviewed branch binary and record its commit and SHA256, since the version string remains 0.4.0. An optional inventory helper is `scripts/lab-inventory.ps1 -DiskDump C:\lab\diskdump.exe`; it only queries information and prints it. Run it inside the designated VM, never assume the development host is the lab. Keep output outside Git unless carefully redacted.

Before capture/restore, inspect pagefiles, crash/dedicated dump paths and VSS storage associations, including folder mount points. The current application does not fully enforce these dependency checks. Use an ordinary local archive path without reparse points, mounted folders or SUBST. Do not hotplug or reconfigure storage during testing. Unknown ownership/dependencies block the test.
Elevated PowerShell in disposable Windows XCP-ng VM:
```powershell
.\diskdump.exe --version
.\diskdump.exe list
Get-Disk | Format-Table Number,FriendlyName,UniqueId,Size,LogicalSectorSize,PhysicalSectorSize,PartitionStyle,IsOffline,IsReadOnly,IsBoot,IsSystem
Get-Partition | Format-Table DiskNumber,PartitionNumber,DriveLetter,Type,Offset,Size
.\diskdump.exe vss check
```
Record output; identify system disk, separate archive disk, and disposable restore target in both Windows and hypervisor. Example numbers disk0 and disk3 are historical only. E: is an example archive volume on a separate disk, never assume it is correct. Check free space and VSS storage before capture. No automatic state changes in inventory.

## DDR v3 acceptance (0.4.0)

Use two phases: (A) authorized VSS capture with logs and successful cleanup; (B) recovery in a disposable helper Windows VM with only its own OS disk, the archive disk and a blank disposable target. The original guest disk must be absent from phase B, proving archive independence. Record the helper OS disk as protected. Repeat with a second authorized larger target after equal-size recovery passes. Every destructive run requires a fresh inventory and token matching that exact VM/target.

Authorization record (fill actual values, never infer from examples): VM/hypervisor identifier; target disk number plus persistent ID, size and hypervisor disk UUID; backup file path and hosting disk identity; exact operation (offlining if needed and full overwrite); dry-run token; confirmation that the target is disposable, has no required dependencies/data, and the original is detached from recovery/boot. Snapshot creation requires its own explicit consent before phase A. No authorization is requested for unspecified disks.
After explicit authorization for snapshot creation, use a new filename:
```powershell
.\diskdump.exe dump disk0 E:\windows-full-v040.ddr --online --smart --level 3 --threads 8
.\diskdump.exe verify E:\windows-full-v040.ddr --threads 8
.\diskdump.exe info E:\windows-full-v040.ddr
.\diskdump.exe restore E:\windows-full-v040.ddr disk3 --overwrite --prepare-target --dry-run
```
Stop if any command fails, capture did not report success or cleanup failed, or target is not independently confirmed. Before proceeding, operator must confirm exact target ID and destructive action. Never use target holding archive or needed data. Only after that:
```powershell
.\diskdump.exe restore E:\windows-full-v040.ddr disk3 --overwrite --prepare-target --confirm TOKEN
```
Use exact token from matching dry run, not a literal placeholder. Destination should remain offline. Record PASS/readback BLAKE3, elapsed, archive size, source bytes read, snapshot cleanup and actual disk inventory. Detach target, attach to a new isolated VM with matching firmware/controller; original disk disconnected and network isolated. Verify boot, login, filesystem (read-only checks initially), representative file hashes and system/application behavior. Restore must be possible without original disk. Never run production-like domain workloads on clone. Document failure and keep target offline if uncertain.

## Regression matrix
- Corrupt/truncate archive or invalid GPT -> reject before write.
- Wrong confirmation, system target, same source/target, archive on target, sector mismatch, smaller target, non-disposable target -> reject.
- Same-size and larger target -> GPT CRC + full readback + independent boot.
- Verify v1/v2 compatibility and volume-only physical restore rejection.
- Smart versus full comparison on controlled fixture; preserve allocated bytes and boot/tail metadata.
- Future smaller disk: 500 GB/90 GB used to 120 GB; 1 TB/100 GB used to 150 GB where feasible. Use source copy, verify original unchanged and boot restored clone. Fail closed if not feasible.

## Evidence template
Commit / version / CI run / OS and hypervisor / source and target sizes and IDs (redact externally) / commands / capture or restore result / VSS cleanup / partition layout / readback / boot / representative hashes / limitations. Distinguish observed results from proposed tests. Never mark a test passed based only on implementation or CI.

## Operator report: DDR v3 recovery and boot — 2026-12-08

The operator confirmed successful execution of this sequence in the XCP-ng Windows lab (command transcript supplied in chat, not raw output):
```powershell
.\diskdump.exe dump disk0 E:\windows-full-v040.ddr --online --smart --level 3 --threads 8
.\diskdump.exe verify E:\windows-full-v040.ddr --threads 8
.\diskdump.exe restore E:\windows-full-v040.ddr disk3 --overwrite --prepare-target --dry-run
.\diskdump.exe restore E:\windows-full-v040.ddr disk3 --overwrite --prepare-target --confirm TOKEN
```
TOKEN is the placeholder in the reported sequence; its actual value was not supplied. The operator reports that the restored disk was attached to another VM and booted successfully. This is archive-based recovery, not a direct clone. Record as operator-reported success, not independently inspected logs or agent-executed validation.

The operator described these as tests inherited from the earlier ChatGPT session. Exact binary SHA256/commit is unconfirmed; do not attribute this result to corrected commit 7a0eead. Pending: inventory, disk sizes/IDs, capture/cleanup/readback logs, confirmation that the original disk was absent from the boot VM and whether it was absent during restore, representative file hashes and filesystem checks. The report does not close the audit safety findings or validate smaller targets. No new destructive operation is authorized by this report.

## Inventory and isolation clarification — 2026-12-08

Operator confirmed the boot VM had only the restored disk, without the original, and that the tested executable was the earlier 0.4.0 build (not the corrected branch package). The destination was removed before the supplied inventory; its absence is expected and its former number disk3 must not be reused as a current identity.

Reviewed local target/inventory.txt, collected 2026-12-08 14:15:33 UTC. Raw machine/volume identifiers remain outside Git. Inventory binary SHA256: d9f5aef7c41706f77eef556775093c4adaa1ea256364fa8b8f41c71d2305b051. Exact source commit remains unknown.

- Xen HVM guest; disk0 is the running GPT system disk, 80 GiB, logical/physical sectors 512/512. Three partitions: 100 MiB EFI FAT32, 16 MiB MSR, NTFS C: (85,774,565,376 partition bytes).
- E: is NTFS on disk1, a separate 100 GiB disk; approximately 53.77 GiB free at inventory time. F: is NTFS on disk2, another 100 GiB disk. Neither is identified or authorized as a future restore target.
- C: has approximately 4.77 GiB free at inventory time. Pagefile and configured dump/minidump paths are on C:; no dedicated dump path was reported. This is post-test state, not proof of capture-time conditions.
- Listed VSS writers report stable/no errors. No shadow-storage association was returned. `vssadmin list shadowstorage` exited 1 with the localized message that no matching items were found; DiskDump propagated it and the inventory script stopped at `vss check`. Thus disk/partition/volume inventory is useful, but the inventory command did not complete successfully. This alone does not show a backup failure, establish snapshot cleanup or prove a provider malfunction. Review diagnostic handling of empty shadow-storage results without weakening capture error handling.

Evidence now supports operator-reported DDR restore and isolated boot using the earlier executable. Remaining: capture/cleanup/readback logs, original-disk absence during the restore phase (distinct from boot), restored disk capacity/identity, representative file/filesystem checks, and laboratory validation of the corrected branch. Boot success does not close known failure-path safety defects.

## Second operator test report and new safety build

After inventory confirmed executable 7a0eead (SHA256 6e30116638b598935fd8ef08e7fb9eb67044e72f7ffd102ac54257112fedd66a), the operator reported tests and boot OK. Guidance was to create F:\windows-full-v040-fixed.ddr; an intervening proposed restore referenced E:\windows-full-v040.ddr and was corrected. The final actual path, logs and isolation details for this second run were not supplied. Do not silently equate the report with a provenance-confirmed validation of the new capture path. Earlier isolated boot with the old executable remains explicitly confirmed.

The subsequent consolidation build adds serial/volume-handle/dependency guards and empty-shadowstorage handling. First validate `vss check`, inventory and a restore dry-run with this build; these require no new snapshot or target write. Serial/volume/dependency queries may fail closed on unsupported providers. Record errors verbatim rather than bypassing checks. Existing success from earlier binaries does not validate these new guards. Destructive reruns still need separately recorded exact authorization and fresh token.

### Confirmed corrected recovery and safety CI

Operator explicitly confirmed F:\windows-full-v040-fixed.ddr was created with the corrected executable and restored, then booted with only the restored disk. This resolves the earlier second-run archive/isolation ambiguity. Capture/readback logs and representative filesystem/file checks still have not been supplied. The corrected recovery report concerns 7a0eead, not the new native safety build 0914413.

Safety build 0914413 passed CI https://github.com/pastrello/diskdump/actions/runs/48200301103 on Windows/Linux, with release builds/artifacts. New native queries still need provider validation via read-only inventory/dry-run. Local package target/diskdump-0.4.0-0914413-windows-lab.zip; executable SHA256 157e25023769ba687318d1d1f908ee28a2125de1562f5c97ff915ca9ce633d30.

## Safety-build inventory completed — 2026-12-08 local time

Reviewed operator-supplied inventory collected at 2026-12-09 02:14:15 UTC (2026-12-08 23:14:15 America/Sao_Paulo). Executable SHA256 matches safety build 0914413: 157e25023769ba687318d1d1f908ee28a2125de1562f5c97ff915ca9ce633d30. Script reached its normal completion messages. VSS writers listed stable/no errors; shadowstorage returned a successful empty CIM query. This validates the empty-shadowstorage diagnostic fix in the lab, not snapshot capture or native clone/restore gates.

Only disk0 (80 GiB system), disk1 (100 GiB, E:) and disk2 (100 GiB, F:) are present. Previous disk3 restore target is absent; no substitute target inferred. F: reports 107,170,430,976 free of 107,355,303,936 bytes, so do not assume the prior new backup remains there; inventory does not list files. Before restore dry-run, obtain inventory after a disposable target is reattached and confirm the actual retained archive path. No new disk write/snapshot authorized or performed by this review. Raw VM/disk/volume identifiers remain outside Git.

## 0.4.2 functional acceptance — 2026-12-12
Operator confirmed direct export and reported mount failure HRESULT 0xc03a001a on G:\windows-direct-042.vhdx. Manual sparse attribute clearing resolved mount; after automatic normalization was implemented operator stated tests OK. Treat as operator functional approval of the latest cycle, without claiming exact executable hash, log details, measured speed, automatic drive letters or isolated VHDX boot that were not supplied. CI 48654659930 passed Windows 36/36 and Linux 31/31; Full 48654659920 passed QEMU 11.1.4 fixture conversions and comparison, attribute checks and package assembly. Native Linux mount and native physical provider dry-run remain pending; independent safety review required. See docs/RELEASE-042.md.

## 0.4.2 native provider dry-run, candidate 8bc24f0

Operator supplied restore-pagefile2.txt and exit code 0 after testing the pagefile2 build. The log confirms full verification of an 80 GiB DDR in 3m40s, three GPT partitions and disk2 matching the prior inventory (120 GiB, GPT, 512/512, online, neither boot nor system). Final message "DRY RUN: no disk writes". This resolves the reproduced pagefile provider blocker for this VM. The requested archive was E:\windows-full-v040-fixed-02.ddr. The transcript does not independently record the executable hash or archive path. No offline transition, write, readback or boot tested in this run. No overwrite approved. [CI](https://github.com/pastrello/diskdump/actions/runs/49011080568) and [Full Portable](https://github.com/pastrello/diskdump/actions/runs/49011080577) passed for 8bc24f0. Full redistribution review remains open.

Live 0.4.3 development test ad7ad5d: mismatch at 11737757184, cleanup verified, no successful capture. Collect both stdout and stderr on authorized retest. SOURCE BYTES CHANGED means different input bytes across reads. A QEMU mismatch without this error warrants inspecting the output path. Never publish a mismatch.

### Live capture diagnostic 40eb9df — operator log

Operator reported exit 0. captura-diag.txt shows QEMU 11.1.0 (v11.1.0-12130-ge470268ff4), 80 GiB GPT, 66,040,303,616 NTFS allocated bytes, first-pass index and second-pass block checks, normalized attributes, identical QEMU comparison in 24m34s including conversion, verified owned snapshot removal and publication of windows-direct-043-diag.vhdx without RAW. PowerShell wrapped cleanup stderr as NativeCommandError. Snapshot was ClientAccessible without writer coordination. [CI](https://github.com/pastrello/diskdump/actions/runs/49146310765) and [Full](https://github.com/pastrello/diskdump/actions/runs/49146310688) passed. One successful run does not explain the earlier mismatch. Record resolved QEMU path and hash before controlled repetition. Earlier Full shipped 11.1.4 but previous failing runtime version is unknown. Boot and filesystem acceptance pending.

### 2026-12-13 — direct fixed VHD, Windows operator test

captura-vhd.txt reports QEMU 11.1.4, 80 GiB GPT source, 66,219,511,808 NTFS bytes allocated in the snapshot, 132,441,161,728 NTFS bytes read across passes. The first pass was indexed, 1 MiB blocks rechecked and QEMU reported identical images. Attribute normalization passed. Conversion and comparison took 22m24s. PowerShell wrapped a cleanup progress message as NativeCommandError, then exact snapshot removal and VSS success were logged before H:\windows-direct-043.vhd was published without RAW. The transcript does not independently identify the QEMU path, executable hash or exit code. Two successful diagnostic captures across different formats and QEMU versions do not isolate the prior mismatch. Independent boot remains pending.

### 2026-12-14 — DDR v4 synthetic Windows CLI test (74a01e7)

Local release, synthetic 4 GiB MBR disk with ntfs 0.4.0 testfs1 in the first 4 MiB block and 1,023 zero blocks. Reindex increased archive size from 175,869 to 216,877 bytes. Three alternating root ls runs including process startup with redirected output took 821/694/703 ms on v3 and 26/29/23 ms on v4. No cache control. The mostly empty fixture measures scan avoidance and does not predict real backup latency.

Two separate synthetic v4 copies retained only the committed data through DDR4DONE or had one bit flipped in the index digest. Each warned and required full sequential verification. All four variants returned exit code 0 and identical listing SHA-256 001075B664D30457C05115655603B02B12A3A0D2BC5A90F271A80B5056A6A241. No physical disks or snapshots used. Real v4 lab validation remains pending.

### 2026-12-14 — Windows operator acceptance of DDR v4 selective recovery

The operator reported all three requested tests passed with an existing v3 backup. The procedure used reindex to create a separate v4 archive, ls on /Users and cp of /Windows/System32/drivers/etc/hosts. No timings, transcript or independent file hash comparison were supplied. This covers conversion and selective recovery only. Direct v4 capture, full restore and isolated boot remain separate lab tests.

### 2026-12-14 — Selective read closure on synthetic archives

Local Windows diskdump-ddr4.exe ran verify, partitions, ls / and cp /1000-bytes-file on each of the four 4 GiB fixtures described above (v3, v4, v4 without index and v4 with damaged index digest). All 16 commands exited successfully. Each extracted file matched ASCII 12345 repeated 200 times and SHA-256 E987DDBA8F237D56608B83DB03B7E80E2FFDF2970CD4498910C8D20DC4D59BB1. This closes selective reading only. The damaged fixture had intact data records.

### 2026-12-15 — Direct DDR v4 recovery cycle (open)

Local Windows tests cover the pending writer, finalization, full reader and GPT transfer to equal and double-sized memory targets prefilled with nonzero bytes. The same transfers pass after index damage or removal. A damaged record without an index fails before transfer. This does not exercise Windows raw handles, VSS or boot.

1. In the disposable Windows VM use the existing diskdump-ddr4.exe (SHA-256 02CF1A96BB5C4A91B5519D6BCA46CEB2467B3756A5D663E0F5304EE9DF5FD053). Run scripts/lab-inventory.ps1 with -DiskDump pointing to this binary. Keep logs out of Git. Confirm machine, source identity, backup volume mapping, space and unused output name. Do not infer current disk numbers from prior runs.
2. Obtain explicit authorization for the VM, VSS source and new archive path. Capture with dump --online --smart --level 3 --threads 8. Require successful owned snapshot cleanup, whole-disk DDR v4 verified message and zero exit status. Run standalone verify and partitions. Stop on errors or unexpected fallback.
3. Refresh inventory with a dedicated disposable target distinct from source and archive. Check identities and geometry. Run restore with --dry-run and review the output. Keep the token private. Require separate explicit approval of the exact VM, target identity, operation and archive before any overwrite. Repeat dry-run after any change.
4. Require full readback and target offline. Detach and boot only that target in an isolated VM with production networking disconnected. Record outcomes for each size tested. Never attach the restored system alongside the original for boot.

### 2026-12-15 — Windows operator evidence for steps 1 and 2

Inventory matched the expected binary hash. The operator captured an 85,899,345,920-byte GPT disk with online smart mode, Zstd level 3 and eight workers. The snapshot bitmap reported 69,433,929,728 allocated NTFS bytes. The backup phase took 11m03s. Removal of the owned snapshot was verified. ClientAccessible VSS did not coordinate application writers.

The integrated data and index check took 4m55s. The dump completed in 16m31s with exit code 0. Standalone verify independently passed in 4m53s with exit code 0. The resulting windows-full-043-v4.ddr measured 36,007,487,954 bytes. Indexed partitions showed three GPT partitions with NTFS on partition 3. Indexed ls /Users returned entries without fallback. No physical restore or boot was reported for this archive.

Commit 63c6c3e passed [CI](https://github.com/pastrello/diskdump/actions/runs/49570487617) on Windows (46 tests) and Linux (39 tests) and [Full portable smoke](https://github.com/pastrello/diskdump/actions/runs/49570487718) with QEMU 11.1.4.

### 2026-12-17 — DDR v4 equal-size restore and VM boot

Updated inventory identified a distinct 80 GiB GPT target with a reserved partition and 512-byte logical and physical sectors. The dry-run for windows-full-043-v4.ddr verified data and index in 5m00s, recognized all three GPT partitions and exited 0 without writing. The operator separately authorized the overwrite and subsequently reported successful tests and normal Windows startup from the restored disk in a VM.

The supplied exit code belongs to the dry-run. The actual restore log, readback timing and offline state before detachment were not supplied. The operator subsequently confirmed sole-disk boot and isolation from production networks. This result covers equal capacity only.
