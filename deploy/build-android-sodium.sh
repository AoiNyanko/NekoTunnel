#!/bin/sh
# Invoked by build-android.ps1 with Git for Windows and the NDK on PATH.
set -eu
target=$1
api=$2
version=1.0.23
sha=7a43b97568d3a6b6dbfe1ccef8f13a7a0a04d8ec06499c0353014d5bfe47adf4
archive=libsodium-$version.tar.gz
work=$target/api-$api
mkdir -p "target/android-deps/$work/lib"
cd target/android-deps
if [ -f "$work/lib/liblibsodium.a" ] && [ -f "$work/$archive.built" ]; then
    exit 0
fi
if [ ! -f "$archive" ]; then
    curl -fsSL --retry 2 "https://download.libsodium.org/libsodium/releases/$archive" -o "$archive.partial"
    printf '%s  %s\n' "$sha" "$archive.partial" | sha256sum -c -
    mv "$archive.partial" "$archive"
fi
printf '%s  %s\n' "$sha" "$archive" | sha256sum -c -
tar -xzf "$archive" -C "$work"
cd "$work/libsodium-$version"
export CC="clang --target=$target$api" CFLAGS="-Os -fPIC"
export AR=llvm-ar RANLIB=llvm-ranlib NM=llvm-nm OBJDUMP=llvm-objdump STRIP=llvm-strip
sh ./configure --host="$target" --disable-shared --enable-static --disable-pie \
    --disable-dependency-tracking --disable-soname-versions
make -j "${CARGO_BUILD_JOBS:-4}" SHELL=sh.exe -C src/libsodium
cp src/libsodium/.libs/libsodium.a ../lib/liblibsodium.a
touch "../$archive.built"
