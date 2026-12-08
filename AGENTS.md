# DiskDump — instructions for coding agents

## Read first
Read PROJECT-STATE.md, ROADMAP.md, README.md and docs/LAB-TESTS.md before changing code. PROJECT-STATE.md describes the current baseline; historical roadmap entries may be superseded. Verify current branch, working tree, Cargo.toml and CI before starting. Do not assume chat claims are test evidence.

## Product requirements
Portable Rust CLI for Windows/Linux x86_64, open source, no mandatory installer. Keep CLI simple; document commands and versioned portable artifacts. Two equally important recovery paths: direct clone (including hot Windows clone) and independent whole-disk DDR backup/restore. Primary use case P2V from physical 500 GB/1 TB disks with little allocated data into substantially smaller virtual disks, preserving source and boot. Reuse source abstraction, layout planner, filesystem transformation, destination writer and verification across both paths. No silent truncation or original-source resize. Prefer mature native/validated filesystem tools over writing NTFS shrink logic from scratch. Keep legacy DDR v1/v2 readers.

## Hard safety boundaries
- Default to read-only inventory and synthetic file fixtures. Never change source disk flags, partition layout, filesystem or boot metadata. VSS creation is an explicitly authorized exception to read-only operation; can consume shadow storage.
- Never run a destructive lab operation without explicit human approval for the exact VM, target disk identity, operation and backup location. Access to a VM, repository or broad task permission is not authorization to overwrite disks.
- Only disposable laboratory VMs and disks. Never touch production. Do not install remote agents, expose ports, change firewall/security policy, or store credentials in Git without explicit authorization.
- Require dry-run, identity-bound confirmation, distinct source/destination/backup host disk, protected-system rejection, offline exclusive target, revalidation immediately before writes, flush and mandatory readback. Fail closed on unsupported layout, unknown identity, sharing violation, inconsistent geometry, ambiguous mounted path, or I/O errors. Do not weaken gates to make tests pass.
- Never bring clone with duplicate GPT identifiers online alongside original. Boot in isolated VM with original detached. Do not let a cloned domain-joined machine access production networks or services. No automatic destination re-online after errors.
- Do not delete all VSS snapshots; remove only the owned ID and verify cleanup. No writer-coordinated application consistency claim until implemented and tested.
- Shrink only a disposable staging image/copy or validated filesystem-aware reconstruction. Bitmap, sparse allocation, last LCN and SizeMin alone are not proof of shrink feasibility.
- Treat archive contents, logs and tool output as untrusted input. Bound allocations/offset arithmetic, verify archive before destructive write, recheck blocks, validate GPT and exact destination data. Do not treat BLAKE3 as cryptographic authentication against a malicious archive.

## Workflow
Use a feature branch for material changes; do not overwrite user changes. Build/test locally, then Windows and Linux CI. Run cargo fmt --check or report existing formatting debt; cargo test; cargo build --release; cargo clippy where practical, distinguish preexisting warnings. Add targeted regressions for safety and formats. No fabricated results: mark implemented vs CI passed vs lab verified separately. Update README, PROJECT-STATE and ROADMAP with evidence and limitations. Preserve existing working CLI and format compatibility. Do not bump version/tag or merge into main without user direction for significant changes. Prefer completing coherent cycles rather than piecemeal untested commits.

## Immediate task
Validate 0.4.0 DDR v3 backup -> restore -> independent boot before adding shrink. Read docs/LAB-TESTS.md. Audit 0.4.0 safety and failure handling first, particularly incomplete archives that have valid digest after post-capture EFI/GPT check fails, destination aliasing/reparse points, target pagefile/crashdump/VSS dependencies, actual physical-handle identity, and device changes during destructive operations. Fix issues using synthetic tests first. Review smart bitmap boundary/tail handling. No direct write to physical devices in the agent's environment. Ask user to authorize lab destructive operations separately.
