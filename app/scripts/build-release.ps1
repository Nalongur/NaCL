[CmdletBinding()]
param(
    [switch]$NoBundle,
    [string]$ArtifactsDirectory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$appDir = Split-Path $PSScriptRoot -Parent
$repoDir = Split-Path $appDir -Parent
$savedFlags = $env:CARGO_ENCODED_RUSTFLAGS
$savedTarget = $env:CARGO_TARGET_DIR
$customArtifacts = $null
if ($PSBoundParameters.ContainsKey('ArtifactsDirectory')) {
    if ([string]::IsNullOrWhiteSpace($ArtifactsDirectory)) { throw 'ArtifactsDirectory cannot be empty.' }
    $candidate = if ([IO.Path]::IsPathRooted($ArtifactsDirectory)) { $ArtifactsDirectory } else { Join-Path $appDir $ArtifactsDirectory }
    $customArtifacts = [IO.Path]::GetFullPath($candidate).TrimEnd('\', '/')
    $ancestor = $customArtifacts
    while ($ancestor) {
        $entry = Get-Item -LiteralPath $ancestor -Force -ErrorAction SilentlyContinue
        if ($entry -and ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'ArtifactsDirectory cannot use a symbolic link or junction in its path.'
        }
        $parent = [IO.Path]::GetDirectoryName($ancestor)
        if (-not $parent -or $parent -eq $ancestor) { break }
        $ancestor = $parent
    }
    $protected = @(
        (Join-Path $appDir 'src'), (Join-Path $appDir 'src-tauri'),
        (Join-Path $appDir 'crates'), (Join-Path $repoDir '.git')
    )
    foreach ($base in @($env:APPDATA, $env:LOCALAPPDATA)) {
        if ($base) { $protected += Join-Path $base 'NaCL' }
    }
    if ($env:APPDATA) {
        $storageFile = Join-Path $env:APPDATA 'NaCL/config/storage-paths.json'
        if (Test-Path -LiteralPath $storageFile -PathType Leaf) {
            $storage = Get-Content -LiteralPath $storageFile -Raw | ConvertFrom-Json
            foreach ($key in @('activeGameDirectory', 'instancesDirectory', 'cacheDirectory')) {
                $property = $storage.PSObject.Properties[$key]
                if ($property -and $property.Value) { $protected += [string]$property.Value }
            }
            $directories = $storage.PSObject.Properties['gameDirectories']
            if ($directories -and $directories.Value) {
                foreach ($entry in $directories.Value) {
                    foreach ($key in @('path', 'legacyInstancesDirectory')) {
                        $property = $entry.PSObject.Properties[$key]
                        if ($property -and $property.Value) { $protected += [string]$property.Value }
                    }
                }
            }
        }
    }
    if ($customArtifacts -eq [IO.Path]::GetPathRoot($customArtifacts).TrimEnd('\', '/') -or
        $customArtifacts -eq [IO.Path]::GetFullPath($repoDir).TrimEnd('\', '/') -or
        $customArtifacts -eq [IO.Path]::GetFullPath($appDir).TrimEnd('\', '/') -or
        $customArtifacts -match '(?i)(?:^|[\\/])\.minecraft(?:[\\/]|$)') {
        throw 'ArtifactsDirectory cannot be a source root or Minecraft game directory.'
    }
    foreach ($path in $protected) {
        $normalized = [IO.Path]::GetFullPath($path).TrimEnd('\', '/')
        if ($customArtifacts -eq $normalized -or
            $customArtifacts.StartsWith($normalized + '\', [StringComparison]::OrdinalIgnoreCase) -or
            $normalized.StartsWith($customArtifacts + '\', [StringComparison]::OrdinalIgnoreCase)) {
            throw 'ArtifactsDirectory overlaps source files or a configured data directory.'
        }
    }
    if (Test-Path -LiteralPath $customArtifacts) {
        throw 'ArtifactsDirectory already exists; refusing to overwrite existing artifacts.'
    }
}
$mappings = @(
    @{ Path = $env:USERPROFILE; Replacement = '/build/home' },
    @{ Path = [Environment]::GetFolderPath('UserProfile'); Replacement = '/build/home' },
    @{ Path = $repoDir; Replacement = '/build/project' },
    @{ Path = $env:CARGO_HOME; Replacement = '/build/cargo' },
    @{ Path = $env:RUSTUP_HOME; Replacement = '/build/rustup' },
    @{ Path = $env:TEMP; Replacement = '/build/tmp' }
)

try {
    $flags = @()
    if ($savedFlags) {
        $flags += $savedFlags -split [char]31
    } elseif ($env:RUSTFLAGS) {
        $flags += $env:RUSTFLAGS -split '\s+' | Where-Object { $_ }
    }
    foreach ($mapping in $mappings) {
        if ($mapping.Path) {
            $flags += '--remap-path-prefix=' + $mapping.Path + '=' + $mapping.Replacement
        }
    }
    $flags += @('-C', 'strip=debuginfo', '-C', 'link-arg=/PDBALTPATH:nacl.pdb')
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    if (-not $env:CARGO_TARGET_DIR) {
        $env:CARGO_TARGET_DIR = Join-Path $appDir 'target/privacy-build'
    }
    if (-not [IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
        $env:CARGO_TARGET_DIR = Join-Path $appDir $env:CARGO_TARGET_DIR
    }

    Push-Location $appDir
    try {
        & npm.cmd run tauri -- build --no-bundle
        if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }

        $releaseDir = Join-Path $env:CARGO_TARGET_DIR 'release'
        $exe = Join-Path $releaseDir 'nacl.exe'
        $bytes = [IO.File]::ReadAllBytes($exe)
        $texts = @(
            [Text.Encoding]::UTF8.GetString($bytes)
            # Embedded UTF-16LE strings can start at either byte alignment.
            for ($offset = 0; $offset -lt 2 -and $offset -lt $bytes.Length; $offset++) {
                [Text.Encoding]::Unicode.GetString($bytes, $offset, $bytes.Length - $offset)
            }
        )
        foreach ($text in $texts) {
            foreach ($mapping in $mappings) {
                if (-not $mapping.Path) { continue }
                foreach ($prefix in @($mapping.Path, $mapping.Path.Replace('\', '/'))) {
                    if ($text.IndexOf($prefix, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                        throw 'Release executable contains a local build path; publication blocked.'
                    }
                }
            }
            if ($text -match '(?i)[a-z]:[\\/]Users[\\/](?!Public[\\/]|Default[\\/])[^\\/\x00\r\n]{1,64}[\\/]') {
                throw 'Release executable contains a user-directory path; publication blocked.'
            }
        }

        $version = (Get-Content -LiteralPath (Join-Path $appDir 'package.json') -Raw | ConvertFrom-Json).version
        $folder = if ($NoBundle) { "$version-portable" } else { $version }
        $artifacts = if ($customArtifacts) { $customArtifacts } else { Join-Path $appDir "target/privacy-artifacts/$folder" }
        $prefix = "NaCL_${version}_windows-x64"
        # Bundling can patch nacl.exe. Keep the portable bytes that passed the privacy check.
        $payloads = [ordered]@{ "$prefix-portable.exe" = $bytes }
        if (-not $NoBundle) {
            & npm.cmd run tauri -- bundle --bundles msi,nsis --ci
            if ($LASTEXITCODE -ne 0) { throw 'Release packaging failed.' }
            $payloads["$prefix-setup.exe"] = [IO.File]::ReadAllBytes((Join-Path $releaseDir "bundle/nsis/NaCL_${version}_x64-setup.exe"))
            $payloads["$prefix.msi"] = [IO.File]::ReadAllBytes((Join-Path $releaseDir "bundle/msi/NaCL_${version}_x64_en-US.msi"))
        }

        New-Item -ItemType Directory -Force -Path $artifacts | Out-Null
        $sha256 = [Security.Cryptography.SHA256]::Create()
        try {
            $lines = foreach ($name in $payloads.Keys) {
                [IO.File]::WriteAllBytes((Join-Path $artifacts $name), $payloads[$name])
                $hash = [BitConverter]::ToString($sha256.ComputeHash($payloads[$name])).Replace('-', '').ToLowerInvariant()
                "$hash  $name"
            }
        } finally {
            $sha256.Dispose()
        }
        [IO.File]::WriteAllLines((Join-Path $artifacts 'SHA256SUMS.txt'), [string[]]$lines, [Text.Encoding]::ASCII)
        Write-Host 'Release executable privacy check passed.'
        @($payloads.Keys) + 'SHA256SUMS.txt' | ForEach-Object {
            Get-Item -LiteralPath (Join-Path $artifacts $_)
        } | Select-Object Name, Length
    } finally {
        Pop-Location
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $savedFlags
    $env:CARGO_TARGET_DIR = $savedTarget
}
