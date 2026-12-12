# 0.4.2 freeze and Codex review gate — 2026-12-12

## Baseline and evidence
- Feature freeze approved by operator on 2026-12-12; candidate version 0.4.2. Functional lab approval is operator-reported, not independent security or production certification.
- Exact implementation tested in CI: 6dd6bc9cdb011a53a3bddca42edcc2604075fa14. Documentation-only head before freeze: d799dfb6b791a5f4cbdb9afcbcb2f71a855f710a.
- [CI 48654659930](https://github.com/pastrello/diskdump/actions/runs/48654659930): Windows 36/36 and Linux 31/31. Linux real QEMU conversion tested; Windows standard suite skips real QEMU when env not set.
- [Full 48654659920](https://github.com/pastrello/diskdump/actions/runs/48654659920): QEMU 11.1.4 actual Windows fixture conversions DDR v3 to VHDX/VHD, DDR v2 to VHDX, explicit legacy staging, sector comparison, normalized attributes PASS; package with version manifest, DLLs and companion source archives passed. Synthetic fixtures are not boot or native mount tests.
- Operator previously reproduced HRESULT 0xc03a001a with G:\windows-direct-042.vhdx; manually clearing SparseFile resolved mount. Operator then reported tests OK after automatic normalization fix. Exact binary hash, detailed output, timing, drive-letter behavior and isolated boot of converted image were not supplied. Do not infer them.
- Prior corrected 0.4.0 archive restore/isolated boot remains valid evidence only for that build. Later native safety guards still need provider dry-run; no new destructive operations authorized.

## Review order
Review independently in Codex, using each incremental diff, not treating all 80 historical commits as a single change:
1. PR #1 fix/ddr-v3-recovery-validation -> main: retained-handle identity, protected disks, VSS dependencies and cleanup; native lab dry-run before any physical target operation.
2. PR #2 feat/virtual-disk-engine -> PR #1: QEMU selection, file-only destinations, stage ownership, output size/compare, hard-link no-replace, mount state/read-only and duplicate GPT behavior.
3. PR #3 feat/portable-native-mount -> PR #2: DDR v2/v3 verification/index/digests; NBD parser limits, Windows TCP child PID validation and local trust model, cancellation/child cleanup, socket lifecycle and failure paths; sparse normalization (space, byte preservation, existing files untouched); portable DLL resolution, signed package provenance, exact corresponding sources and redistribution requirements. Review inherited working-directory/DLL search path and output publication TOCTOU in particular. Do not weaken integrity or identity gates for speed.

## Release gate
- Review each PR, document findings with severity, fix blockers on the appropriate branch; propagate changes through stacked branches without discarding history or user work.
- Run cargo test --locked and cargo build --release --locked Windows/Linux, real QEMU Full tests, cargo clippy and cargo fmt --check (report existing debt separately). Record commit and hashes. Do not invent tests. Use synthetic fixtures for negative paths.
- Validate provider inventory/dry-run using fresh exact disk identity. Only perform destructive VM tests after separate exact operator approval. Verify boot of converted VHDX on isolated VM with original absent if needed for release claims.
- Review complete corresponding-source and licenses before public Full release; Actions artifacts expire. Keep Lite separate.
- Only after review gates are satisfied, merge in parent-first order (#1, retarget/review #2 against main, then #3); preserve commit ancestry, re-run CI on integrated head, publish approved version. No premature tag/release or production certification. Do not force online duplicate GPT IDs.
- 0.4.3 development branch may be prepared from frozen candidate, but implementation must incorporate any review fixes before proceeding. Do not add features to 0.4.2. No merge or tag performed by this handoff.
