# 在 Windows 构建 dsh-Go 的 Android 版本

在同一工作目录下放置 `nekotunnel`、`rustdesk`（含客户端 `libs/hbb_common`）和 `external/dsh-Go`。
从 `nekotunnel` 目录启动 PowerShell 7，确认 Git for Windows、Rust MSVC、Flutter、JDK 和 Android SDK 在当前进程可用。
本项目最低支持 API 26。应用使用 Android SDK 36，部分 Flutter 插件还需要 SDK 34、35 和 CMake 3.22.1。交叉编译使用 NDK 28.2.13676358。
可用 `flutter doctor -v` 核对 Flutter 实际选择的 Java。安装 Android Studio 时，Flutter 可能优先使用内置 JBR。
KCP 的 Rust 绑定需要主机上的 `libclang.dll`。将 `LIBCLANG_PATH` 指向该 DLL 所在目录，构建脚本会为每个目标单独指定 NDK 28 的头文件。

Rust 的 vendored OpenSSL 需要 Perl。Git for Windows 内置的 Perl 可能缺少模块。
可把 CPAN 的 `Locale-Maketext-Simple`、`ExtUtils-MakeMaker`、`Pod-Usage`、`podlators`、`Pod-Simple` 和 `Pod-Escapes` 所含的纯 Perl 模块安装到单独目录，
再用 Git Bash 路径指定 `PERL5LIB`，例如 `/d/SDK/Perl/lib/perl5`。
下面的 Windows 打包命令包含 Git 自带的 Perl 模块检查。

## 本地运行时

完整版 APK 还要准备对应 ABI 的 Ubuntu、Node、DSH 和 PRoot。在 x86_64 Linux 上使用相同提交的 dsh-Go 源码。从 Windows 导出时，可在 dsh-Go 仓库运行 `git -c core.autocrlf=false archive --format=tar.gz -o ../runtime-src.tar.gz HEAD runtime tooling`。复制该归档和 `deploy/prepare-android-runtime.sh` 到受信任的构建目录。按 dsh-Go 的 runtime 文档准备系统依赖，然后运行以下命令。

```bash
mkdir runtime-src
tar -xzf runtime-src.tar.gz -C runtime-src
bash prepare-android-runtime.sh runtime-src
tar -C runtime-src/runtime/out --exclude='*/debug' -cf runtime-out.tar manifest.json arm64-v8a x86_64
sha256sum runtime-out.tar
```

辅助脚本按源码中已有的 SHA-256 固定值预取 Termux 包，可处理上游索引移除旧版 PRoot 的情况。使用真实路径运行 npm，防止符号链接改变 npm 的项目路径。Ubuntu 和 Node 等其余文件仍由原生构建脚本校验。在 Windows 比对归档摘要，解压到新建的 `external/dsh-Go/runtime/out`。保留已有运行时备份。在 dsh-Go 根目录执行 `python -I tooling/check_runtime_bundle.py arm64 x64`，两个架构通过后再构建。缺失运行时的 APK 无法使用本机引擎。

## 打包

在本机先加载 `. D:\SDK\Use-NekoDesk.ps1`。以下回到 NekoTunnel 根目录运行。若要与正式安装共存，先设置 `$env:DSH_SIDE_BUILD='1'`。

```powershell
$gitRoot = Split-Path (Split-Path (Get-Command git).Source)
& "$gitRoot\usr\bin\perl.exe" -MIPC::Cmd -MExtUtils::MakeMaker -MPod::Usage -e 1
rustup target add aarch64-linux-android x86_64-linux-android
Push-Location ../external/dsh-Go/app
flutter pub get --enforce-lockfile
Pop-Location
pwsh -File deploy/build-android.ps1 -Ndk "$env:ANDROID_HOME\ndk\28.2.13676358"
```

脚本首次运行会下载官方 libsodium 源码并校验 SHA-256，使用 NDK 的 Clang 和 make 分别构建两个静态库。
离线环境可预先放入 `target/android-deps/libsodium-1.0.23.tar.gz`。
也可以继续使用已有的 `target/android-deps/<Rust target>/lib/liblibsodium.a`。
`libsodium-sys` 0.2.7 在 Windows MSVC 主机上选择的库名是 `libsodium`，Android 链接器还会再加 `lib` 前缀。

- 指定 `-LibrariesOnly` 只更新 `app/android/app/src/main/jniLibs` 下的两个 `libnekotunnel.so`。
- 打包阶段使用 PATH 中的 Python 3.10+ 运行 dsh-Go 的 `tooling/build_number.py`。每轮只读取一次 UTC+8 构建分钟，两个架构共用该版本号。构建完成后用 Android Build Tools 的 `aapt dump badging` 核对两包的 `versionCode` 和 ABI。
- 默认输出 `app/build/app/outputs/flutter-apk/app-arm64-release.apk` 和 `app-x64-release.apk`，均不自动安装。
- 设置 `$env:DSH_SIDE_BUILD='1'` 可生成使用独立包名的测试版。未配置发布证书时 dsh-Go 使用本机调试签名。
- 升级独立测试包时选用相同签名的同架构 APK，通过 `adb -s 设备序列号 install -r 文件路径` 覆盖。若传输层没有序列号，可用 `adb devices -l` 先核对目标，再用 `adb -t 传输编号 install -r 文件路径`。遇到签名不一致时先保留已有应用与数据。
