# Read-only policy inputs. Rust resolves returned paths/volumes using handles.
# Dot-sourced by tests with mocked providers; no disk state changes in this file.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Write-ProtectedPath([string]$Value) {
    if ([string]::IsNullOrWhiteSpace($Value)) { throw 'Empty protected path' }
    $path = [Environment]::ExpandEnvironmentVariables($Value)
    if ($path.StartsWith('\SystemRoot\', [StringComparison]::OrdinalIgnoreCase)) {
        $path = Join-Path $env:SystemRoot $path.Substring(12)
    }
    if ($path.StartsWith('\??\')) { $path = $path.Substring(4) }
    if ($path -notmatch '^[A-Za-z]:\\' -or $path.Contains("`n") -or $path.Contains("`r") -or $path.Contains('|')) {
        throw 'Unsupported protected path; cannot prove destination independence'
    }
    [Console]::WriteLine('PATH|' + $path)
}

function Write-ProtectedVolume($Reference) {
    if ($null -eq $Reference -or [string]::IsNullOrWhiteSpace([string]$Reference.DeviceID)) {
        throw 'Unresolved VSS volume reference'
    }
    $id = [string]$Reference.DeviceID
    if ($id -notmatch '^\\\\\?\\Volume\{[0-9a-fA-F-]{36}\}\\$') { throw 'Invalid VSS volume reference' }
    [Console]::WriteLine('VOLUME|' + $id)
}

$disk = Get-Disk -Number $TargetNumber -ErrorAction Stop
if ($disk.IsBoot -or $disk.IsSystem -or $disk.IsReadOnly) { throw 'Protected target disk' }
if ($disk.NumberOfPartitions -gt 0) {
    $partitions = @(Get-Partition -DiskNumber $TargetNumber -ErrorAction Stop)
    if ($partitions.Count -ne $disk.NumberOfPartitions) { throw 'Incomplete target partition inventory' }
    foreach ($partition in $partitions) {
        if ($partition.IsBoot -or $partition.IsSystem -or $partition.IsActive) { throw 'Protected target partition' }
        $shadowFlag = $partition.PSObject.Properties['IsShadowCopy']
        if ($null -ne $shadowFlag -and $shadowFlag.Value) { throw 'Shadow-copy target partition' }
        if ($partition.Type -ne 'Reserved') {
            $volumes = @(Get-Volume -Partition $partition -ErrorAction Stop)
            if ($volumes.Count -ne 1 -or $volumes[0].HealthStatus -ne 'Healthy') {
                throw 'Unknown or unhealthy target volume'
            }
        }
    }
}

foreach ($class in @('Win32_PageFileUsage', 'Win32_PageFileSetting')) {
    foreach ($pagefile in @(Get-CimInstance -ClassName $class -ErrorAction Stop)) {
        Write-ProtectedPath $pagefile.Name
    }
}
$crash = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\CrashControl' -ErrorAction Stop
foreach ($name in @('DumpFile', 'MinidumpDir', 'DedicatedDumpFile')) {
    $property = $crash.PSObject.Properties[$name]
    if ($null -ne $property -and -not [string]::IsNullOrWhiteSpace([string]$property.Value)) {
        Write-ProtectedPath ([string]$property.Value)
    }
}
foreach ($storage in @(Get-CimInstance -ClassName Win32_ShadowStorage -ErrorAction Stop)) {
    Write-ProtectedVolume $storage.Volume
    Write-ProtectedVolume $storage.DiffVolume
}
foreach ($shadow in @(Get-CimInstance -ClassName Win32_ShadowCopy -ErrorAction Stop)) {
    # VolumeName is the original volume, even without a persistent storage association.
    Write-ProtectedVolume ([pscustomobject]@{ DeviceID = $shadow.VolumeName })
}
[Console]::WriteLine('GUARD_OK')
