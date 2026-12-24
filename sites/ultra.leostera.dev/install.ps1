#Requires -Version 5.1
<#
.SYNOPSIS
  UltraLang installer for Windows (x86_64 / arm64) — installs `ultra.exe`, `ultrac.exe`, and stdlib.
.EXAMPLE
  irm https://ultra.leostera.dev/install.ps1 | iex
.NOTES
  Optional environment variables:
    ULTRA_INSTALL_DIR     Destination bin directory (default: $HOME\.local\bin)
    ULTRA_SHARE_DIR       Destination share directory (default: <prefix>\share\ultralang)
    ULTRA_VERSION         Release tag, e.g. v0.89 (default: latest)
    ULTRA_REPO            GitHub repository (default: leostera/ultralang)
    ULTRA_ARCHIVE         Install from a local .tar.gz or .zip archive
    ULTRA_NO_MODIFY_PATH  Set to "1" to skip adding ULTRA_INSTALL_DIR to User PATH
#>

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repo = if ($env:ULTRA_REPO) { $env:ULTRA_REPO } else { "leostera/ultralang" }
$Version = if ($env:ULTRA_VERSION) { $env:ULTRA_VERSION } else { "latest" }
$InstallDir = if ($env:ULTRA_INSTALL_DIR) { $env:ULTRA_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }
$ShareDir = if ($env:ULTRA_SHARE_DIR) {
  $env:ULTRA_SHARE_DIR
} elseif ($InstallDir.TrimEnd('\', '/') -like "*\bin" -or $InstallDir.TrimEnd('\', '/') -like "*/bin") {
  Join-Path (Split-Path -Parent $InstallDir.TrimEnd('\', '/')) "share\ultralang"
} else {
  Join-Path $InstallDir "share\ultralang"
}
$LocalArchive = $env:ULTRA_ARCHIVE

function Write-Info([string]$Message) {
  Write-Host $Message
}

function Fail([string]$Message) {
  Write-Error $Message
  exit 1
}

function Get-Arch {
  $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
  switch ($arch.ToUpperInvariant()) {
    "X64" { return "x86_64" }
    "AMD64" { return "x86_64" }
    "ARM64" { return "arm64" }
    default {
      Fail "Unsupported Windows architecture: $arch (UltraLang Windows binaries target x86_64 and arm64)."
    }
  }
}

function Get-ReleaseBaseUrl {
  if ($Version -eq "latest") {
    return "https://github.com/$Repo/releases/latest/download"
  }
  $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
  # Accept two-part (v0.89) and legacy three-part (v0.88.2) version tags.
  if ($tag -notmatch '^v[0-9]+\.[0-9]+(\.[0-9]+)?$') {
    Fail "Invalid ULTRA_VERSION='$Version' (expected 'latest', 'vMAJOR.MINOR' such as v0.89, or legacy 'vMAJOR.MINOR.PATCH')."
  }
  return "https://github.com/$Repo/releases/download/$tag"
}

function Parse-Checksums([string]$Path) {
  $map = @{}
  foreach ($rawLine in (Get-Content -Path $Path -Encoding UTF8)) {
    $line = $rawLine.Trim()
    if (-not $line) { continue }
    $parts = $line -split '\s+', 2
    if ($parts.Length -eq 2) {
      $hash = $parts[0].Trim().ToLowerInvariant()
      $name = $parts[1].Trim().TrimStart('*')
      $map[$name] = $hash
    }
  }
  return $map
}

function Select-Archive([hashtable]$Checksums, [string]$Arch) {
  $patterns = @(
    "ultralang-windows-$Arch.zip",
    "ultralang-windows-$Arch.tar.gz",
    "ultralang-*-$Arch-pc-windows-msvc.zip",
    "ultralang-*-$Arch-pc-windows-gnu.zip"
  )
  foreach ($pattern in $patterns) {
    foreach ($name in ($Checksums.Keys | Sort-Object)) {
      if ($name -like $pattern) {
        return $name
      }
    }
  }
  return $null
}

$Arch = Get-Arch
$BaseUrl = Get-ReleaseBaseUrl
$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("ultralang-install-" + [System.Guid]::NewGuid().ToString("N"))

try {
  New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

  Write-Info "UltraLang installer"
  Write-Info "  platform:    windows/$Arch"
  if ($LocalArchive) {
    if (-not (Test-Path $LocalArchive)) { Fail "Local archive not found: $LocalArchive" }
    $ArchiveName = Split-Path -Leaf $LocalArchive
    $ArchivePath = $LocalArchive
    Write-Info "  archive:     $ArchivePath"
    Write-Info "  destination: $InstallDir"
  } else {
    Write-Info "  release:     $BaseUrl"
    Write-Info "  destination: $InstallDir"

    $SumsPath = Join-Path $TempDir "SHA256SUMS.txt"
    Write-Info "Fetching SHA256SUMS.txt..."
    Invoke-WebRequest -UseBasicParsing -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

    $Checksums = Parse-Checksums -Path $SumsPath
    $ArchiveName = Select-Archive -Checksums $Checksums -Arch $Arch
    if (-not $ArchiveName) {
      Fail "No Windows $Arch archive found in SHA256SUMS.txt."
    }

    $ExpectedHash = $Checksums[$ArchiveName]
    $ArchiveUrl = "$BaseUrl/$ArchiveName"
    $ArchivePath = Join-Path $TempDir $ArchiveName

    Write-Info "Downloading $ArchiveName..."
    Invoke-WebRequest -UseBasicParsing -Uri $ArchiveUrl -OutFile $ArchivePath

    $ActualHash = (Get-FileHash -Path $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualHash -ne $ExpectedHash) {
      Fail "SHA-256 verification failed for $ArchiveName!`n  expected: $ExpectedHash`n  actual:   $ActualHash"
    }
    Write-Info "Verified SHA-256: $ActualHash"
  }

  $ExtractDir = Join-Path $TempDir "extract"
  New-Item -ItemType Directory -Path $ExtractDir -Force | Out-Null

  if ($ArchiveName.EndsWith(".zip")) {
    Expand-Archive -Path $ArchivePath -DestinationPath $ExtractDir -Force
  } elseif ($ArchiveName.EndsWith(".tar.gz")) {
    & tar.exe -xzf $ArchivePath -C $ExtractDir
    if ($LASTEXITCODE -ne 0) { Fail "Failed to extract $ArchiveName using tar.exe." }
  } else {
    Fail "Unsupported archive format: $ArchiveName"
  }

  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

  $InstalledLib = $null
  $foundLib = Get-ChildItem -Path $ExtractDir -Recurse -Directory | Where-Object {
    $_.FullName -match '[/\\]share[/\\]ultralang[/\\]lib$'
  } | Select-Object -First 1
  if ($null -ne $foundLib) {
    New-Item -ItemType Directory -Path $ShareDir -Force | Out-Null
    $LibDest = Join-Path $ShareDir "lib"
    if (Test-Path $LibDest) { Remove-Item -Path $LibDest -Recurse -Force }
    Copy-Item -Path $foundLib.FullName -Destination $LibDest -Recurse -Force
    $InstalledLib = $LibDest
  }

  $Installed = @()
  foreach ($bin in @("ultra.exe", "ultrac.exe")) {
    $found = Get-ChildItem -Path $ExtractDir -Recurse -File -Filter $bin | Select-Object -First 1
    if ($null -ne $found) {
      $dest = Join-Path $InstallDir $bin
      Copy-Item -Path $found.FullName -Destination $dest -Force
      $Installed += $bin
    }
  }

  if ($Installed.Count -eq 0) {
    Fail "Archive $ArchiveName did not contain 'ultra.exe' or 'ultrac.exe'."
  }

  Write-Info ""
  Write-Info ("Installed: " + ($Installed -join ", ") + " -> $InstallDir")
  if ($InstalledLib) {
    Write-Info "Stdlib:    $InstalledLib"
    if ($env:ULTRA_NO_MODIFY_PATH -ne "1") {
      $userLib = [Environment]::GetEnvironmentVariable("ULTRA_LIB_PATH", "User")
      $libSegs = @()
      if ($userLib) {
        $libSegs = $userLib -split ';' | Where-Object { $_ -and $_.Trim() -ne "" }
      }
      $hasLib = $false
      foreach ($seg in $libSegs) {
        if ($seg.TrimEnd('\', '/').Equals($InstalledLib.TrimEnd('\', '/'), [System.StringComparison]::OrdinalIgnoreCase)) {
          $hasLib = $true
          break
        }
      }
      if (-not $hasLib) {
        $newLib = if ($userLib) { "$userLib;$InstalledLib" } else { $InstalledLib }
        [Environment]::SetEnvironmentVariable("ULTRA_LIB_PATH", $newLib, "User")
        if ($env:ULTRA_LIB_PATH) {
          if ($env:ULTRA_LIB_PATH -notlike "*$InstalledLib*") { $env:ULTRA_LIB_PATH = "$($env:ULTRA_LIB_PATH);$InstalledLib" }
        } else {
          $env:ULTRA_LIB_PATH = $InstalledLib
        }
        Write-Info "Added $InstalledLib to User ULTRA_LIB_PATH (restart new terminals to pick it up)."
      }
    }
  }

  if ($env:ULTRA_NO_MODIFY_PATH -ne "1") {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $segments = @()
    if ($userPath) {
      $segments = $userPath -split ';' | Where-Object { $_ -and $_.Trim() -ne "" }
    }
    $alreadyInPath = $false
    foreach ($seg in $segments) {
      if ($seg.TrimEnd('\').Equals($InstallDir.TrimEnd('\'), [System.StringComparison]::OrdinalIgnoreCase)) {
        $alreadyInPath = $true
        break
      }
    }
    if (-not $alreadyInPath) {
      $newPath = if ($userPath) { "$userPath;$InstallDir" } else { $InstallDir }
      [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
      if ($env:Path -notlike "*$InstallDir*") {
        $env:Path = "$InstallDir;$env:Path"
      }
      Write-Info "Added $InstallDir to your User PATH (restart new terminals to pick it up)."
    }
  }

  $hasUltra = $Installed -contains "ultra.exe"
  $hasUltrac = $Installed -contains "ultrac.exe"
  $readyCmd = if ($hasUltra -and $hasUltrac) { "'ultra --help' or 'ultrac --help'" }
    elseif ($hasUltra) { "'ultra --help'" }
    else { "'ultrac --help'" }

  Write-Info ""
  Write-Info "Ready! Run $readyCmd to get started."
} finally {
  if (Test-Path $TempDir) {
    Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
