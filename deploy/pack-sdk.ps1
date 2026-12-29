# Build the portable Windows CLI, Node SDK, native library and Host plugin.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = 'Stop'
$src = (Resolve-Path -LiteralPath "$PSScriptRoot\..").Path
$items = [ordered]@{
    '.' = @('package.json','sdk.mjs','files.mjs','events.mjs','LICENSE','README.md','docs/QUICKSTART.md','docs/ACCESS.md')
    bin = @('target/release/nekotunnel.exe','target/release/nekotunnel.dll','target/release/nekotunnel.dll.lib')
    include = @('include/nekotunnel.h')
    docs = @('docs/ACCESS.md','docs/INTEGRATIONS.md','docs/NETWORK.md','docs/QUICKSTART.md','docs/PLUGIN.md')
    bridge = @('bridge/host.mjs','bridge/embedded.mjs','bridge/desktop.mjs','bridge/plugin.mjs','bridge/cordis.patch.yml',
        'bridge/settings-client.js','bridge/settings.mjs','bridge/instances.mjs','bridge/lending.mjs','bridge/tools-cli.mjs','bridge/network.mjs',
        'bridge/files-cli.mjs','bridge/managed.mjs','bridge/harness.mjs','bridge/stdio.mjs')
}
if (Test-Path -LiteralPath "$src/target/release/nekotunnel.node") {
    $items.bin += 'target/release/nekotunnel.node'
}
foreach ($group in $items.Values) {
    foreach ($file in $group) {
        if (!(Test-Path -LiteralPath (Join-Path $src $file) -PathType Leaf)) { throw "Missing $file" }
    }
}
if (Test-Path -LiteralPath $Output) { throw 'Choose a new directory to preserve the previous install.' }
$folder = (New-Item -ItemType Directory -Path $Output).FullName
foreach ($entry in $items.GetEnumerator()) {
    $path = Join-Path $folder $entry.Key
    if ($entry.Key -ne '.') { New-Item -ItemType Directory -Path $path | Out-Null }
    foreach ($file in $entry.Value) {
        Copy-Item -LiteralPath (Join-Path $src $file) -Destination $path
    }
}
Write-Output $folder
