#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
debug_inspection=0
if [[ "${1:-}" == "--debug-inspection" ]]; then
  debug_inspection=1
fi
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=26.0
# 绕过 macOS 27 上 Rust 剥离调试符号导致的 LINKEDIT 对齐问题。
export CARGO_PROFILE_RELEASE_STRIP=none
# 保留调用方的 Rust 参数，用分隔符传递，避免带空格的目录被拆开。
rust_flags=()
if (( ${+CARGO_ENCODED_RUSTFLAGS} )); then
  if [[ -n "$CARGO_ENCODED_RUSTFLAGS" ]]; then
    rust_flags=("${(@ps:\x1f:)CARGO_ENCODED_RUSTFLAGS}")
  fi
else
  rust_flags=(${=RUSTFLAGS:-})
fi
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rust_flags+=("--remap-path-prefix=${cargo_home:a}=/cargo"
             "--remap-path-prefix=$PWD=/hortus")
# CARGO_HOME 可能经过符号链接，编译器看到的真实路径也一并映射。
if [[ "${cargo_home:A}" != "${cargo_home:a}" ]]; then
  rust_flags+=("--remap-path-prefix=${cargo_home:A}=/cargo")
fi
export CARGO_ENCODED_RUSTFLAGS="${(pj:\x1f:)rust_flags}"
unset RUSTFLAGS
ffi_features=()
bindgen_features=(bindgen)
if (( debug_inspection )); then
  ffi_features=(--features test-mocks)
  bindgen_features=(bindgen test-mocks)
fi
rm -f target/release/libhortus_ffi.dylib target/release/deps/libhortus_ffi.dylib
cargo build --release -p hortus-ffi "${ffi_features[@]}"
cargo build --release -p hortus-cli
cargo run --release --target-dir target/bindgen -p hortus-ffi --features "${(j:,:)bindgen_features}" --bin hortus-bindgen -- generate \
  --library target/release/libhortus_ffi.dylib --language swift \
  --config crates/hortus-ffi/uniffi.toml --out-dir apps/apple/Generated/bindings
mkdir -p apps/apple/Generated/HortusCore apps/apple/Generated/HortusFFI
cp apps/apple/Generated/bindings/HortusCore.swift apps/apple/Generated/HortusCore/
cp apps/apple/Generated/bindings/HortusFFI.h apps/apple/Generated/HortusFFI/
cp apps/apple/Generated/bindings/HortusFFI.modulemap apps/apple/Generated/HortusFFI/module.modulemap
build_configuration=release
app_bundle=build/Hortus.app
if (( debug_inspection )); then
  build_configuration=debug
  app_bundle=build/Hortus-debug.app
  export HORTUS_DEBUG_INSPECTION=1
else
  unset HORTUS_DEBUG_INSPECTION
fi
swift build --package-path apps/macos -c "$build_configuration" \
  -Xswiftc -warnings-as-errors -Xlinker "$PWD/target/release/libhortus_ffi.a" \
  -Xlinker -framework -Xlinker CoreFoundation -Xlinker -framework -Xlinker CoreServices \
  -Xlinker -framework -Xlinker Security -Xlinker -liconv
mkdir -p "$app_bundle/Contents/MacOS" "$app_bundle/Contents/Helpers" "$app_bundle/Contents/Resources"
cp "apps/macos/.build/$build_configuration/Hortus" "$app_bundle/Contents/MacOS/"
# 最终链接后再剥离本地符号，保留全局符号供崩溃报告使用。
if (( ! debug_inspection )); then strip -x "$app_bundle/Contents/MacOS/Hortus"; fi
cp target/release/hortus "$app_bundle/Contents/Helpers/hortus"
if (( ! debug_inspection )); then strip -x "$app_bundle/Contents/Helpers/hortus"; fi
chmod 755 "$app_bundle/Contents/Helpers/hortus"
cp apps/macos/Info.plist "$app_bundle/Contents/"
./tools/build-app-icon.sh "$app_bundle/Contents/Resources"
rm -rf "$app_bundle/Contents/Resources/en.lproj" "$app_bundle/Contents/Resources/zh-Hans.lproj"
xcstringstool="$(xcrun --find xcstringstool)"
"$xcstringstool" compile apps/macos/Localizable.xcstrings \
  --output-directory "$app_bundle/Contents/Resources" --language en --language zh-Hans \
  --serialization-format text
# 公式字体只作应用内进程注册，保留字体许可和版权。
mkdir -p "$app_bundle/Contents/Resources/Fonts"
rm -rf "$app_bundle/Contents/Resources/Fonts/KaTeX"
cp -R apps/macos/Resources/Fonts/KaTeX "$app_bundle/Contents/Resources/Fonts/"
# 应用自身的许可证和第三方许可证声明随包分发，关于窗口里有入口
cp LICENSE "$app_bundle/Contents/Resources/LICENSE.txt"
python3 -B tools/third-party-notices.py --output "$app_bundle/Contents/Resources/ThirdPartyNotices.txt"
# 用当前提交的历史提交数生成纯数字构建号。
build_number="$(git rev-list --count HEAD)"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $build_number" "$app_bundle/Contents/Info.plist"
codesign --force --sign - "$app_bundle/Contents/Helpers/hortus"
codesign --force --sign - "$app_bundle"
print "构建完成：$PWD/$app_bundle"
