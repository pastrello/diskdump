# 0.4.3 — capture, indexed recovery and expansion (planning only)

Parent: feature-frozen 0.4.2, docs/RELEASE-042.md. Parent integrated at cc0ddb0 after review and successful provider dry-run. No new disk writes or VSS creation are authorized. Maintain version 0.4.2 until the first coherent 0.4.3 implementation.

## Work packages, in order

1. **Direct live capture to virtual image.** Inspect clone::backup_virtual, with_composite and shared stream_nbd. Propose a two-phase output transaction: stage only the output-format file; stream from retained composite source; verify size/content while snapshot remains available; run all post-capture EFI/GPT/identity checks and confirm exact owned VSS cleanup; only then publish. Do not publish from inside a callback before VSS cleanup succeeds. Keep original disk untouched, destination separate, explicit VSS consent, no automatic RAW fallback. Preserve old option as explicit compatibility route if practical. Test short reads, conversion/compare failure, cleanup failure, source change, output collision and child failure; no real disk write tests in CI.
2. **Self-contained DDR and selective recovery.** See acceptance criteria below.
3. **Destination-only expansion.** Planning-only model first. Reuse shared geometry checks; verify actual NTFS/provider-supported maximum and partition adjacency; preserve EFI/MSR and required recovery partitions; GPT backup table relocation validated; require exact isolated disposable target, explicit confirmation, exclusive ownership and source absent where IDs collide. Never modify original source, never automatically force disk online. Prototype native mature tools on disposable target; do not invent a filesystem resize implementation. Verify NTFS/files/boot after execution. Failure must not claim successful resize.
4. **Progress and resource usage.** Record phase timings, bytes served, allocated output size and free space; estimate based on measured work, not promised speed. Keep bounded memory, mandatory compare and no intermediate RAW as primary constraints.
5. **Linux native NBD acceptance.** Read-only kernel attach/mount in isolated VM; verify RO, representative file hashes, unmount and exact device detach. Existing NBD fixture tests do not prove actual filesystem mounting. No production system or automatic module/driver installation.
6. **Exit gates.** Windows/Linux CI, real bundled QEMU, versioned portable packages, operator acceptance on disposable lab, audit findings closed. Update AGENTS/PROJECT-STATE/ROADMAP. Then begin 0.5.0 shared smaller-disk reconstruction per docs/SMALLER-DISKS.md.

Out of scope: native Windows DDR driver, EXT4 smart, actual shrink, QCOW2/VMDK, GUI. Reassess feasibility without sacrificing recovery or safety.


## Indexed recovery acceptance

- DDR v2 already stores offsets and supports local range checks. DDR v3 builds an in-memory index during full verification. Preserve v1/v2/v3 readers. Never append bytes to existing archives. Specify and test a versioned format (candidate v4) before changing the default writer.
- Record block locations during capture. Bind logical positions, geometry, lengths, offsets and block hashes to an independently checkable index digest. Use a bounded, directly locatable footer. Complete only after source checks and owned snapshot cleanup. Preserve the full digest and full post-write verification. No external index or duplicate filesystem catalog.
- Distinguish structural/index checks and verified accessed blocks from full verification. No partial mode for physical restore, existing conversion or NBD verification. BLAKE3 does not authenticate an untrusted producer. Legacy browsing may require one full scan per session.
- First increment: partitions, read-only NTFS ls and single-file cp on Windows and Linux. Use a maintained parser over a bounded partition view. Explicit partition selection if ambiguous. Extract only to a new ordinary local file, reject traversal, streams, reparse escapes, overwrite and unsupported features. Publish only after successful checks. Recursive copy, find, cat and interactive shell follow after core validation.
- Test malformed or swapped entries, overflow, truncation, incomplete capture, corrupt accessed and untouched blocks, cross-block reads, legacy compatibility, extraction hashes and path collisions. Verify must detect corruption outside the requested range. Measure cold-open latency, bytes read, peak memory and archive overhead against v3.

### Live capture lab acceptance

After specific VSS consent in a disposable VM, record the exact executable hash, inventory and free space on both volumes. Use a new VHDX on a separate local disk. Record snapshot ID, phase timings, shadow usage, comparison, postchecks and exact cleanup before publication. Verify no source.raw was created. Compare with explicit --stage-raw in a separately authorized run. Test boot only in isolation with original detached. Never infer live validation from synthetic CI.

## Priority change 2026-12-14

Pause XCP-ng import and boot experiments. Deliver selective NTFS recovery on existing DDR v2/v3 before changing the writer or working on expansion. First validate partitions, ls and single-file cp against a real Windows archive. Measure the repeated full verification cost. Next consider a read-only session retaining the verified reader before changing the format.
