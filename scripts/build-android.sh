#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
: "${sdk:?Set ANDROID_HOME to the Android SDK directory}"
ndk="${ANDROID_NDK_HOME:-$sdk/ndk/27.2.12479018}"
case "$(uname -s)" in
    Linux) host=linux-x86_64 ;;
    Darwin) host=darwin-x86_64 ;;
    *) echo "Run the Android build on Linux or macOS" >&2; exit 1 ;;
esac
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"
gradle="${GRADLE_BIN:-gradle}"

for target in aarch64-linux-android x86_64-linux-android; do
    case "$target" in
        aarch64-linux-android) abi=arm64-v8a ;;
        x86_64-linux-android) abi=x86_64 ;;
    esac
    cargo_suffix="${target^^}"
    cargo_suffix="${cargo_suffix//-/_}"
    cc_suffix="${target//-/_}"
    compiler="$bin/${target}26-clang"
    [[ -x "$compiler" ]] || { echo "NDK compiler missing at $compiler" >&2; exit 1; }
    env "CARGO_TARGET_${cargo_suffix}_LINKER=$compiler" "CC_${cc_suffix}=$compiler" \
        "AR_${cc_suffix}=$bin/llvm-ar" CARGO_TARGET_DIR="$PWD/target/android" \
        cargo build --locked --release -p cnox-android --target "$target"
    install -Dm755 "target/android/$target/release/libcnox_android.so" \
        "platforms/android/app/src/main/jniLibs/$abi/libcnox_android.so"
done

"$gradle" --no-daemon -p platforms/android assembleDebug assembleRelease bundleRelease
mkdir -p artifacts/android
cp platforms/android/app/build/outputs/apk/debug/*.apk artifacts/android/
cp platforms/android/app/build/outputs/apk/release/*.apk artifacts/android/
cp platforms/android/app/build/outputs/bundle/release/*.aab artifacts/android/
