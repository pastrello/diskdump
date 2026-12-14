# DDR v4 — indexed whole-disk archives (experimental)

This implementation supersedes the compact draft. The redundant index is optional for recovery. No sidecar is required. All integers are little endian. BLAKE3 digests are 32 bytes and do not authenticate an archive against malicious rewriting.

## Wire format

1. Header (24 bytes). ASCII DDR00004, logical byte length (u64) and sector size (u64). Require 512-byte sectors, aligned size of at least 128 sectors, and at most 4,000,000 blocks. N is ceil(logical size / 4194304).
2. N independent v3-style records in logical order. A u32 stored length (maximum 4194304 + 65536), BLAKE3 of logical block bytes and the Zstandard payload. Length zero represents logical zeros. The final logical block may be shorter.
3. Data commitment. BLAKE3 of the v4 header followed by all uncompressed logical blocks, then ASCII DDR4DONE. Windows live capture writes this only after source checks and owned VSS cleanup succeed.
4. Optional redundant index. N entries of absolute record offset (u64) followed by the logical block hash. Each offset points to the u32 stored length. The first offset is 24.
5. Index footer. BLAKE3 of ASCII DDR4INDX, header, data digest, DDR4DONE and serialized entries in that order, then ASCII DDR4INDX at exact EOF.

Compared to v3 with identical encoded blocks, overhead is 40*N + 48 bytes (819248 bytes for 80 GiB). An intact archive locates its data commitment at EOF minus (80 + 40*N). Offsets and record spans are bounded before use.

## Integrity and recovery

Only partitions, ls and cp use the fast path. Verify the commitment marker, index digest and geometry, then check each accessed record boundary, inline hash and decoded bytes. This does not verify unused payloads. A failed block read is fatal. A malformed or absent index triggers sequential verification from the beginning. Actual I/O errors propagate.

Full verification rebuilds offsets from inline records, verifies every decoded block and the global digest, requires DDR4DONE and compares the redundant tail. A missing, partial or corrupt index produces a warning only after the data has been fully verified. Extra bytes beyond the maximum tail, an incomplete data commitment or damaged data fail. New capture and reindex require an intact index on readback. Restore, export and NBD still require full verification.

## Commands

    diskdump reindex backup-v3.ddr backup-v4.ddr
    diskdump upgrade backup-v3.ddr backup-v4.ddr
    diskdump reindex damaged-index.ddr repaired.ddr
    diskdump verify backup-v4.ddr
    diskdump ls backup-v4.ddr /Users
    diskdump cp backup-v4.ddr /Windows/System32/drivers/etc/hosts hosts-copy.txt

Upgrade is an alias. Use only one command per new destination. A full v3/v4 scan and layout check precede copying the encoded records. The temporary copy is flushed, reopened through its retained handle, fully verified and published without replacement. Allow space for another archive. Never repair the original in place. Older releases cannot read v4. DDR v1 and v2 are not upgrade inputs. Their existing readers are unchanged.
