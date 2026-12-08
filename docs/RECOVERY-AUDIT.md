# DDR v3 recovery audit — 2026-12-08

Baseline reviewed: be8ebb18646e91edf5d9b81f5083b6f38a46cd79, version 0.4.0.
Historical CI 47979745603 was independently queried and reports success.
This audit does not certify physical-disk safety or independent Windows boot.

## Corrected in this branch

1. Whole-disk capture wrote its final digest before the post-capture EFI/GPT comparison and VSS cleanup. A failure could leave an integrity-valid archive from an unsuccessful capture. Capture now writes records without the final digest, syncs them, completes both checks and cleanup, and only then appends and syncs the digest. An interruption before that step leaves a rejected archive. No DDR format change; older archives still require a successful capture log because their digest cannot establish that these checks ran.
2. Smart capture preserved the last MiB by testing cluster start offsets. A trailing partial cluster shifts the MiB boundary into the preceding cluster, whose overlapping bytes could be zero-filled. Preserve every cluster intersecting the last MiB. The existing non-cluster-tail regression now checks the entire final MiB; shared code covers volume backup and hot whole-disk backup/clone.
3. Added synthetic DDR v3 restore through the shared clone reconstruction engine: equal/larger destinations, prefilled target, exact comparison for equal size, partition payload preservation, GPT validation and mandatory full readback. Added missing-digest, truncated-record, trailing-byte and oversized-record regressions. No source device is used by reconstruction.
4. Added Cargo.lock and locked CI builds/tests so subsequent sessions use the tested dependency resolution.

## Open safety findings — do not infer these gates exist

- `target_open` checks pagefiles by drive letter only when preparing an online disk. Its previous comment overstated protection: explicit crash dump, dedicated dump, mounted-folder pagefile and VSS storage dependency checks are absent. Inventory these dependencies before any lab authorization; implement fail-closed checks before broader use.
- `plain_path` canonicalizes before looking for reparse points. Canonicalization can erase evidence of an alias. `local_disk` maps a drive letter, not the retained file handle's volume extents. Mounted paths, SUBST/aliases and concurrent path changes need explicit rejection or handle-based ownership validation. Restrict lab archives to an ordinary drive-letter path without mount points/aliases; this restriction is not a fix for races.
- `check_handle` verifies device number and length, not a persistent storage identity obtained from that handle. Inventory comparison reduces ordinary mistakes but cannot prove device continuity if an administrator changes attachments concurrently. No hotplug or storage configuration changes during validation.
- Source/target inventory is rechecked before transfer, not continuously during it. Readback verifies written bytes, not all dependencies or a physical durability guarantee against controller caches. Concurrent privileged mutation remains outside the guarantee.
- VSS is ClientAccessible without writer coordination; EFI/GPT are sampled separately. Successful checks do not establish application-atomic backup. Avoid updates and application writes in the disposable acceptance guest.
- The writer now delays the digest until source checks/cleanup, but an I/O error during the final digest sync can still leave readable bytes. Require both successful command exit and explicit verification. Cryptographic authentication and transactional publication are not provided.

No physical device was opened for writing, no snapshot created, and no lab disk flags changed by this audit. Destructive validation remains pending explicit authorization naming VM, target identity, operation and backup path, plus a successful matching dry run.

## Local validation

Windows x86_64, Cargo 1.99.0: baseline 17 tests passed; changed branch 20 tests passed; release build passed; Clippy completed with warnings (10 binary / 13 test including duplicates). `cargo fmt --check` reports extensive existing formatting debt, beginning in unchanged analysis.rs. Formatting the whole repository is deferred. CI results for the branch are recorded separately in PROJECT-STATE.md.

## Next architecture decision

CI evidence for code commit 7a0eead: [run 47982660132](https://github.com/pastrello/diskdump/actions/runs/47982660132) passed Windows 20/20 and Linux 18/18 tests, release builds and portable artifact uploads. Counts verified in both job logs. Lab remains pending; operator will manually copy Windows executables to XCP-ng and return inventory/results.

Keep DDR's seekable verified reader and composite snapshot reader behind the same reconstruction path. A smaller destination needs a transformed filesystem and a new partition plan, not selective copying with truncation. Prefer a disposable staging disk/image and mature filesystem shrink tooling, followed by exact readback, filesystem validation and isolated boot. Validate tool support and minimum-size feasibility before selecting an implementation; a sparse 1 TB file remains a 1 TB logical disk. Do not promise 120/150 GB targets from allocated-byte counts alone. Expansion is also destination-only and must not require duplicate GPT IDs online beside the original.
