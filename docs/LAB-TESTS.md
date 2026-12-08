# Laboratory validation and handoff

No live VM connection has been configured by this handoff. The operator must provide access through an approved mechanism and identify exact disposable machines/disks. Never put secrets, tokens, machine credentials or production data in this repository. Cloud Codex environment and local Codex with Windows access are distinct: CI can compile Windows, but VSS/raw-disk/boot validation needs an actual Windows VM.

## Read-only first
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
