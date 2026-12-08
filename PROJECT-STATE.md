# DiskDump — project state / Codex handoff

Updated 2026-12-08. Baseline: main, Cargo.toml 0.4.0; code fix commit 1e3fce0f784d202cebda3deed58db2c34539834d.
CI: https://github.com/pastrello/diskdump/actions/runs/47979745603 — success. Windows 17/17 tests, Linux 15/15 tests; release builds completed and artifacts uploaded. Windows artifact ID 16132635148; Linux 16131973448. No claim of real Windows disk tests from CI.

## Evidence
- 0.3.4 user lab: XCP-ng Windows NTFS smart volume VSS dump; 85,774,565,376 logical bytes, 74,917,490,688 source bytes read; archive verification and exact-ID snapshot removal passed.
- 0.3.6 user generated RAW .img from volume archive; Windows Explorer Mount failed. RAW NTFS volume is not ISO/VHD/VHDX; failure does not demonstrate corruption. Independent file comparison/filesystem validation pending.
- 0.3.8 user reports successful hot clone and boot in independent VM. Original partition ~70 GB and target disk ~100 GB; clone kept original partition size as intended. No independent filesystem/application validation or detailed logs provided.
- 0.3.9 smart clone/pipeline implemented, no user lab validation recorded.
- 0.4.0 DDR v3 whole-disk hot backup and disk restore implemented; CI passed after Windows signature fix. End-to-end DDR v3 restore and boot not yet demonstrated.

## Architecture
src/main.rs CLI and legacy v1 codec; src/analysis.rs NTFS bitmap and capacity planning; src/vss.rs ClientAccessible VSS snapshot and exact-ID cleanup; src/smart.rs DDR v2 and selective NTFS reader; src/engine.rs bounded pipeline, Rayon ZSTD/hash, progress; src/sparse.rs sparse RAW output; src/clone.rs validated GPT/MBR layout, composite EFI/GPT/NTFS snapshot source, target gates and shared transfer/readback; src/disk_image.rs DDR v3 archive and seekable verified reader.
DDR v1 untyped raw stream; v2 volume NTFS map/persistent index; v3 whole disk distinct magic DDR00003, little endian size and sector u64, 4 MiB records with u32 compressed len + BLAKE3 plaintext hash + ZSTD bytes (zero record allowed), global digest, transient index. V3 supports direct seek/restore without full RAW staging. Read legacy images, do not treat them as full-system backups.

## Current supported scope and limitations
Experimental Windows lab only for destructive disk operations. Online GPT exactly EFI FAT32/MSR/unencrypted single NTFS system partition, 512-byte logical sectors. Recognized virtual target models, equal/larger targets; no recovery partition or multi-volume boot support yet. VSS ClientAccessible without writers, EFI sampled separately, no application-atomic guarantee. Target stays offline. Smart read skips free clusters but full target is written/read back. --resize plans expansion only. Physical PC migration, real shrink, broader layouts, safe automatic expansion, Linux physical restore, GUI and mount pending.
Potential defect: complete archive could remain with valid digest if post-capture consistency/cleanup fails; fix publish-after-success before production consideration. Review target protection, identity/aliasing, path-to-volume mapping, and race windows. These are audit items, not proof of exploit/failure.

## Next sequence
1. Review safety/format correctness, run regression tests; prove full DDR v3 capture/verify/restore/boot in disposable XCP-ng VM with original unavailable during recovery.
2. Reusable safe destination-only expansion and filesystem-aware shrink for both clone and DDR restore. User prioritizes 500 GB/1 TB lightly used physical PC -> smaller virtual disk, e.g. 500 GB/90 GB -> 120 GB and 1 TB/100 GB -> 150 GB when feasible. Do not conflate physical storage consumption with smaller logical disk geometry.
3. Validate XCP-ng and Proxmox boot, then virtual exports VHDX/QCOW2/VMDK; read-only mount; recovery media/GUI later. Preserve old recommendations in ROADMAP.md.

