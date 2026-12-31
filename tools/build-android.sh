#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

mode="debug"
while (( $# > 0 )); do
  case "$1" in
    --release)
      mode="release"
      shift
      ;;
    --debug)
      mode="debug"
      shift
      ;;
    -h|--help)
      printf '%s\n' '用法: ./tools/build-android.sh [--debug | --release]'
      exit 0
      ;;
    *)
      printf '未知参数: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

# 1. 自动探测 Rust、JDK、Android SDK 与 Android NDK
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
  export PATH="$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
fi

if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
  printf '%s\n' '错误：未找到 cargo / rustc 工具链' >&2
  exit 1
fi

if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/java" ]]; then
  for candidate in \
    "/Applications/Android Studio.app/Contents/jbr/Contents/Home" \
    "/Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home"; do
    if [[ -x "$candidate/bin/java" ]]; then
      export JAVA_HOME="$candidate"
      break
    fi
  done
fi
if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/java" ]]; then
  printf '%s\n' '错误：未找到可用的 JDK（请设置 JAVA_HOME）' >&2
  exit 1
fi
export PATH="$JAVA_HOME/bin:$PATH"

if [[ -z "${ANDROID_HOME:-}" || ! -d "$ANDROID_HOME" ]]; then
  if [[ -n "${ANDROID_SDK_ROOT:-}" && -d "${ANDROID_SDK_ROOT}" ]]; then
    export ANDROID_HOME="$ANDROID_SDK_ROOT"
  elif [[ -d "$HOME/Library/Android/sdk" ]]; then
    export ANDROID_HOME="$HOME/Library/Android/sdk"
  fi
fi
if [[ -z "${ANDROID_HOME:-}" || ! -d "$ANDROID_HOME" ]]; then
  printf '%s\n' '错误：未找到 Android SDK（请设置 ANDROID_HOME 或 ANDROID_SDK_ROOT）' >&2
  exit 1
fi
export ANDROID_SDK_ROOT="$ANDROID_HOME"

ndk_dir=""
if [[ -n "${ANDROID_NDK_HOME:-}" && -d "${ANDROID_NDK_HOME}" ]]; then
  ndk_dir="$ANDROID_NDK_HOME"
elif [[ -d "$ANDROID_HOME/ndk" ]]; then
  ndk_dir="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
fi
if [[ -z "$ndk_dir" && -d "/opt/homebrew/share/android-ndk" ]]; then
  ndk_dir="/opt/homebrew/share/android-ndk"
fi
if [[ -z "$ndk_dir" || ! -d "$ndk_dir" ]]; then
  printf '%s\n' '错误：未找到 Android NDK（请设置 ANDROID_NDK_HOME）' >&2
  exit 1
fi
ANDROID_NDK_HOME="$(cd "$ndk_dir" && pwd -P)"
export ANDROID_NDK_HOME

ndk_bin=""
for host_tag in darwin-arm64 darwin-x86_64 linux-x86_64; do
  if [[ -x "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host_tag/bin/aarch64-linux-android29-clang" ]]; then
    ndk_bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host_tag/bin"
    break
  fi
done
if [[ -z "$ndk_bin" ]]; then
  printf '错误：在 %s 中未找到 aarch64-linux-android29-clang\n' "$ANDROID_NDK_HOME" >&2
  exit 1
fi

# 2. 路径重映射，防止本机用户路径或临时目录进入二进制
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rust_sysroot="$(rustc --print sysroot)"
target_dir="${CARGO_TARGET_DIR:-target}"
base_rust_flags="$(python3 -B - "$HOME" "$cargo_home" "$PWD" "$rust_sysroot" "${TMPDIR:-}" <<'PY'
import os
import sys

separator = "\x1f"
encoded = os.environ.get("CARGO_ENCODED_RUSTFLAGS")
if encoded is None:
    flags = os.environ.get("RUSTFLAGS", "").split()
else:
    flags = encoded.split(separator) if encoded else []
destinations = ("/home", "/cargo", "/hortus", "/rustc-sysroot", "/tmp")
for source, destination in zip(sys.argv[1:], destinations):
    if source:
        for path in dict.fromkeys((os.path.abspath(source), os.path.realpath(source))):
            flags.append(f"--remap-path-prefix={path}={destination}")
sys.stdout.write(separator.join(flags))
PY
)"

# 3. 交叉编译 aarch64-linux-android cdylib (API 29+, 16KB 页对齐)
ffi_features=()
bindgen_features="bindgen"
if [[ "$mode" == "debug" ]]; then
  ffi_features=(--features test-mocks)
  bindgen_features="bindgen,test-mocks"
