#!/usr/bin/env bash
# Build Cutkala for Android: build.sh device|emulator
#   device    dist/Cutkala.apk, for 64-bit Arm tablets and phones
#   emulator  dist/Cutkala-emulator.apk, with the control port, for the automatic test
# Needs Rust with the target installed, the Android SDK (ANDROID_HOME), its NDK
# (ANDROID_NDK_ROOT or the newest one in the SDK), JDK 17 and Gradle 8.13 or later.
set -euo pipefail
use=${1:?device or emulator}
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
case $use in
  device) target=aarch64-linux-android abi=arm64-v8a features=() ;;
  emulator) target=x86_64-linux-android abi=x86_64 features=(--features emulator) ;;
  *) echo "device or emulator, not $use" >&2; exit 2 ;;
esac
profile=${CUTKALA_PROFILE:-release}
ndk=${ANDROID_NDK_ROOT:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}
bin=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)
echo "NDK: $ndk"
var=${target//-/_}
export "CC_$var=$bin/${target}33-clang" "CXX_$var=$bin/${target}33-clang++" "AR_$var=$bin/llvm-ar"
upper=$(echo "$var" | tr a-z A-Z)
export "CARGO_TARGET_${upper}_LINKER=$bin/${target}33-clang"
# 16 KB pages: newer Android devices load nothing else
export "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384 -C strip=symbols"
CUTKALA_VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
export CUTKALA_VERSION
cargo build --locked --profile "$profile" --target "$target" -p cutkala-android "${features[@]}"

libs=packaging/android/app/jniLibs
rm -rf "$libs"
mkdir -p "$libs/$abi" dist
cp "${CARGO_TARGET_DIR:-target}/$target/$profile/libcutkala.so" "$libs/$abi/"
# every loadable segment on a 16 KB boundary
if "$bin/llvm-readelf" -lW "$libs/$abi/libcutkala.so" | awk '$1 == "LOAD" && $NF != "0x4000" { bad = 1 } END { exit !bad }'; then
  echo "libcutkala.so is not aligned for 16 KB pages" >&2; exit 1
fi
task=$(tr a-z A-Z <<<"${use:0:1}")${use:1}
(cd packaging/android && gradle --no-daemon --console=plain "assemble${task}Release")
name=Cutkala; [ "$use" = emulator ] && name=Cutkala-emulator
cp "packaging/android/app/build/outputs/apk/$use/release/app-$use-release.apk" "dist/$name.apk"
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
if [ "$use" = device ] && "$tools/aapt2" dump permissions "dist/$name.apk" | grep -q android.permission.INTERNET; then
  echo "the app people install must not have the network permission" >&2; exit 1
fi
"$tools/apksigner" verify --print-certs "dist/$name.apk" | head -2
ls -l "dist/$name.apk"