## Recovery audit branch — 2026-12-08

Branch `fix/ddr-v3-recovery-validation`, based on be8ebb1; version remains 0.4.0, no release/tag/main merge. See docs/RECOVERY-AUDIT.md for findings and limits. Fixed final DDR v3 digest being written before post-capture EFI/GPT checks and VSS cleanup; fixed smart last-MiB preservation across a partial cluster. Added synthetic archive-to-disk reconstruction for same/larger targets and malformed/incomplete archive tests. Added Cargo.lock and locked CI commands.

Local Windows: baseline 17/17 tests; updated 20/20; release build passed. Clippy completed with existing-style warnings; rustfmt reports repository-wide formatting debt. Code commit 7a0eead CI https://github.com/pastrello/diskdump/actions/runs/47982660132 passed: Windows 20/20, Linux 18/18, release builds and artifact uploads successful (job logs checked). No Linux local run, VM session, VSS capture, physical restore or boot was performed. End-to-end recovery remains unproven. scripts/lab-inventory.ps1 and the expanded lab protocol prepare read-only evidence collection; exact disposable VM/access/backup path still required.

Safety audit remains open for handle-bound persistent identity and archive volume ownership, path aliases/reparse races, and comprehensive crashdump/pagefile/VSS dependency rejection. Do not interpret test success as closing these items. Smaller-disk migration remains deferred until DDR recovery acceptance; use a disposable filesystem transformation stage shared by clone and restore.

Lab workflow confirmed by operator: Windows VM hosted on XCP-ng; operator manually copies portable executables, runs commands and returns feedback. No remote agent/access is needed or authorized. First requested action is read-only inventory, then review concrete disk IDs and request separate snapshot/overwrite authorization. Local portable package: target/diskdump-0.4.0-7a0eead-windows-lab.zip (ignored build output), binary SHA256 6e30116638b598935fd8ef08e7fb9eb67044e72f7ffd102ac54257112fedd66a, code commit 7a0eead5d852266963902502162093b323fe46c7. Draft PR: https://github.com/pastrello/diskdump/pull/1.

## Latest operator evidence — 2026-12-08

Operator reports successful whole-disk DDR v3 online smart capture from disk0 to E:\windows-full-v040.ddr, archive verification, restore dry-run and confirmed restore to disk3, followed by successful boot of the restored disk in another XCP-ng VM. This supersedes earlier statements that no end-to-end DDR recovery had been reported. See docs/LAB-TESTS.md for the exact supplied command sequence and evidence limits. No raw output/inventory was supplied; exact executable commit/SHA256 and original-disk absence during recovery/boot remain unconfirmed. Tests were described as inherited from the previous ChatGPT session, so this is not evidence that branch 7a0eead's fixes were lab-tested. Next: collect inventory and binary identity, complete recovery evidence and remaining safety work before consolidating 0.4.0 and implementing shared shrink. No merge/tag/version change authorized.

### Inventory follow-up and boot isolation

Operator explicitly confirms only the restored disk was attached to the boot VM and the earlier 0.4.0 executable was used. Reviewed post-removal inventory: system disk0 80 GiB GPT EFI/MSR/NTFS, 512/512 sectors; archive E: on separate 100 GiB disk1; F: on 100 GiB disk2. Restored target absent as expected, do not infer a replacement target. Earlier binary SHA256 d9f5aef7c41706f77eef556775093c4adaa1ea256364fa8b8f41c71d2305b051; commit unknown. Inventory stopped at vss check because shadowstorage listed no entries and returned exit 1; listed writers were stable. Disk inventory remains useful but is not a full successful VSS check. See docs/LAB-TESTS.md for evidence limits. Next diagnostic task: distinguish empty shadow-storage inventory from actual query failure without relaxing backup gates. Corrected branch lab validation and capture/readback/filesystem evidence remain pending.
