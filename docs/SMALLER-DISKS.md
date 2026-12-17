# Shared smaller-disk reconstruction — geometry prototype

## Decision

Keep one transformation/reconstruction path for direct clone and DDR restore. Both provide a seekable logical disk: the composite snapshot source or verified DDR v3/v4 reader. Do not put separate shrink algorithms in the CLI handlers. Existing same/larger reconstruction continues working unchanged while the smaller-target planner initially returns a documented unsupported result.

Prefer staging the source into a disposable logical disk and using mature filesystem tools on that copy. The staging disk may be sparse/dynamically allocated but must retain the original logical geometry until a filesystem-aware transformation completes. Sparse allocation alone never makes a smaller logical disk valid. Native Windows tooling and offline filesystem tooling are candidates for a separate capability prototype; no provider is selected or bundled by this document.

## Proposed stages and contracts

1. **Source descriptor:** immutable geometry, partition layout, provenance (archive digest or snapshot identity), filesystem types, encryption state and known boot dependencies. Obtain layout from the same retained source used to stage data. Reject unsupported layouts or unstable sources.
2. **Planning:** destination geometry, retained EFI/MSR/recovery requirements, alignments, filesystem minimum derived from the selected transformation provider and operational free-space reserve. Report why a target is feasible, unproven or rejected. A preflight estimate is not authorization to truncate.
3. **Disposable staging:** allocate a new uniquely identified artifact outside original/target storage; copy and verify through existing reconstruction. Attach it only in an isolated helper environment with the original absent, because GPT IDs initially duplicate the original. Do not bring it online beside the source guest. Direct hot clone may release its owned snapshot after staging completes; archive recovery needs no original.
4. **Filesystem transform:** invoke an explicitly selected, validated provider on staging only. Record tool/version, exit status, filesystem checks and resulting geometry. Unsupported immovable data, encryption, dirty filesystem, insufficient reserve or I/O errors stop the operation. Never silently retry against the original. A failed staging operation does not open the physical target for writing.
5. **New layout:** use validated post-transform boundaries, preserve required boot metadata, regenerate primary/backup GPT tables and CRCs, relocate backup GPT to the target end. Do not repurpose the existing `target >= source` layout function by simply removing its check: it assumes source geometry is retained.
6. **Reconstruction:** expose transformed staging as the same seekable source abstraction, then apply the shared destination identity/dependency/exclusive-open gates, new identity-bound plan token, write/flush/full readback and layout validation.
7. **Acceptance:** isolated boot, filesystem checks and representative file hashes. Record original unchanged, tool feasibility evidence, exact sizes/units, archive provenance, and source-free recovery. Keep staging for diagnosis on failure; cleanup is explicit and restricted to artifacts owned by this operation.

## First implementation slice after 0.4.0 acceptance

Add a planning-only typed reconstruction plan and provider capability interface with no physical writes or tool execution. Cover GPT regeneration with synthetic fixtures and rejection tests. Then prototype one staging transformation in a disposable VM, measuring actual support and failure modes before exposing an execution flag. Do not promise automated expansion/shrink until that experiment passes. Keep legacy DDR v1/v2 readers but exclude volume-only backups from full-system migration.

## Acceptance matrix

| Scenario | Required result |
| --- | --- |
| Same/larger destination | Existing clone and DDR restoration remain byte/layout verified |
| 500 GB source, 90 GB allocated, 120 GB target | Succeed only after actual filesystem feasibility and boot validation |
| 1 TB source, 100 GB allocated, 150 GB target | Same requirements, no guarantee based on allocation alone |
| Minimum exceeds target, immovable data, unsupported tool/filesystem | Clear rejection before target writes |
| Corrupt archive, failed staging/shrink, changed target identity | Abort; original untouched, no target publication |
| Clone and DDR sources with equivalent input | Equivalent transformed layout/data via the same plan/provider/writer |

Track temporary storage demand and elapsed time as first-class constraints: a safe staging workflow may need substantially more space than the final target. If the selected provider cannot meet the P2V requirement safely, evaluate a different provider or a validated file-level reconstruction that preserves Windows metadata/boot semantics rather than adding truncation heuristics.

## 2026-12-17 — Implemented geometry only

Run diskdump plan-ddr backup.ddr --size 75GiB. Full verification precedes layout inspection. The typed estimate accepts a seekable source and has no destination handle. Only archive input is exposed. GPT with 512-byte sectors and a smaller sector-aligned capacity is required. Keep partition starts and the original reserved GPT suffix. If the final partition extends beyond the new usable range, round the new exclusive end down to a MiB boundary and require an NTFS boot signature. Reject layouts requiring removal or relocation of a partition. A signature does not validate a filesystem or establish its role. Never interpret the last partition as necessarily the Windows OS partition.

UNPROVEN and exit 0 mean the geometry calculation succeeded. No GPT is written or regenerated. Partition roles, encryption, NTFS minimum, operating margin, temporary physical space and boot dependencies remain unvalidated. Next validate partition roles and a provider on disposable staging only. Physical clone and restore still reject smaller targets.
