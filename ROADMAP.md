# Roadmap
- 0.1: file-backed DDR proof of concept; Windows/Linux CI.
- 0.2: disk listing on Windows/Linux, gated Linux offline read-only capture, verified range extraction with transient index; Windows physical capture, persistent index, checkpoint/resume and independent extractor remain pending.
- 0.3: experimental Windows offline read-only physical capture with pre/post-open identity checks, volume inspection and advisory NTFS minimum size. Native volume locking, NTFS allocation bitmap, VSS consistent capture, multi-disk boot detection and hardware validation remain pending; complete before online system capture.
- 0.4: shrink only on disposable copy/overlay using mature filesystem tools; plan minimum size, preserve source, validate filesystem and boot. Acceptance: 500 GB Windows disk with 90 GB allocated to 120 GB virtual disk when feasible; Proxmox boot test. Never silently truncate or delete files.
- 0.5: VHD/VHDX/QCOW2/RAW export; XCP-ng/Proxmox/Hyper-V profiles.
- 0.6: read-only mounting (NBD Linux, evaluate Windows virtual disk driver), EXT4 support.
- Later: GUI, physical restore with explicit identity confirmation, recovery media. No production claims until destructive-operation safety and recovery tests pass.

- 0.3.1: native NTFS bitmap statistics, fixed-offset advisory capacity planner, detailed SizeMin errors. No live backup or actual resizing; allocation map is not persisted. Validate on Windows/XCP-ng before 0.3.2 VSS.

- 0.3.2: VSS diagnostic via CIM ClientAccessible, explicit creation consent, boot sector/bitmap read, exact-ID cleanup; no writer coordination, no online dump. Next: writer-aware VSS requester and consistent multi-volume snapshot set, compare allocation map and geometry, then smart dump. Evidence 0.3.1: XCP-ng Windows NTFS 20,941,055 total clusters, 4 KiB clusters; bitmap vs fsutil differs by 12 clusters/48 KiB; reserved storage explains ~5.94 GiB discrepancy. Fixed-offset estimate 74.21 GiB, 75 GiB passes estimate, 70 GiB fails. Hardware offline dump remains unvalidated.

- 0.3.2 lab evidence: VSS snapshot boot sector and bitmap read successfully; 20,941,055 clusters, 4096 bytes/cluster; exact-ID cleanup verified externally by vssadmin. No writer coordination.
- 0.3.3: experimental NTFS volume smart capture, DDR v2 bitmap/index, v1 reader compatibility, separate local disk destination, verification and snapshot cleanup. Pending lab restore/filesystem validation; writer-aware whole-system capture, efficient indexed reads, shrink and boot testing remain pending.

- 0.3.4 hotfix: lab 0.3.3 capture stopped at logical offset 85,773,516,800 of 85,774,565,376 bytes; snapshot cleanup succeeded. Microsoft documents FSCTL_ALLOW_EXTENDED_DASD_IO for final volume sectors. Enable on read-only snapshot, probe tail before output creation, add error offsets and truncated-tail regression. Pending lab verification. Whole-system backup deferred to 0.3.5 or later.

- 0.3.4 validated in Windows/XCP-ng lab: full 85,774,565,376-byte logical volume, 74,917,490,688 bytes read, archive verification and exact-ID VSS cleanup PASS. Filesystem restoration still pending.
- 0.3.5: bounded parallel compression, configurable level/workers, phase-local ETA and throughput, total elapsed, separate flush/cleanup/verification. Release snapshot before full archive verification; preserve mandatory integrity checks. Whole-system backup deferred until restored filesystem validated.

- 0.3.6: bounded overlapped capture and decode pipeline for DDR v1/v2; parallel verification; opt-in sparse restore; opt-in indexed v2 reads with explicit partial-integrity warning. Tests cover pipeline errors/order, sparse trailing holes, cross-block reads and corrupt index. Windows lab performance and NTFS recovery validation pending.
