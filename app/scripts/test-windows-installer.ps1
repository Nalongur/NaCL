#requires -Version 7.2
param([Parameter(Mandatory)][ValidateSet('msi', 'nsis')][string]$Kind)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch') {
    throw 'Installer checks require a manually dispatched GitHub-hosted Windows runner.'
}

function Invoke-InstallerProcess([string]$File, [string]$Arguments) {
    $process = Start-Process -FilePath $File -ArgumentList $Arguments -WindowStyle Hidden -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw "$File exited with $($process.ExitCode)" }
}

function Assert-PlayerData {
    foreach ($path in $samples.Keys) {
        if ((Get-FileHash -LiteralPath $path).Hash -ne $samples[$path]) {
            throw "Player data changed at $path"
        }
    }
}

function Get-NaCLRegistration {
    $hive = if ($Kind -eq 'msi') { 'HKLM:' } else { 'HKCU:' }
    $key = "$hive\Software\Microsoft\Windows\CurrentVersion\Uninstall"
    if (Test-Path -LiteralPath $key) {
        Get-ItemProperty "$key\*" | Where-Object DisplayName -eq 'NaCL'
    }
}

function Install-NaCL([string]$Package, [string]$ExpectedVersion, [switch]$Reinstall) {
    if ($Kind -eq 'msi') {
        $repair = if ($Reinstall) { ' REINSTALL=ALL REINSTALLMODE=amus' } else { '' }
        Invoke-InstallerProcess msiexec.exe "/i ""$Package""$repair /qn /norestart"
    } else {
        Invoke-InstallerProcess $Package '/S'
    }
    $entries = @(Get-NaCLRegistration)
    if ($entries.Count -ne 1) { throw "Expected one NaCL registration, found $($entries.Count)." }
    $actual = $entries[0].DisplayVersion
    if ($actual -ne $ExpectedVersion -and $actual -ne "$ExpectedVersion.0") {
        throw "Expected NaCL $ExpectedVersion, found '$actual'."
    }
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Missing launcher at $exe" }
}

function Uninstall-NaCL {
    Write-Host "Uninstalling $Kind $version"
    if ($Kind -eq 'msi') {
        Invoke-InstallerProcess msiexec.exe "/x ""$msi"" /qn /norestart"
    } else {
        Invoke-InstallerProcess "$root\uninstall.exe" '/S'
    }
    if ((Test-Path -LiteralPath $exe) -or (Get-NaCLRegistration)) {
        throw 'Uninstall left the launcher or its registration in place.'
    }
    Assert-PlayerData
    Write-Host "Verified $Kind removal and preservation of $($samples.Count) sample files."
}

$app = Split-Path $PSScriptRoot -Parent
$version = (Get-Content -Raw -LiteralPath "$app/package.json" | ConvertFrom-Json).version
$prefix = "$app\target\privacy-artifacts\$version\NaCL_${version}_windows-x64"
$msi = "$prefix.msi"
$setup = "$prefix-setup.exe"
$currentPackage = if ($Kind -eq 'msi') { $msi } else { $setup }

$manifest = Join-Path (Split-Path $prefix -Parent) 'SHA256SUMS.txt'
$checksums = @(Get-Content -LiteralPath $manifest)
$artifacts = @("$prefix-portable.exe", $setup, $msi)
if ($checksums.Count -ne $artifacts.Count) {
    throw "Expected exactly three release artifacts in $manifest"
}
foreach ($artifact in $artifacts) {
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash
    $name = Split-Path $artifact -Leaf
    if ($checksums -notcontains "$hash  $name") {
        throw "Missing or mismatched SHA256 for $name in $manifest"
    }
}

$root = if ($Kind -eq 'msi') { "$env:ProgramFiles\NaCL" } else { "$env:LOCALAPPDATA\NaCL" }
$exe = "$root\nacl.exe"
$config = "$env:APPDATA\NaCL\config"
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $config) -or (Get-NaCLRegistration)) {
    throw 'Expected a clean runner without an existing NaCL installation or configuration.'
}

Write-Host "Installing $Kind $version"
Install-NaCL $currentPackage $version
$installedHash = (Get-FileHash -LiteralPath $exe).Hash
Write-Host "Installed executable SHA256 $installedHash"

$samples = @{}
foreach ($path in @(
    "$root\.minecraft\versions\Test World\saves\Local\level.dat"
    "$root\.minecraft\versions\Test World\mods\sample.jar"
    "$root\.minecraft\.nacl\instances\test\instance.json"
    "$config\settings.json"
)) {
    [IO.Directory]::CreateDirectory((Split-Path $path -Parent)) | Out-Null
    New-Item -ItemType File -Path $path -Value ([guid]::NewGuid().ToString()) | Out-Null
    $samples[$path] = (Get-FileHash -LiteralPath $path).Hash
}

Write-Host "Reinstalling $Kind $version"
Move-Item -LiteralPath $exe -Destination (Join-Path $env:RUNNER_TEMP 'nacl-before-reinstall.exe')
Install-NaCL $currentPackage $version -Reinstall
if ((Get-FileHash -LiteralPath $exe).Hash -ne $installedHash) { throw 'Reinstall changed the launcher.' }
Assert-PlayerData
Uninstall-NaCL

if ($version -eq '1.0.0') {
    if ($Kind -eq 'msi') {
        $asset = 'NaCL_0.5.0_windows-x64.msi'
        $expectedHash = '6249cad7080399ef87238d27d7a599e2571067e59693eed62e22fa312711e621'
    } else {
        $asset = 'NaCL_0.5.0_windows-x64-setup.exe'
        $expectedHash = '63e2dc40981072fb4d01b5247ef5fdf9cf7882654b3c16d14cf8ce5413fc4e2f'
    }
    $oldPackage = Join-Path $env:RUNNER_TEMP $asset
    Invoke-WebRequest -Uri "https://github.com/Nalongur/NaCL/releases/download/v0.5.0/$asset" -OutFile $oldPackage
    if ((Get-FileHash -LiteralPath $oldPackage -Algorithm SHA256).Hash -ne $expectedHash) {
        throw "SHA256 mismatch for $asset"
    }

    Write-Host "Installing $Kind 0.5.0 with existing player data"
    Install-NaCL $oldPackage '0.5.0'
    Assert-PlayerData

    Write-Host "Upgrading $Kind 0.5.0 to $version"
    Install-NaCL $currentPackage $version
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $installedHash) {
        throw 'Upgraded launcher differs from the fresh installation.'
    }
    Assert-PlayerData
    Uninstall-NaCL
}
