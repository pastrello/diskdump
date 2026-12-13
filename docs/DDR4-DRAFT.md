# Indexed whole-disk DDR proposal

Design only. No writer or reader is enabled. Keep v3 as the default and
never append a new footer to an older archive. All integers are unsigned
little endian. Hashes are 32-byte BLAKE3 outputs.

## Candidate layout

1. Header (24 bytes). ASCII DDR00004, logical bytes (u64), sector bytes
   (u64, initially 512). Require positive sector-aligned size. Derive N as
   ceil(size / 4194304) and reject N above 4,000,000 before allocation.
2. N payloads in logical order. Each contains one independent Zstandard
   frame or zero bytes for a zero block. Logical lengths follow from geometry.
3. N index entries in logical order. Each holds compressed length (u32,
   at most 4194304 + 65536) and hash of the logical block including zeros.
4. Footer (72 bytes). Full digest, index digest, ASCII DDR4DONE at exact EOF.
   Full digest covers ASCII DDR4FULL followed by header and all logical bytes.
   Index digest covers ASCII DDR4INDX followed by header, serialized entries
   and full digest. These hashes detect corruption, not malicious rewriting.

The index relocates the 36 bytes of metadata already held in each v3
record. No duplicate hash or offset array on disk. A 1 TiB image has a
9 MiB index and just 40 extra framing bytes over v3 for identical payloads.
Tradeoff: a missing index prevents decoding, even sequentially. Incomplete
archives must be rejected. Compare this design against retaining inline
records for forensic salvage before freezing the format.

## Reader and writer contracts

Compute index start by checked subtraction of 72 and 36*N from file size.
Scan the index once from a retained handle, reconstructing offsets by
checked prefix sums from byte 24. Require final sum exactly at index start.
Zero-length entries may share offsets. Reject malformed geometry, short
reads, arithmetic errors, allocation failures and digest mismatch. Use
bounded memory and record peak usage for the maximum supported geometry.

On demand, bound each frame to its indexed slice, require exact input
consumption and decoded size, limit decoder window and verify its logical
hash before exposing bytes. Cache only verified bytes. Report partial
verification explicitly. Full verify decodes all blocks and checks the
full digest. Retain mandatory full verification for capture readback,
conversion, NBD export and physical restore plus per-block rechecks.

Collect entries during capture. Withhold completion until source and
EFI/GPT checks and exact VSS cleanup succeed. Flush, sync, verify the
retained output fully and publish without replacement. No sidecar.

Before implementation approval, benchmark cold and repeated reads against
v3, test truncation at every boundary, changed geometry, forged lengths,
reordering, zero runs, corrupt unused blocks, extra frames and trailing
bytes. Keep independent v1/v2/v3 compatibility fixtures.
