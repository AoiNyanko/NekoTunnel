# Build local, unpack-and-run directories. Input paths point at release builds.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Output,
    [string]$Electron = 'D:\SDK\Electron\44.11.5',
    [string]$GoRunner = "$PSScriptRoot\..\..\external\dsh-Go\app\build\windows\x64\runner\Release",
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$src = (Resolve-Path "$PSScriptRoot\..").Path
if (!$Version) { $Version = (Get-Content -Raw -LiteralPath "$src/package.json" | ConvertFrom-Json).version }
$GoRunner = (Resolve-Path $GoRunner).Path
$Electron = (Resolve-Path $Electron).Path
foreach ($inputFile in @("$Electron\electron.exe", "$GoRunner\data\app.so", "$GoRunner\dsh_go.exe",
         "$src\target\release\nekotunnel.exe", "$src\target\release\nekotunnel.dll", "$src\bridge\desktop.cjs", "$GoRunner\..\..\..\..\..\..\LICENSE")) {
    if (!(Test-Path -LiteralPath $inputFile -PathType Leaf)) { throw "Missing $inputFile" }
}
if (Test-Path -LiteralPath $Output) { throw 'Choose a new output directory to preserve the previous install.' }
$win = (New-Item -ItemType Directory -Path $Output).FullName
$client = "$win\resources\app"
New-Item -ItemType Directory -Path "$client\bin","$client\dsh-go","$client\bridge" | Out-Null
Get-ChildItem -LiteralPath $Electron -File | Where-Object { $_.Extension -in '.pak','.dll','.dat','.bin','.json' -or $_.Name -in 'LICENSE','LICENSES.chromium.html','version' } | Copy-Item -Destination $win
Copy-Item "$Electron\electron.exe" "$win\NekoTunnel.exe"
Copy-Item -Recurse "$Electron\locales" $win
Get-ChildItem -LiteralPath $GoRunner -File | Where-Object { ($_.Extension -eq '.dll' -and $_.Name -ne 'nekotunnel.dll') -or $_.Name -eq 'dsh_go.exe' } | Copy-Item -Destination "$client\dsh-go"
Copy-Item -LiteralPath "$src\target\release\nekotunnel.dll" -Destination "$client\dsh-go"
Copy-Item -Recurse "$GoRunner\data" "$client\dsh-go"
Copy-Item "$GoRunner\..\..\..\..\..\..\LICENSE" "$client\dsh-go\LICENSE"
Copy-Item "$src\target\release\nekotunnel.exe" "$client\bin"
foreach ($file in 'desktop.cjs','desktop.mjs','host.mjs','cordis.patch.yml','plugin.mjs','stdio.mjs','files-cli.mjs','window.cjs','preload.cjs','ui.js','ui.css','index.html','managed.mjs','harness.mjs','profile.cjs',
    'embedded.mjs','network.mjs','settings-client.js','settings.mjs','instances.mjs','lending.mjs','tools-cli.mjs') {
    Copy-Item -LiteralPath "$src\bridge\$file" -Destination "$client\bridge"
}
foreach ($file in 'files.mjs','events.mjs','sdk.mjs','LICENSE') { Copy-Item -LiteralPath "$src\$file" -Destination $client }
@{name='nekotunnel';productName='NekoTunnel';version=$Version;main='bridge/desktop.cjs';type='module'} | ConvertTo-Json | Set-Content "$client\package.json" -Encoding utf8NoBOM
Copy-Item -LiteralPath "$src\docs\QUICKSTART.md","$src\docs\ACCESS.md" -Destination $win
Write-Output $win
