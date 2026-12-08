# Compact the WSL distro's ext4.vhdx after scripts/clean-build.sh.
#
# Run this from Windows PowerShell, not from inside WSL. It shuts the distro
# down, marks the virtual disk sparse (WSL 2.0+) and prints the file size.
# Requires an up-to-date WSL; run as Administrator if the sparse conversion
# is refused.
param(
    [string]$Distro = "Ubuntu-24.04"
)

$ErrorActionPreference = "Stop"

$base = $null
Get-ChildItem "HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss" | ForEach-Object {
    $props = Get-ItemProperty $_.PSPath
    if ($props.DistributionName -eq $Distro) {
        $base = $props.BasePath
    }
}
if (-not $base) {
    Write-Error "WSL distro '$Distro' was not found"
}
$vhdx = Join-Path $base "ext4.vhdx"

function Show-Size {
    param([string]$Path)
    if (Test-Path $Path) {
        $item = Get-Item $Path
        "{0:N2} GB  {1}" -f ($item.Length / 1GB), $Path
    }
}

Write-Host "before:"
Show-Size $vhdx

Write-Host "shutting down WSL..."
wsl --shutdown

Write-Host "marking the virtual disk sparse..."
wsl --manage $Distro --set-sparse true

Write-Host "after:"
Show-Size $vhdx
Write-Host "start WSL again with: wsl -d $Distro"