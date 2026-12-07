# Roadmap
- 0.1: file-backed DDR proof of concept, verification and restore; CI on Windows/Linux.
- 0.2: platform disk enumeration and read-only offline capture, strict device identity and consistency safeguards; indexed DDR, checkpointing and independent extractor.
- 0.3: NTFS allocation bitmap and VSS consistent capture; preserve GPT/EFI/MSR/recovery and detect multi-disk boot.
- 0.4: shrink only on disposable copy/overlay using mature filesystem tools; plan minimum size, preserve source, validate filesystem and boot. Acceptance: 500 GB Windows disk with 90 GB allocated to 120 GB virtual disk when feasible; Proxmox boot test. Never silently truncate or delete files.
- 0.5: VHD/VHDX/QCOW2/RAW export; XCP-ng/Proxmox/Hyper-V profiles.
- 0.6: read-only mounting (NBD Linux, evaluate Windows virtual disk driver), EXT4 support.
- Later: GUI, physical restore with explicit identity confirmation, recovery media. No production claims until destructive-operation safety and recovery tests pass.
