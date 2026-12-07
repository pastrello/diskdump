# DiskDump 0.1.0 (experimental)
Rust prototype for compressed disk images. **Regular files only**: no physical disks, live volumes, resizing or mounting yet. Do not use for production backups. Source must remain unchanged throughout capture. Outputs must not exist; failures may leave partial files. Use ordinary local paths only.

```sh
cargo build --release
cargo test
cargo run -- dump test.img test.ddr
cargo run -- verify test.ddr
cargo run -- info test.ddr
cargo run -- restore test.ddr restored.img
```
Compare original and restored with `cmp` (Linux) or `Get-FileHash` (PowerShell). See docs/FORMAT.md and ROADMAP.md.
