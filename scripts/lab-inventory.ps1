# Read-only inventory. Run elevated inside the explicitly identified disposable VM.
# Output can contain machine and disk identifiers; keep transcripts outside Git.
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$DiskDump)
$ErrorActionPreference = 'Stop'

function Invoke-DiskDumpReadOnly {
    param([string[]]$Arguments)
    & $DiskDump @Arguments
    if ($LASTEXITCODE -ne 0) { throw "DiskDump inventory failed: $Arguments" }
}

Write-Output "UTC: $([DateTime]::UtcNow.ToString('o'))"
Get-CimInstance Win32_ComputerSystem | Select-Object Name, Manufacturer, Model | Format-List
Get-FileHash -LiteralPath $DiskDump -Algorithm SHA256 | Format-List
Invoke-DiskDumpReadOnly -Arguments @('--version')
Invoke-DiskDumpReadOnly -Arguments @('list')
Get-Disk | Select-Object Number, FriendlyName, SerialNumber, UniqueId, Size,
    LogicalSectorSize, PhysicalSectorSize, PartitionStyle, IsOffline,
    IsReadOnly, IsBoot, IsSystem | Format-List
Get-Partition | Select-Object DiskNumber, PartitionNumber, DriveLetter, AccessPaths,
    Type, GptType, Offset, Size, IsBoot, IsSystem, IsActive, IsShadowCopy | Format-List
Get-Volume | Select-Object DriveLetter, Path, UniqueId, FileSystem, HealthStatus,
    Size, SizeRemaining | Format-List
Get-CimInstance Win32_PageFileUsage | Select-Object Name, AllocatedBaseSize | Format-List
Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\CrashControl' |
    Select-Object CrashDumpEnabled, DumpFile, MinidumpDir, DedicatedDumpFile | Format-List
Get-CimInstance Win32_ShadowStorage | Select-Object Volume, DiffVolume,
    UsedSpace, AllocatedSpace, MaxSpace | Format-List
Invoke-DiskDumpReadOnly -Arguments @('vss', 'check')
Write-Output 'Inventory only: no snapshot, offline operation, restore or disk write performed.'
Write-Output 'This inventory is evidence for human review, not authorization or a safety certification.'
