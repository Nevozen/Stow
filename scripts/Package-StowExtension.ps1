<#
.SYNOPSIS
Builds the zip to upload to the Chrome Web Store or Microsoft Edge Add-ons.

.DESCRIPTION
Copies browser-extension/ and removes the manifest "key", which pins the
unpacked companion's ID but which the stores reject. The store assigns the
published companion its own ID; add that ID to ORIGINS in
src-tauri/src/browser/transport.rs before shipping a Stow release that
should talk to it.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$source = Join-Path $root 'browser-extension'
$manifest = Get-Content -LiteralPath (Join-Path $source 'manifest.json') -Raw | ConvertFrom-Json
$output = Join-Path $root 'dist-extension'
$staging = Join-Path $output 'staging'

if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
New-Item -ItemType Directory -Path $staging -Force | Out-Null
Copy-Item -Path (Join-Path $source '*') -Destination $staging -Recurse

$manifest.PSObject.Properties.Remove('key')
$json = $manifest | ConvertTo-Json -Depth 10
[IO.File]::WriteAllText((Join-Path $staging 'manifest.json'), $json, [Text.UTF8Encoding]::new($false))

$zip = Join-Path $output "stow-browser-handoff-$($manifest.version).zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
# Compress-Archive in Windows PowerShell writes backslash paths, which stores
# and browsers can misread; write entries with forward slashes instead.
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::Open($zip, [IO.Compression.ZipArchiveMode]::Create)
try {
    $base = (Resolve-Path -LiteralPath $staging).Path.TrimEnd('\') + '\'
    foreach ($file in Get-ChildItem -LiteralPath $staging -Recurse -File) {
        $entry = $file.FullName.Substring($base.Length).Replace('\', '/')
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $entry) | Out-Null
    }
} finally {
    $archive.Dispose()
}
Remove-Item -LiteralPath $staging -Recurse -Force
Write-Output "Store package: $zip"
