param (
    [Parameter(Mandatory = $true)]
    [string] $StowExe,
    [ValidateSet('Chrome', 'Edge', 'Brave', 'Both')]
    [string] $Browser = 'Both'
)

$ErrorActionPreference = 'Stop'
$exe = Get-Item -LiteralPath $StowExe
if ($exe.PSIsContainer -or $exe.Name -ne 'stow.exe') {
    throw 'Point -StowExe to the Stow application binary.'
}

$extension = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../browser-extension/manifest.json') -Raw | ConvertFrom-Json
$sha = [System.Security.Cryptography.SHA256]::Create()
try {
    $hash = $sha.ComputeHash([Convert]::FromBase64String($extension.key))
} finally {
    $sha.Dispose()
}
$id = -join ($hash[0..15] | ForEach-Object {
    [string][char](97 + ($_ -shr 4)) + [char](97 + ($_ -band 15))
})

$name = 'com.nevozen.stow'
$directory = Join-Path $env:LOCALAPPDATA $name
New-Item -ItemType Directory -Path $directory -Force | Out-Null
$manifest = Join-Path $directory 'browser-host.json'
$data = @{
    name = $name
    description = 'Stow Browser Handoff'
    path = $exe.FullName
    type = 'stdio'
    allowed_origins = @("chrome-extension://$id/")
} | ConvertTo-Json
[IO.File]::WriteAllText($manifest, $data, [Text.UTF8Encoding]::new($false))

$roots = @()
if ($Browser -in @('Chrome', 'Both')) { $roots += 'HKCU:\Software\Google\Chrome\NativeMessagingHosts' }
if ($Browser -in @('Edge', 'Both')) { $roots += 'HKCU:\Software\Microsoft\Edge\NativeMessagingHosts' }
# Brave on Windows looks up native hosts under Chromium's registry key.
if ($Browser -eq 'Brave') { $roots += 'HKCU:\Software\Chromium\NativeMessagingHosts' }
foreach ($root in $roots) {
    $key = Join-Path $root $name
    New-Item -Path $key -Force | Out-Null
    Set-Item -LiteralPath $key -Value $manifest
}

Write-Output "Stow native messaging registered for $Browser (current Windows user)."
Write-Output "Load the browser-extension folder as an unpacked extension. Expected extension ID: $id"
