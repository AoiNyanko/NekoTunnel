# Requires the NDK, Rust targets and per-ABI static libsodium under target/android-deps.
# -LibrariesOnly updates the JNI inputs without building or installing APKs.
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Ndk,
  [string]$DshGo = "$PSScriptRoot\..\..\external\dsh-Go",
  [int]$ApiLevel = 26,
  [switch]$LibrariesOnly
)
$ErrorActionPreference = 'Stop'
$Ndk = (Resolve-Path $Ndk).Path.Replace('\','/')
$DshGo = (Resolve-Path $DshGo).Path
$bin = "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin"
$targets = @{'x86_64-linux-android'='x86_64'; 'aarch64-linux-android'='arm64-v8a'}
Push-Location "$PSScriptRoot\.."
try {
  $env:ANDROID_NDK_HOME = $Ndk
  $env:ANDROID_NDK_VERSION = Split-Path $Ndk -Leaf
  $gitRoot = Split-Path (Split-Path (Get-Command git).Source -Parent) -Parent
  $env:PATH = "$bin;$Ndk/prebuilt/windows-x86_64/bin;$gitRoot\usr\bin;$env:PATH"
  if (Test-Path 'target/android-deps/perl5lib') {
    $shim = (Resolve-Path 'target/android-deps/perl5lib').Path.Replace('\','/')
    $env:PERL5OPT = "-I/$($shim.Substring(0,1).ToLowerInvariant())$($shim.Substring(2))"
  }
  foreach ($target in $targets.Keys) {
    $name = $target.Replace('-','_')
    $env:SODIUM_LIB_DIR = (Resolve-Path "target/android-deps/$target/lib").Path
    $link = "$bin/$target$ApiLevel-clang.cmd"
    if (!(Test-Path -LiteralPath $link)) { throw "Missing NDK linker for $target" }
    [Environment]::SetEnvironmentVariable("CARGO_TARGET_$($name.ToUpperInvariant())_LINKER",$link)
    [Environment]::SetEnvironmentVariable("CC_$name","$bin/clang.exe")
    [Environment]::SetEnvironmentVariable("AR_$name","$bin/llvm-ar.exe")
    [Environment]::SetEnvironmentVariable("RANLIB_$name","$bin/llvm-ranlib.exe")
    [Environment]::SetEnvironmentVariable("CFLAGS_$name","--target=$target$ApiLevel")
    cargo build --locked --release --lib --target $target
    if ($LASTEXITCODE) { throw "Build failed for $target" }
  }
  foreach ($target in $targets.Keys) {
    $jni = Join-Path $DshGo "app/android/app/src/main/jniLibs/$($targets[$target])"
    New-Item -ItemType Directory -Force -Path $jni | Out-Null
    Copy-Item -LiteralPath "target/$target/release/libnekotunnel.so" -Destination $jni
  }
  if (!$LibrariesOnly) {
    Set-Location "$DshGo/app"
    # dsh-Go defines its own ABI flavors and assets, not Gradle ABI splits.
    foreach ($flavor in 'arm64','x64') {
      flutter build apk --release --no-pub --flavor $flavor --target-platform "android-$flavor"
      if ($LASTEXITCODE) { throw "$flavor APK build failed" }
    }
  }
} finally {
  Pop-Location
}
