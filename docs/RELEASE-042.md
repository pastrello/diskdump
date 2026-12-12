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

## Independent review follow-up, 2026-12-12

PR #1 (56e39a6) and PR #2 (b72559b) passed push CI. See docs/RECOVERY-AUDIT.md for high severity findings and mitigations. PR #3 applies the same isolated launcher and retained output to streaming. Windows holds the converted file from sparse normalization through comparison and publication. Mount pins a regular file while requesting read-only access. Linux rejects links and opens nonblocking before checking the file type. Single-client listeners close upon acceptance. Windows rechecks child liveness. Ordinary errors drop the child guard. Forced process termination can still leave temporary files. Use trusted private staging directories and trusted QEMU installations. Neither advisory locks nor PATH selection authenticate a publisher.

Medium packaging finding. A failed source copy previously left a published ZIP. Requested sources are now copied and checked before linking the ZIP. Local historical Full 6dd6bc9 ZIP SHA256 87e67eaf8de574ebe8bf54c3c2d573b61dd823991d33f95f9262959866347cd8 matches its supplied manifest. QEMU source listing includes the upstream tarball and signature. qemu-common carries notices, but gmp, gnutls, libidn2, libssh, nettle and p11-kit have no dedicated notice directory. Check coverage, upstream signatures and complete build inputs per component before redistribution. Local checksums alone do not establish provenance. Keep Full lab-only.

Windows local 39/39 including QEMU 11.1.4, release build passed. Clippy completed with 15 warnings. Existing rustfmt differences remain. Local diskdump.exe SHA256 a8f548f3831b1c2395176e193d79ff5d5e55ff4350ba47406055ac616c3a356d. Native mount and physical provider testing remain pending for this build. Collect binary hash, fresh inventory, exact DDR path, target identity, dry-run output and exit code in the disposable VM. Stop before confirmation. No physical write authorized.

Verified candidate 322d187e60d198dc7c96f0e50050badbc774539f. [CI 49008289989](https://github.com/pastrello/diskdump/actions/runs/49008289989) passed Windows 39/39 and Linux 33/33 including Linux QEMU 6.2.0. [Full 49008289985](https://github.com/pastrello/diskdump/actions/runs/49008289985) passed Windows QEMU 11.1.4 real conversion, comparison, packaging and uploads. All 27 historical source archive checksums matched the supplied historical manifest. This does not authenticate upstream inputs. Changes propagated to 0.4.3 at 9dffee7. Provider dry-run and Full redistribution review remain open.

## 0.4.2 native provider dry-run, candidate 8bc24f0

Operator supplied restore-pagefile2.txt and exit code 0 after testing the pagefile2 build. The log confirms full verification of an 80 GiB DDR in 3m40s, three GPT partitions and disk2 matching the prior inventory (120 GiB, GPT, 512/512, online, neither boot nor system). Final message "DRY RUN: no disk writes". This resolves the reproduced pagefile provider blocker for this VM. The requested archive was E:\windows-full-v040-fixed-02.ddr. The transcript does not independently record the executable hash or archive path. No offline transition, write, readback or boot tested in this run. No overwrite approved. [CI](https://github.com/pastrello/diskdump/actions/runs/49011080568) and [Full Portable](https://github.com/pastrello/diskdump/actions/runs/49011080577) passed for 8bc24f0. Full redistribution review remains open.

## Integrated release record (supersedes freeze status)

PRs #1, #2 and #3 merged in order with ancestry preserved. Integrated cc0ddb06cece0ae47cf5bb19d2b24489d091e399 has the same tree as reviewed 0deab83. [CI](https://github.com/pastrello/diskdump/actions/runs/49012330037) passed Windows 41/41 and Linux 34/34. [Full](https://github.com/pastrello/diskdump/actions/runs/49012340966) passed with QEMU 11.1.4, sector comparisons, packaging and source upload.

The private Lite draft targets this commit. Uploaded SHA-256 values checked against downloaded files and both CI manifests.

- Linux x86_64 tar.gz 7fe14fd96b1218812eea9932ed298603fff976e7a28f62f531776c4baa0a4ade
- Windows x86_64 zip 174eb47e08e50c9fb6414684bc23edee5cb53800d18b8807690146ff64f65b5b
- Third-party notices for 51 Cargo dependencies across both targets 1e80b61bca3b691f185784b995843b7aa071cf560a1a1beddcf645a3b5d59016

No public release or license selected. The maintainer must select DiskDump's own license for open-source distribution. Full stays separate pending resolution of the component notice and source provenance findings above. See https://www.qemu.org/docs/master/about/license.html.
Downloaded the integrated Full ZIP and all 27 source archives. All matched the supplied SHA-256 manifests. VERSION.txt identified cc0ddb0. These checks establish consistency with the CI output only.
