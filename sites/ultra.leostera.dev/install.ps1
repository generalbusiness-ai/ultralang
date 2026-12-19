#Requires -Version 5.1
<#
.SYNOPSIS
  UltraLang installer for Windows x86_64 — installs `ultra.exe` and `ultrac.exe`.
.EXAMPLE
  irm https://ultra.leostera.dev/install.ps1 | iex
.NOTES
  Optional environment variables:
    ULTRA_INSTALL_DIR     Destination directory (default: $HOME\.local\bin)
    ULTRA_VERSION         Release tag, e.g. v0.65.0 (default: latest)
    ULTRA_REPO            GitHub repository (default: leostera/ultralang)
    ULTRA_NO_MODIFY_PATH  Set to "1" to skip adding ULTRA_INSTALL_DIR to User PATH
#>

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Repo = if ($env:ULTRA_REPO) { $env:ULTRA_REPO } else { "leostera/ultralang" }
$Version = if ($env:ULTRA_VERSION) { $env:ULTRA_VERSION } else { "latest" }
$InstallDir = if ($env:ULTRA_INSTALL_DIR) { $env:ULTRA_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }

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
    default {
      Fail "Unsupported Windows architecture: $arch (UltraLang Windows binaries target x86_64)."
    }
  }
}

function Get-ReleaseBaseUrl {
  if ($Version -eq "latest") {
    return "https://github.com/$Repo/releases/latest/download"
  }
  $tag = if ($Version.StartsWith("v")) { $Version } else { "v$Version" }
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

  Write-Info ""
  Write-Info "Ready! Run 'ultra --help' or 'ultrac --help' to get started."
} finally {
  if (Test-Path $TempDir) {
    Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
