# All storage/CIM/registry commands below are mocks. Never queries real disks.
$ErrorActionPreference = 'Stop'
$guard = Join-Path $PSScriptRoot '../src/windows_target_guard.ps1'
$script:scenario = 'empty'
$script:TargetNumber = 3
function Get-Disk {
    [pscustomobject]@{ IsBoot=($script:scenario -eq 'boot'); IsSystem=$false; IsReadOnly=($script:scenario -eq 'readonly'); NumberOfPartitions=([int]($script:scenario -in @('partition','unhealthy','unknown-volume','active','missing-partition'))) }
}
function Get-Partition {
    if ($script:scenario -eq 'missing-partition') { return }
    [pscustomobject]@{ IsBoot=$false; IsSystem=$false; IsActive=($script:scenario -eq 'active'); Type='Basic'; IsShadowCopy=$false }
}
function Get-Volume {
    if ($script:scenario -eq 'unknown-volume') { return }
    [pscustomobject]@{ HealthStatus=$(if($script:scenario -eq 'unhealthy'){'Warning'}else{'Healthy'}) }
}
function Get-ItemProperty {
    if ($script:scenario -eq 'registry-error') { throw 'Registry denied' }
    if ($script:scenario -eq 'dump') {
        return [pscustomobject]@{ DumpFile='C:\Windows\MEMORY.DMP'; MinidumpDir='C:\Windows\Minidump'; DedicatedDumpFile='F:\mounted\dump.sys' }
    }
    [pscustomobject]@{}
}
function Get-CimInstance {
    param($ClassName, $ErrorAction)
    if ($script:scenario -eq 'cim-error') { throw 'CIM denied' }
    if ($ClassName -eq 'Win32_PageFileUsage' -and $script:scenario -eq 'pagefile') {
        return [pscustomobject]@{ Name='F:\mount\pagefile.sys' }
    }
    if ($ClassName -eq 'Win32_PageFileSetting' -and $script:scenario -eq 'configured-pagefile') {
        return [pscustomobject]@{ Name='F:\next-boot.sys' }
    }
    if ($ClassName -eq 'Win32_PageFileUsage' -and $script:scenario -eq 'unknown-path') {
        return [pscustomobject]@{ Name='\Device\Unknown\pagefile.sys' }
    }
    if ($ClassName -eq 'Win32_ShadowStorage' -and $script:scenario -eq 'storage') {
        return [pscustomobject]@{
            Volume=[pscustomobject]@{ DeviceID='\\?\Volume{12345678-1234-1234-1234-123456789abc}\' }
            DiffVolume=[pscustomobject]@{ DeviceID='\\?\Volume{12345678-1234-1234-1234-123456789def}\' }
        }
    }
    if ($ClassName -eq 'Win32_ShadowCopy' -and $script:scenario -eq 'shadow') {
        return [pscustomobject]@{ VolumeName='\\?\Volume{12345678-1234-1234-1234-123456789abc}\' }
    }
    if ($ClassName -eq 'Win32_ShadowStorage' -and $script:scenario -eq 'bad-reference') {
        return [pscustomobject]@{ Volume=$null; DiffVolume=$null }
    }
}

function Run-Scenario([string]$Name, [bool]$ShouldFail, [string]$Expected) {
    $script:scenario = $Name
    $capture = New-Object System.IO.StringWriter
    $old = [Console]::Out
    $failed = $false
    try {
        [Console]::SetOut($capture)
        try { . $guard } catch { $failed = $true }
    } finally { [Console]::SetOut($old) }
    if ($failed -ne $ShouldFail) { throw "Unexpected result: $Name failed=$failed" }
    if (!$ShouldFail -and !$capture.ToString().Contains($Expected)) { throw "Missing evidence: $Name" }
}
Run-Scenario 'empty' $false 'GUARD_OK'
Run-Scenario 'pagefile' $false 'PATH|F:\mount\pagefile.sys'
Run-Scenario 'configured-pagefile' $false 'PATH|F:\next-boot.sys'
Run-Scenario 'dump' $false 'PATH|F:\mounted\dump.sys'
Run-Scenario 'storage' $false 'VOLUME|\\?\Volume{12345678-1234-1234-1234-123456789def}\'
Run-Scenario 'shadow' $false 'VOLUME|\\?\Volume{12345678-1234-1234-1234-123456789abc}\'
Run-Scenario 'partition' $false 'GUARD_OK'
foreach ($name in @('boot','readonly','cim-error','registry-error','unknown-path','bad-reference','unhealthy','unknown-volume','active','missing-partition')) {
    Run-Scenario $name $true ''
}
'Target guard mocked scenarios PASS'

$script:scenario = 'empty'
$diagnostic = Join-Path $PSScriptRoot '../src/windows_shadowstorage.ps1'
$result = . $diagnostic
if ($result -notmatch 'query succeeded') { throw 'Empty shadow storage was not accepted' }
$script:scenario = 'cim-error'
$failed = $false
try { . $diagnostic } catch { $failed = $true }
if (!$failed) { throw 'Shadow storage query failure was ignored' }
'Shadow storage mocked scenarios PASS'
