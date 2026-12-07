# DiskDump 0.2.0 (experimental)
Portable Rust disk imaging tool. Not for production. Regular-file dump/restore on Windows and Linux; physical capture only for offline, kernel-read-only whole Linux block devices with exclusive open. Never writes physical disks. Windows physical capture is intentionally disabled pending native locking/VSS. Use ordinary local paths and stable inputs; outputs must not exist. Failed operations can leave partial files.

```
diskdump list
diskdump dump test.img test.ddr
diskdump verify test.ddr
diskdump info test.ddr
diskdump restore test.ddr restored.img
diskdump read test.ddr 0 4096 first-sector.bin
```
Range offsets and lengths are bytes. Full archive verification precedes range extraction; an in-memory index locates requested records. DDR v1 remains compatible. For a disposable, unmounted, already kernel-read-only Linux lab disk only: `sudo diskdump dump /dev/sdX test.ddr --offline` (replace sdX after verifying identity). Do not change production disk flags. Exclusive open is an additional safeguard, not a guarantee against privileged concurrent changes. Compare restored files using cmp or Get-FileHash. Build/test: cargo build --release; cargo test. Portable packages in GitHub Actions.