fi
android_rust_flags="${base_rust_flags}"$'\x1f-C\x1flink-arg=-Wl,-z,max-page-size=16384'
printf '%s\n' '交叉编译 hortus-ffi (aarch64-linux-android, API 29)...'
env \
  CARGO_ENCODED_RUSTFLAGS="$android_rust_flags" \
  CC_aarch64_linux_android="$ndk_bin/aarch64-linux-android29-clang" \
  CXX_aarch64_linux_android="$ndk_bin/aarch64-linux-android29-clang++" \
  AR_aarch64_linux_android="$ndk_bin/llvm-ar" \
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndk_bin/aarch64-linux-android29-clang" \
  cargo build --locked --release --target aarch64-linux-android -p hortus-ffi --lib ${ffi_features[@]+"${ffi_features[@]}"}

jni_dir="apps/android/app/src/main/jniLibs/arm64-v8a"
mkdir -p "$jni_dir"
cp "$target_dir/aarch64-linux-android/release/libhortus_ffi.so" "$jni_dir/libhortus_ffi.so"
"$ndk_bin/llvm-strip" --strip-unneeded "$jni_dir/libhortus_ffi.so"

# 4. 使用主机库通过 hortus-bindgen 生成 Kotlin UniFFI 绑定
printf '%s\n' '生成 Kotlin UniFFI 绑定...'
host_ext="dylib"
if [[ "$(uname -s)" == "Linux" ]]; then
  host_ext="so"
fi
rm -f "$target_dir/release/libhortus_ffi.${host_ext}" "$target_dir/release/deps/libhortus_ffi.${host_ext}"
env CARGO_ENCODED_RUSTFLAGS="$base_rust_flags" \
  cargo build --locked --release -p hortus-ffi --lib ${ffi_features[@]+"${ffi_features[@]}"}
kotlin_out="apps/android/app/build/generated/uniffi/kotlin"
rm -rf "$kotlin_out"
mkdir -p "$kotlin_out"
env CARGO_ENCODED_RUSTFLAGS="$base_rust_flags" \
  cargo run --locked --release --target-dir "$target_dir/android-bindgen" -p hortus-ffi --features "$bindgen_features" --bin hortus-bindgen -- generate \
    --library "$target_dir/release/libhortus_ffi.${host_ext}" \
    --language kotlin \
    --config crates/hortus-ffi/uniffi.toml \
    --out-dir "$kotlin_out" \
    --no-format

test -f "$kotlin_out/io/github/groundgrounder/hortus/core/hortus_ffi.kt"

# 5. 汇聚单一事实来源资产（KaTeX 字体、OFL、GPL 许可与第三方声明）
printf '%s\n' '准备 Android 资产...'
assets_out="apps/android/app/build/generated/hortusAssets"
rm -rf "$assets_out"
mkdir -p "$assets_out/Fonts/KaTeX"
cp apps/macos/Resources/Fonts/KaTeX/KaTeX_*.ttf "$assets_out/Fonts/KaTeX/"
cp apps/macos/Resources/Fonts/KaTeX/OFL.txt "$assets_out/Fonts/KaTeX/"
if [[ -f apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt ]]; then
  cp apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt "$assets_out/Fonts/KaTeX/"
fi
cp LICENSE "$assets_out/LICENSE.txt"
python3 -B tools/third-party-notices.py --rust-only --target aarch64-linux-android --android-deps --output "$assets_out/ThirdPartyNotices.txt"

# 6. 通过 Gradle Wrapper 组装 APK
build_number="$(git rev-list --count HEAD)"
has_release_signing=0
if [[ "$mode" == "release" ]]; then
  if [[ -n "${HORTUS_ANDROID_KEYSTORE:-}" &&
        -n "${HORTUS_ANDROID_KEYSTORE_PASSWORD:-}" &&
        -n "${HORTUS_ANDROID_KEY_ALIAS:-}" &&
        -n "${HORTUS_ANDROID_KEY_PASSWORD:-}" &&
        -f "${HORTUS_ANDROID_KEYSTORE}" ]]; then
    has_release_signing=1
  fi
  gradle_task=":app:assembleRelease"
  if (( has_release_signing == 1 )); then
    apk_src="apps/android/app/build/outputs/apk/release/app-release.apk"
    apk_dst="build/android/hortus-release-arm64.apk"
  else
    apk_src="apps/android/app/build/outputs/apk/release/app-release-unsigned.apk"
    apk_dst="build/android/hortus-release-unsigned.apk"
  fi
else
  gradle_task=":app:assembleDebug"
  apk_src="apps/android/app/build/outputs/apk/debug/app-debug.apk"
  apk_dst="build/android/hortus-debug.apk"
fi

printf '构建 Android APK (%s, versionCode=%s)...\n' "$mode" "$build_number"
(
  cd apps/android
  ./gradlew "$gradle_task" "-PhortusVersionCode=$build_number" "-PhortusNdkPath=$ANDROID_NDK_HOME" --no-daemon
)

mkdir -p build/android
cp "$apk_src" "$apk_dst"
printf '构建完成：%s/%s\n' "$PWD" "$apk_dst"
