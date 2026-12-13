//! User-facing help, shared by the CLI and QEMU diagnostics.
pub const QEMU_GUIDE:&str=r#"QEMU image utility (optional)
Required for VHD/VHDX dump and DDR export, including DDR export+mount.
Not required for DDR backup/restore, cloning or mounting existing VHD/VHDX.

WINDOWS (PowerShell)
  Download a trusted Windows x64 build via https://www.qemu.org/download/
  Install QEMU, then set the actual executable path:
    $env:DISKDUMP_QEMU_IMG = 'C:\Program Files\qemu\qemu-img.exe'
    & $env:DISKDUMP_QEMU_IMG --version
  Or add the QEMU installation directory to PATH.
  To persist for the current user:
    [Environment]::SetEnvironmentVariable('DISKDUMP_QEMU_IMG', $env:DISKDUMP_QEMU_IMG, 'User')

LINUX
  Debian / Ubuntu:     sudo apt install qemu-utils
  Rocky / Alma / Fedora: sudo dnf install qemu-img
  Check: qemu-img --version
  Optional override: export DISKDUMP_QEMU_IMG=/usr/bin/qemu-img

CHECK AND USE
  diskdump qemu --check
  diskdump export backup.ddr backup.vhdx
  diskdump export backup.ddr backup.vhd --fixed
  Windows, elevated, with a separate backup disk:
    diskdump dump disk0 E:\windows.vhdx --online --smart
    diskdump mount E:\windows.vhdx --readonly
    diskdump unmount E:\windows.vhdx

NOTES
  DISKDUMP_QEMU_IMG must name an absolute executable path, not a directory.
  Lookup: explicit override, tools/qemu beside diskdump, absolute PATH,
  then known Windows installation directories. Trust the portable folder.
  Local Windows full package builder: scripts/package-full.sh (MSYS2 UCRT64).
  DDR export streams directly by default; only the final-format image needs space.
  --staging-dir or --keep-raw selects legacy RAW staging; live dump streams unless --stage-raw is selected.
  Fixed VHD uses its full logical capacity. VHDX dynamic is not filesystem shrink.
  Windows native mounting only; use an isolated VM if disk identifiers collide.
  Do not copy qemu-img alone without required runtime DLLs.
  No automatic installation or downloads.
  See https://github.com/pastrello/diskdump/blob/feat/virtual-disk-engine/docs/VIRTUAL-DISKS.md"#;

pub const QEMU_HINT:&str=if cfg!(windows){
    "qemu-img not found. Install a trusted QEMU Windows x64 build (https://www.qemu.org/download/), then set $env:DISKDUMP_QEMU_IMG = 'C:\\Program Files\\qemu\\qemu-img.exe' in PowerShell. Run diskdump help qemu and diskdump qemu --check."
}else{
    "qemu-img not found. Install qemu-utils (Debian/Ubuntu) or qemu-img (Rocky/Alma/Fedora), or set DISKDUMP_QEMU_IMG to the absolute executable path. Run diskdump help qemu and diskdump qemu --check."
};

pub const TOP:&str="Start with diskdump <command> --help. For QEMU setup: diskdump help qemu.\nWindows physical operations are experimental: use disposable VM disks, verify identities, and run --dry-run before clone/restore. Never overwrite a system disk or the disk holding your backup.";
