# DiskDump — project state / Codex handoff

Updated 2026-12-08. Version: 0.4.0. Active branch: fix/ddr-v3-recovery-validation; draft PR https://github.com/pastrello/diskdump/pull/1. No merge, tag or version bump performed. This file summarizes current state; historical evidence remains in ROADMAP.md and docs/LAB-TESTS.md.

## Product and architecture

Portable Rust CLI, Windows/Linux x86_64. Two recovery paths share reconstruction: direct clone and whole-disk DDR backup/restore. Main goal after 0.4.0: lightly used 500 GB/1 TB disks into smaller virtual disks without changing the original. Never infer shrink feasibility from allocated bytes or bitmap alone.

src/main.rs: CLI/legacy DDR v1; analysis.rs: NTFS map/capacity; vss.rs: ClientAccessible VSS/owned cleanup; smart.rs: DDR v2/selective NTFS reader; engine.rs: bounded pipeline; clone.rs: GPT/MBR reconstruction and Windows operations; disk_image.rs: verified seekable DDR v3; win_storage.rs: bounded native reply parsing, retained-handle volume ownership, serial checks and path guards. Embedded PowerShell scripts collect target dependencies and VSS diagnostics. Shared clone/restore transfer still writes and reads back the entire target.

Supported destructive scope remains experimental disposable Windows VM only, restricted online GPT EFI FAT32/MSR/single unencrypted NTFS system disk, 512-byte sectors and same/larger target. No shrink/automatic expansion, writer coordination, application-atomic guarantee, Linux physical restore or production certification.

## Evidence

- Earlier 0.4.0 code 1e3fce0 CI 47979745603: Windows 17/17 and Linux 15/15, releases built.
- Corrected DDR completion/tail code 7a0eead CI https://github.com/pastrello/diskdump/actions/runs/47982660132: Windows 20/20, Linux 18/18, release builds and artifacts passed; job logs checked.
- Operator completed old-executable DDR v3 capture to E:\windows-full-v040.ddr, verify, restore dry-run and restore to disk3. Explicitly confirmed boot with only the restored disk in another XCP-ng VM. Older binary SHA256 d9f5aef7c41706f77eef556775093c4adaa1ea256364fa8b8f41c71d2305b051; source commit unknown.
- Subsequent inventory confirms corrected binary SHA256 6e30116638b598935fd8ef08e7fb9eb67044e72f7ffd102ac54257112fedd66a (7a0eead). Operator then reported all tests and boot OK after guidance to capture a new F:\windows-full-v040-fixed.ddr. The operator subsequently explicitly confirmed the new F: archive and boot with only the restored disk. Record corrected capture/restore/isolated boot as operator-reported success for 7a0eead, not an agent-observed test. Raw capture/cleanup/readback logs and file/filesystem checks remain pending.
- Current safety implementation: Windows local 26/26 tests passed, including mocked PowerShell providers and a temporary junction rejection test. Code commit 091441353dbe7056a4e6078f0cd4cf35ca85d570 passed Windows/Linux CI (run 48200301103), including release builds and portable artifacts. Tests make no physical writes or VSS snapshots. Local release/Clippy results recorded in audit; repository-wide rustfmt debt remains.

## Current changes

The earlier fixes defer the v3 final digest until post-capture EFI/GPT checks and owned VSS cleanup, and preserve every cluster intersecting the last MiB. New consolidation changes use handle-derived volume GUID/extents for archive/dependency ownership, reject unknown/spanning volumes, check reparse components before canonicalization, pin backup directories, retain the backup handle through verification, and bind raw handles to a nonempty serial plus disk number/length. Raw destination read/write/flush and offline source reads recheck identity. Target dependency inventory now covers active/configured pagefiles, dump/minidump/dedicated dump paths, VSS original/differential volumes and existing snapshots, in dry-run and before/after preparation. Unknown mappings or query failures abort. VSS shadowstorage diagnostic accepts a successful empty CIM query while preserving real query failures.

These changes need Windows provider/lab validation. Missing/duplicate serials, offline volume queries that cannot resolve ownership and unknown dependencies fail closed. Serial numbers are provider identifiers, not authentication; concurrent privileged storage changes and malicious drivers remain outside the guarantee. No rollback/re-online after failure. See docs/RECOVERY-AUDIT.md for remaining limits and API references.

## Lab workflow and next steps

Operator manually copies executables to an XCP-ng Windows VM and returns output; no remote access/agent configured or needed. Inventory: source disk0 80 GiB GPT EFI/MSR/NTFS (512/512); E: on separate 100 GiB disk1; F: on separate 100 GiB disk2. Reattached disk3 is 100 GiB, non-boot/system, with only MSR at last inventory. Raw identifiers stay in local target/inventory.txt, not Git; never reuse these numbers without fresh identity checks. C: had about 4.76 GiB free. Pagefile/dump paths were on C:. Earlier inventory stopped on empty shadowstorage/exit 1; new diagnostic addresses that distinction.

Next: run new binary inventory/VSS check and dry-run first to validate native queries and dependency gates. No new destructive action is authorized by a general development request: require exact VM, target identity, operation and archive path. Finish 0.4.0 acceptance evidence and review before merge/release. Then implement the staged shared reconstruction design in docs/SMALLER-DISKS.md; do not shrink original disks. Do not claim success for a new build based on earlier boot results.

CI job logs for 0914413 were checked: Windows 26/26 and Linux 22/22 tests passed. Local portable executable SHA256: 157e25023769ba687318d1d1f908ee28a2125de1562f5c97ff915ca9ce633d30; package target/diskdump-0.4.0-0914413-windows-lab.zip. Package files are local ignored artifacts; CI portable artifacts are attached to run 48200301103. PR remains a draft pending validation of new native queries, not pending the now-confirmed 7a0eead recovery/boot report.

Latest lab inventory (2026-12-08 23:14 Sao_Paulo): safety binary 0914413 hash matched; inventory completed normally and empty-shadowstorage CIM diagnostic succeeded. This confirms the VSS diagnostic fix on the lab guest. Only system disk0 and E:/F: disks are attached; former disk3 absent. Native identity/dependency restore gates still await a dry-run with a reidentified disposable target and confirmed existing archive. F: is nearly empty; do not assume the earlier F: backup is still present. See docs/LAB-TESTS.md.

## Web Chat continuation — 2026-12-10
Branch feat/virtual-disk-engine derives from fix/ddr-v3-recovery-validation, preserving its seven commits and draft PR #1. Version 0.4.1 candidate, no merge/tag. Implemented VHDX dynamic/fixed, VHD fixed, whole-disk VSS dump without DDR intermediate (sparse RAW staging), DDR v3 export and DDR v2 data-only MBR wrapper, native read-only mount/unmount and optional DDR export+mount with explicit output. Trusted external qemu-img required only for conversions; Windows Storage cmdlets for mount. Verify size and decoded bytes before no-overwrite publication. No direct DDR driver, no shrink, no Azure boot validation. CI and VM testing pending. See docs/VIRTUAL-DISKS.md. Codex should audit only feature diff relative to parent branch, then run native VM tests with explicit operator authorization where applicable. Preserve PR #1 separately; no force merge.

## Deferred user request — CLI help
After completing 0.4.1 validation, improve concise, descriptive top-level and subcommand help, including QEMU setup/use on Windows and Linux, examples, defaults, safety and actionable errors. See ROADMAP.md. User encountered missing qemu-img during 0.4.1 testing and explicitly requested this work now. Implemented CLI descriptions, examples, QEMU guide and executable check, actionable platform-specific diagnostics. CI pending; virtual disk behavior unchanged.
