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
