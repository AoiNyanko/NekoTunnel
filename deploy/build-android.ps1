# Requires the NDK, Rust targets, Git for Windows and Perl (see ANDROID.md).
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
$saved = @{}
function Set-BuildVariable([string]$Name, [string]$Value) {
  if (!$saved.ContainsKey($Name)) { $saved[$Name] = [Environment]::GetEnvironmentVariable($Name) }
  Set-Item -LiteralPath "Env:$Name" -Value $Value
}
Push-Location "$PSScriptRoot\.."
try {
  $cargoTarget = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
  Set-BuildVariable ANDROID_NDK_HOME $Ndk
  Set-BuildVariable ANDROID_NDK_VERSION (Split-Path $Ndk -Leaf)
  $gitRoot = Split-Path (Split-Path (Get-Command git).Source -Parent) -Parent
  Set-BuildVariable PATH "$bin;$Ndk/prebuilt/windows-x86_64/bin;$gitRoot\usr\bin;$env:PATH"
  # Windows make otherwise turns /d/... into D:/..., which MSYS Perl splits at the colon.
  Set-BuildVariable MSYS2_ENV_CONV_EXCL "PERL5LIB;$env:MSYS2_ENV_CONV_EXCL"
  if (Test-Path 'target/android-deps/perl5lib') {
    $shim = (Resolve-Path 'target/android-deps/perl5lib').Path.Replace('\','/')
    Set-BuildVariable PERL5OPT "-I/$($shim.Substring(0,1).ToLowerInvariant())$($shim.Substring(2))"
  }
  foreach ($target in $targets.Keys) {
    $name = $target.Replace('-','_')
    $link = "$bin/$target$ApiLevel-clang.cmd"
    if (!(Test-Path -LiteralPath $link)) { throw "Missing NDK linker for $target" }
    # libsodium-sys 0.2.7 chooses the library name using the MSVC build host.
    $sodium = "target/android-deps/$target/lib"
    if (!(Test-Path -LiteralPath "$sodium/liblibsodium.a")) {
      $sodium = "target/android-deps/$target/api-$ApiLevel/lib"
      & "$gitRoot\usr\bin\sh.exe" ./deploy/build-android-sodium.sh $target $ApiLevel
      if ($LASTEXITCODE) { throw "libsodium build failed for $target" }
    }
    Set-BuildVariable SODIUM_LIB_DIR (Resolve-Path $sodium).Path
    Set-BuildVariable "CARGO_TARGET_$($name.ToUpperInvariant())_LINKER" $link
    Set-BuildVariable "CC_$name" "$bin/clang.exe"
    Set-BuildVariable "AR_$name" "$bin/llvm-ar.exe"
    Set-BuildVariable "RANLIB_$name" "$bin/llvm-ranlib.exe"
    Set-BuildVariable "CFLAGS_$name" "--target=$target$ApiLevel"
    # kcp-sys invokes host libclang. Give it the target's Android C headers,
    # scoped to this target so bindgen on the build host still uses MSVC.
    Set-BuildVariable "BINDGEN_EXTRA_CLANG_ARGS_$name" "--sysroot=$bin/../sysroot -I$bin/../lib/clang/19/include -I$bin/../sysroot/usr/include/$target"
    cargo build --locked --release --lib --target $target
    if ($LASTEXITCODE) { throw "Build failed for $target" }
  }
  foreach ($target in $targets.Keys) {
    $jni = Join-Path $DshGo "app/android/app/src/main/jniLibs/$($targets[$target])"
    New-Item -ItemType Directory -Force -Path $jni | Out-Null
    Copy-Item -LiteralPath "$cargoTarget/$target/release/libnekotunnel.so" -Destination $jni
  }
} finally {
  foreach ($key in $saved.Keys) { Set-Item -LiteralPath "Env:$key" -Value $saved[$key] }
  Pop-Location
}
if (!$LibrariesOnly) {
  Push-Location "$DshGo/app"
  try {
    # Use one UTC+8 build minute even when the two Gradle tasks span minutes.
    $buildNumber = python -I "$DshGo/tooling/build_number.py"
    if ($LASTEXITCODE -or $buildNumber -notmatch '^[1-9][0-9]+$') { throw 'Invalid Android build number' }
    Write-Host "Android versionCode: $buildNumber"
    # dsh-Go defines its own ABI flavors and assets, not Gradle ABI splits.
    foreach ($flavor in 'arm64','x64') {
      flutter build apk --release --no-pub --flavor $flavor --target-platform "android-$flavor" --build-number $buildNumber
      if ($LASTEXITCODE) { throw "$flavor APK build failed" }
    }
  } finally {
    Pop-Location
  }
}
