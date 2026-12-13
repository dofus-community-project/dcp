# Builds what is distributed: the application, the capture service and the installer.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 [-WithoutUpdateKey]
#
# Needs the Rust toolchain and the Tauri command line (cargo install tauri-cli --version "^2" --locked).
#
# The programs are built without any path of the machine they were built on: the folders of
# the toolchain, of the downloaded crates and of this repository are replaced by short names.
#
# What comes out, in dist\:
#   DCP-setup-<version>.exe       the installer
#   DCP-setup.exe                 the same file, under a name that does not change
#   SHA256SUMS.txt                sums of the installer (under both names) and of the two programs it holds
#   BUILD.txt                     versions of the tools they were built with
#   DCP-setup-<version>.exe.sig   signature of the installer for automatic updates, and
#   latest.json                   what installed copies read to learn of this version:
#                                 only when the key of the updates is at hand
#
# The key of the updates is read from the environment (TAURI_SIGNING_PRIVATE_KEY, with
# TAURI_SIGNING_PRIVATE_KEY_PASSWORD) or from the file ..\dcp-release-keys\dcp-updater.key
# beside this repository. It is never part of the repository. Without it everything is built
# the same, minus the two update files: that is how anyone checks a release against the source.

param(
    # Build as someone without the key of the updates would, even when it is at hand.
    [switch]$WithoutUpdateKey
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$repository = "https://github.com/dofus-community-project/dcp"
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }

# Separated by the unit separator, so that a folder with a space in its name stays whole.
$flags = @(
    "--remap-path-prefix=$cargoHome=cargo",
    "--remap-path-prefix=$rustupHome=rustup",
    "--remap-path-prefix=$root=dcp"
)
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f

if ($WithoutUpdateKey) {
    $env:TAURI_SIGNING_PRIVATE_KEY = $null
} elseif (-not $env:TAURI_SIGNING_PRIVATE_KEY) {
    $kept = Join-Path (Split-Path -Parent $root) "dcp-release-keys\dcp-updater.key"
    if (Test-Path $kept) { $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content $kept -Raw).Trim() }
}
$signed = [bool]$env:TAURI_SIGNING_PRIVATE_KEY
if ($signed -and $null -eq $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) { $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = "" }

function Run([string]$what, [scriptblock]$command) {
    Write-Host "== $what"
    & $command
    if ($LASTEXITCODE -ne 0) { throw "$what failed ($LASTEXITCODE)" }
}

Push-Location $root
try {
    # The service first: the installer ships it beside the application. It is built in a
    # folder of its own, so that a service installed from an earlier build of this very
    # repository, and running, is never in the way.
    Run "capture service" { cargo build --release --locked -p reader-service --target-dir target\service }

    # <signing> Once a certificate exists, target\service\release\dcp-reader-service.exe is
    # signed here, and DCP.exe and the installer through bundle.windows.signCommand in
    # crates\app\tauri.conf.json. Nothing is signed for Windows for now.

    Push-Location (Join-Path $root "crates\app")
    try {
        if ($signed) {
            Run "application and installer" { cargo tauri build }
        } else {
            # The same programs, byte for byte: only the signature of the installer is left out.
            Write-Host "No key for the updates: building without the update files."
            Run "application and installer" { cargo tauri build --no-sign }
        }
    } finally { Pop-Location }

    $version = (Get-Content (Join-Path $root "crates\app\tauri.conf.json") -Raw | ConvertFrom-Json).version
    $built = Get-ChildItem (Join-Path $root "target\release\bundle\nsis") -Filter "*_${version}_x64-setup.exe" |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $built) { throw "no installer was produced" }

    $dist = Join-Path $root "dist"
    if (Test-Path $dist) { Remove-Item (Join-Path $dist "*") -Force }
    New-Item -ItemType Directory -Force $dist | Out-Null
    $name = "DCP-setup-$version.exe"
    $installer = Join-Path $dist $name
    Copy-Item $built.FullName $installer -Force

    # The same installer under a name that never changes, for an address that never changes:
    # releases/latest/download/DCP-setup.exe is always the latest one.
    $steady = Join-Path $dist "DCP-setup.exe"
    Copy-Item $installer $steady -Force

    $programs = @($installer, $steady, (Join-Path $root "target\release\DCP.exe"), (Join-Path $root "target\service\release\dcp-reader-service.exe"))
    $sums = $programs | ForEach-Object { "{0}  {1}" -f (Get-FileHash $_ -Algorithm SHA256).Hash.ToLower(), (Split-Path -Leaf $_) }
    Set-Content -Path (Join-Path $dist "SHA256SUMS.txt") -Value $sums -Encoding ascii
    $sums | ForEach-Object { Write-Host $_ }
    # What the programs were built with: other versions may give other sums.
    Set-Content -Path (Join-Path $dist "BUILD.txt") -Value @((rustc --version), (cargo --version), (cargo tauri --version)) -Encoding ascii

    if ($signed) {
        $signature = "$($built.FullName).sig"
        if (-not (Test-Path $signature)) { throw "the installer was not signed for the updates" }
        Copy-Item $signature "$installer.sig" -Force
        $latest = [ordered]@{
            version   = $version
            notes     = "$repository/releases/tag/v$version"
            pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
            platforms = [ordered]@{
                "windows-x86_64" = [ordered]@{
                    signature = (Get-Content $signature -Raw).Trim()
                    url       = "$repository/releases/download/v$version/$name"
                }
            }
        }
        [System.IO.File]::WriteAllText((Join-Path $dist "latest.json"), ($latest | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))
        Write-Host "latest.json written for version $version"
    }
} finally {
    Pop-Location
}
