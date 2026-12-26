#Requires -Version 5.1
<#
.SYNOPSIS
  Install Ultra and its standard library on Windows (x86_64 / arm64).
.EXAMPLE
  irm https://ultra.leostera.dev/install.ps1 | iex
.EXAMPLE
  & ([scriptblock]::Create((irm https://ultra.leostera.dev/install.ps1))) -Version v0.89
.EXAMPLE
  .\install.ps1 -Version v0.89 -Prefix "$HOME\.local" -NoStd
.PARAMETER Version
  Release tag, e.g. v0.89 or 0.89 (default: latest).
.PARAMETER Prefix
  Install prefix (<Prefix>\bin).
.PARAMETER InstallDir
  Destination bin directory (default: $HOME\.local\bin).
.PARAMETER Repo
  GitHub repository (default: leostera/ultralang).
.PARAMETER Archive
  Install from a local .tar.gz or .zip archive instead of downloading.
.PARAMETER Sha256Sums
  Verify a local archive against this checksum file.
.PARAMETER Quiet
  Suppress progress and suggestions. Use -Verbose for details.
.PARAMETER NoStd
  Skip running `ultra setup` to fetch the pinned std package.
.PARAMETER Offline
  Do not access network (skips `ultra setup` unless -StdArchive is provided).
.PARAMETER StdArchive
  Local std package .tar.gz passed to `ultra setup --archive`.
.PARAMETER CacheDir
  Package cache directory passed to `ultra setup --cache-dir`.
.PARAMETER Proxy
  Package proxy URL passed to `ultra setup --proxy`.
.PARAMETER NoModifyPath
  Skip adding InstallDir to User PATH.
#>
[CmdletBinding()]
param(
  [string]$Version = "",
  [string]$Prefix = "",
  [string]$InstallDir = "",
  [string]$Repo = "",
  [string]$Archive = "",
  [string]$Sha256Sums = "",
  [switch]$Quiet,
  [switch]$NoStd,
  [switch]$Offline,
  [string]$StdArchive = "",
  [string]$CacheDir = "",
  [string]$Proxy = "",
  [switch]$NoModifyPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# Flags win over legacy ULTRA_* env vars (kept only as silent back-compat).
$Repo = if ($PSBoundParameters.ContainsKey("Repo") -and $Repo) { $Repo } elseif ($env:ULTRA_REPO) { $env:ULTRA_REPO } else { "leostera/ultralang" }
$Version = if ($PSBoundParameters.ContainsKey("Version") -and $Version) { $Version } elseif ($env:ULTRA_VERSION) { $env:ULTRA_VERSION } else { "latest" }
$HasPrefix = $PSBoundParameters.ContainsKey("Prefix") -and $Prefix
$InstallDir = if ($PSBoundParameters.ContainsKey("InstallDir") -and $InstallDir) {
  $InstallDir
} elseif ($HasPrefix) {
  Join-Path ($Prefix.TrimEnd('\', '/')) "bin"
} elseif ($env:ULTRA_INSTALL_DIR) {
  $env:ULTRA_INSTALL_DIR
} else {
  Join-Path $HOME ".local\bin"
}
$LocalArchive = if ($PSBoundParameters.ContainsKey("Archive") -and $Archive) { $Archive } else { $env:ULTRA_ARCHIVE }
$SkipModifyPath = $NoModifyPath.IsPresent -or ($env:ULTRA_NO_MODIFY_PATH -eq "1")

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
    Fail "Invalid -Version='$Version' (expected 'latest', 'vMAJOR.MINOR' such as v0.89, or legacy 'vMAJOR.MINOR.PATCH')."
  }
  return "https://github.com/$Repo/releases/download/$tag"
}

function Parse-Checksums([string]$Path) {
  $map = @{}
  foreach ($rawLine in (Get-Content -LiteralPath $Path -Encoding UTF8)) {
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
    # The v0.89 zip contains only ultrac.exe. Its tarball contains
    # both native binaries and the standard library.
    "ultralang-windows-$Arch.tar.gz",
    "ultralang-windows-$Arch.zip",
    "ultralang-*-$Arch-pc-windows-msvc.zip",
    "ultralang-*-$Arch-pc-windows-gnu.zip"
  )
  foreach ($pattern in $patterns) {
    foreach ($name in ($Checksums.Keys | Sort-Object)) {
      if ($name -notmatch '[\\/]' -and $name -like $pattern) {
        return $name
      }
    }
  }
  return $null
}

function Write-Stage([string]$Message) {
  if ($Quiet) { return }
  if ([Console]::IsOutputRedirected) { Write-Verbose $Message }
  else { Write-Host "  $Message" }
}

function Get-Download([string]$Url, [string]$Destination) {
  $ProgressPreference = "SilentlyContinue"
  Write-Verbose $Url
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Destination
  } catch {
    Fail "Could not download $Url. Check your connection and -Version."
  }
}

function Quote-CommandPath([string]$Path) {
  return "'" + $Path.Replace("'", "''") + "'"
}

function Install-Library([string]$Source, [string]$Label) {
  $prefixDir = $InstallDir
  if ((Split-Path -Leaf $prefixDir) -eq "bin") { $prefixDir = Split-Path -Parent $prefixDir }
  $release = Join-Path $prefixDir "share\ultralang\$Label"
  $library = Join-Path $release "lib"
  New-Item -ItemType Directory -Path $release -Force | Out-Null
  if (Test-Path -LiteralPath $library) {
    # Never mix two different versions of the library during an upgrade.
    foreach ($inputFile in Get-ChildItem -LiteralPath $Source -Recurse -File) {
      $relative = $inputFile.FullName.Substring($Source.Length + 1)
      $target = Join-Path $library $relative
      if (-not (Test-Path -LiteralPath $target -PathType Leaf) -or
          ((Get-FileHash -LiteralPath $target).Hash -ne (Get-FileHash -LiteralPath $inputFile.FullName).Hash)) {
        Fail "The library at $library has changed. Choose a fresh -Prefix."
      }
    }
  } else {
    $stage = Join-Path $release ([Guid]::NewGuid().ToString("N"))
    try {
      Copy-Item -LiteralPath $Source -Destination $stage -Recurse
      Move-Item -LiteralPath $stage -Destination $library
    } finally {
      if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
    }
  }

  # Sourcing this file affects only the shell that runs it.
  $activation = Join-Path $release "activate.ps1"
  $commands = @(
    '$ultraBin = ' + (Quote-CommandPath $InstallDir)
    '$ultraLib = ' + (Quote-CommandPath $library)
    'if (($env:Path -split ";")[0] -ne $ultraBin) { $env:Path = "$ultraBin;$env:Path" }'
    'if (-not $env:ULTRA_LIB_PATH) { $env:ULTRA_LIB_PATH = $ultraLib }'
    'elseif (($env:ULTRA_LIB_PATH -split ";") -notcontains $ultraLib) { $env:ULTRA_LIB_PATH += ";$ultraLib" }'
    'Remove-Variable ultraBin, ultraLib'
  )
  Set-Content -LiteralPath $activation -Value $commands -Encoding UTF8
  return $activation
}

$Arch = Get-Arch
$BaseUrl = Get-ReleaseBaseUrl
$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("ultralang-install-" + [System.Guid]::NewGuid().ToString("N"))

try {
  if ($Offline -and -not $LocalArchive) { Fail "-Offline requires -Archive <path>. Add -StdArchive to install the standard library offline." }
  if ($Sha256Sums -and -not $LocalArchive) { Fail "-Sha256Sums requires -Archive <path>." }
  if (-not $NoStd -and $StdArchive -and -not (Test-Path -LiteralPath $StdArchive -PathType Leaf)) {
    Fail "-StdArchive not found: $StdArchive"
  }
  New-Item -ItemType Directory -Path $TempDir -Force | Out-Null
  Write-Stage "Installing Ultra for Windows $Arch"
  Write-Verbose "Destination $InstallDir"
  $SumsPath = $Sha256Sums
  if ($LocalArchive) {
    if (-not (Test-Path -LiteralPath $LocalArchive -PathType Leaf)) { Fail "Local archive not found: $LocalArchive" }
    $ArchiveName = Split-Path -Leaf $LocalArchive
    $ArchivePath = $LocalArchive
    if ($SumsPath) { $Checksums = Parse-Checksums $SumsPath }
  } else {
    $SumsPath = Join-Path $TempDir "SHA256SUMS.txt"
    Write-Stage "Fetching release checksums ($Version)"
    Get-Download "$BaseUrl/SHA256SUMS.txt" $SumsPath
    $Checksums = Parse-Checksums $SumsPath
    $ArchiveName = Select-Archive $Checksums $Arch
    if (-not $ArchiveName) {
      Fail "No archive for Windows $Arch in release $Version. Check https://github.com/$Repo/releases."
    }
    $ArchivePath = Join-Path $TempDir $ArchiveName
    Write-Stage "Downloading $ArchiveName"
    Get-Download "$BaseUrl/$ArchiveName" $ArchivePath
  }

  if ($SumsPath) {
    $expected = $Checksums[$ArchiveName]
    if (-not $expected) { $expected = $Checksums["packages/$ArchiveName"] }
    if (-not $expected) { Fail "No checksum for $ArchiveName in $SumsPath." }
    $actual = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
      Fail "SHA-256 verification failed for $ArchiveName. Download the archive and checksums again."
    }
    Write-Stage "Verified $ArchiveName with SHA-256"
    Write-Verbose $actual
  } else {
    Write-Warning "No checksum supplied for $ArchiveName. Use -Sha256Sums to verify a local archive."
  }

  $ExtractDir = Join-Path $TempDir "extract"
  New-Item -ItemType Directory -Path $ExtractDir -Force | Out-Null
  if ($ArchiveName.EndsWith(".zip")) {
    Expand-Archive -LiteralPath $ArchivePath -DestinationPath $ExtractDir
  } elseif ($ArchiveName.EndsWith(".tar.gz")) {
    if (-not (Get-Command tar.exe -ErrorAction SilentlyContinue)) { Fail "Install tar.exe to unpack $ArchiveName." }
    & tar.exe -xzf $ArchivePath -C $ExtractDir
    if ($LASTEXITCODE -ne 0) { Fail "Failed to extract $ArchiveName using tar.exe." }
  } else {
    Fail "Unsupported archive format: $ArchiveName"
  }

  $bundled = Get-ChildItem -LiteralPath $ExtractDir -Recurse -Directory -Filter lib |
    Where-Object { $_.FullName -match '[\\/]share[\\/]ultralang[\\/]lib$' } | Select-Object -First 1
  if ($bundled -and -not $NoStd -and $StdArchive) {
    Fail "This release bundles its standard library. Omit -StdArchive or choose a release with 'ultra setup'."
  }
  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
  $InstallDir = (Get-Item -LiteralPath $InstallDir).FullName
  $Installed = @()
  foreach ($bin in @("ultra.exe", "ultrac.exe")) {
    $found = Get-ChildItem -LiteralPath $ExtractDir -Recurse -File -Filter $bin | Select-Object -First 1
    if ($null -ne $found) {
      $dest = Join-Path $InstallDir $bin
      if (Test-Path -LiteralPath $dest -PathType Container) { Fail "$dest is a directory. Choose a different -InstallDir." }
      Copy-Item -LiteralPath $found.FullName -Destination $dest -Force
      $legacyCmd = Join-Path $InstallDir ([IO.Path]::GetFileNameWithoutExtension($bin) + ".cmd")
      if (Test-Path -LiteralPath $legacyCmd -PathType Leaf) { Remove-Item -LiteralPath $legacyCmd -Force }
      $Installed += $bin
    }
  }

  if (-not $Installed.Count) { Fail "Archive $ArchiveName did not contain 'ultra.exe' or 'ultrac.exe'." }
  $primary = [IO.Path]::GetFileNameWithoutExtension($Installed[0])
  $primaryPath = Join-Path $InstallDir $Installed[0]
  $versionText = & $primaryPath --version | Select-Object -First 1
  $label = ""
  if ($versionText -match '^ultrac? (v\d+\.\d+(?:\.\d+)?)$') { $label = $Matches[1] }
  $libStatus = ""
  $activation = ""
  if ($NoStd) {
    $libStatus = "Standard library skipped (-NoStd). Reinstall without -NoStd to include it."
  } elseif ($bundled) {
    Write-Stage "Installing the bundled standard library"
    if (-not $label) { $label = (Get-FileHash -LiteralPath $ArchivePath).Hash }
    $activation = Install-Library $bundled.FullName $label
    $libStatus = "Standard library installed from the release archive"
  } elseif ($primary -eq "ultra") {
    if ($Offline -and -not $StdArchive) {
      $libStatus = "Standard library skipped (-Offline). Run 'ultra setup' when online."
    } else {
      & $primaryPath setup --help *> $null
      if ($LASTEXITCODE -eq 0) {
        $setupArgs = @("setup")
        if ($StdArchive) { $setupArgs += @("--archive", $StdArchive) }
        if ($CacheDir) { $setupArgs += @("--cache-dir", $CacheDir) }
        if ($Proxy) { $setupArgs += @("--proxy", $Proxy) }
        if ($Offline) { $setupArgs += "--offline" }
        Write-Stage "Setting up the pinned standard library"
        $output = & $primaryPath @setupArgs
        if ($LASTEXITCODE -ne 0) {
          $retry = "& $(Quote-CommandPath $primaryPath) setup"
          if ($StdArchive) { $retry += " --archive $(Quote-CommandPath $StdArchive)" }
          if ($CacheDir) { $retry += " --cache-dir $(Quote-CommandPath $CacheDir)" }
          if ($Offline) { $retry += " --offline" }
          if ($Proxy) { $retry += " --proxy '<your proxy URL>'" }
          Fail "The tools are installed, but standard library setup failed. Retry with $retry"
        }
        if ($output) { Write-Verbose ($output -join " ") }
        $libStatus = "Standard library ready"
      } else {
        $libStatus = "This release has no setup command. Supply your library with --lib-dir."
      }
    }
  }

  if (-not $SkipModifyPath) {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $segments = $userPath -split ';' | Where-Object { $_ } | ForEach-Object { $_.TrimEnd('\') }
    if ($segments -notcontains $InstallDir) {
      $newPath = if ($userPath) { "$userPath;$InstallDir" } else { $InstallDir }
      [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
      Write-Verbose "Added $InstallDir to your user PATH."
    }
    if (($env:Path -split ';') -notcontains $InstallDir) { $env:Path = "$InstallDir;$env:Path" }
  }

  $versionLabel = if ($label) { " ($label)" } else { "" }
  Write-Info ("Installed: " + ($Installed -join " ") + "$versionLabel -> $InstallDir")
  if ($libStatus) { Write-Info $libStatus }
  if ($activation) {
    Write-Info ""
    Write-Info "Activate Ultra in this shell"
    Write-Info ("  . " + (Quote-CommandPath $activation))
  } elseif (-not $Quiet) {
    $resolved = Get-Command $primary -ErrorAction SilentlyContinue
    if (-not $resolved -or $resolved.Source -ne $primaryPath) {
      Write-Info "Use this installation in your current shell"
      Write-Info ('  $env:Path = ' + (Quote-CommandPath "$InstallDir;") + ' + $env:Path')
    } else {
      Write-Info "Try the installed tool"
    }
  }
  if (-not $Quiet) { Write-Info "  $primary --help" }
} finally {
  if (Test-Path -LiteralPath $TempDir) {
    Remove-Item -LiteralPath $TempDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
