$ErrorActionPreference = 'Stop'
$items = @(Get-CimInstance Win32_ShadowStorage -ErrorAction Stop)
if ($items.Count -eq 0) {
    'No shadow-storage associations configured (query succeeded).'
} else {
    $items | Select-Object Volume, DiffVolume, UsedSpace, AllocatedSpace, MaxSpace |
        Format-List | Out-String -Width 240
}
