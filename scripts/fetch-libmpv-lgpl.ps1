param(
  [string]$TargetDir = ""
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($TargetDir)) {
  $TargetDir = Split-Path -Parent $MyInvocation.MyCommand.Path
}
New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null

Write-Host "Querying latest LGPL x86_64 (non-v3) build from zhongfly/mpv-winbuild..."
$Release = Invoke-RestMethod -Uri "https://api.github.com/repos/zhongfly/mpv-winbuild/releases/latest" -Headers @{ "User-Agent" = "Quarkoad-Fetcher/0.1" }
$Asset = $Release.assets | Where-Object {
  $_.name -match '^mpv-dev-lgpl-x86_64-[0-9].*\.7z$'
} | Select-Object -First 1

if (-not $Asset) {
  throw "Could not find a non-v3 LGPL x86_64 archive in the latest release."
}

$ArchivePath = Join-Path $TargetDir $Asset.name
Write-Host "Downloading $($Asset.name) ($($Asset.size) bytes)..."
Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $ArchivePath

$DllPath = Join-Path $TargetDir "libmpv-2.dll"
$SevenZip = Get-Command 7z -ErrorAction SilentlyContinue
if ($SevenZip) {
  & $SevenZip.Source e -y "-o$TargetDir" $ArchivePath "libmpv-2.dll" | Out-Null
} else {
  $Tar = Get-Command tar -ErrorAction SilentlyContinue
  if (-not $Tar) {
    throw "Neither 7z nor tar found. Please extract libmpv-2.dll from $ArchivePath manually."
  }
  & $Tar.Source -xf $ArchivePath -C $TargetDir "libmpv-2.dll"
}

Remove-Item -Force $ArchivePath

if (-not (Test-Path $DllPath)) {
  throw "libmpv-2.dll was not extracted."
}

$Bytes = [System.IO.File]::ReadAllBytes($DllPath)
$PeOffset = [System.BitConverter]::ToUInt32($Bytes, 0x3C)
$Machine = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 4)
$Chars = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 22)
$OptMagic = [System.BitConverter]::ToUInt16($Bytes, $PeOffset + 24)
if ($Bytes[0] -ne 0x4D -or $Bytes[1] -ne 0x5A -or $Machine -ne 0x8664 -or $OptMagic -ne 0x020B -or ($Chars -band 0x2000) -eq 0) {
  throw "Extracted file failed PE32+ x86_64 DLL validation."
}

Write-Host "Verified LGPL libmpv-2.dll at: $DllPath"
Write-Host "License: LGPL-2.1+ (dynamically loaded, user-replaceable)."
Write-Host "Upstream source: https://github.com/zhongfly/mpv-winbuild"
