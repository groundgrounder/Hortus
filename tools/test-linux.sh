#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# 在隔离 Xvfb 虚拟屏与临时 XDG 目录中运行 Linux GTK4 测试。
# 用法：
#   ./tools/test-linux.sh                                 # 默认运行 --features automation 全量测试
#   ./tools/test-linux.sh --no-default-features --no-run  # 仅编译生产无特性测试目标
#   ./tools/test-linux.sh --all-gates                     # 依次校验 --no-default-features --no-run 与强制全量 GTK 测试
#   ./tools/test-linux.sh --exec <command> [args...]      # 在隔离 Xvfb 虚拟屏内执行指定命令
#   ./tools/test-linux.sh [cargo test args...] [-- libtest args...]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# 彻底阻断 GTK4 / XTest 连接宿主 Wayland 或 X11 桌面会话。
unset WAYLAND_DISPLAY XAUTHORITY DISPLAY

if ! command -v xvfb-run >/dev/null 2>&1; then
  echo "错误：未找到 xvfb-run，拒绝在真实桌面运行 Linux GTK 测试。请在 nix develop 环境中运行，或先安装 xvfb-run。" >&2
  exit 127
fi

# 优先使用 --auto-display (-d -w 0)，交由 Xvfb -displayfd 阻塞分配真可用显示号，
# 绕过残留的 .X*-lock / .tX*-lock；仅在外部旧版 xvfb-run 缺少该参数时回退 -a。
xvfb_help="$(xvfb-run --help 2>&1 || true)"
if [[ "$xvfb_help" == *"--auto-display"* ]]; then
  xvfb_args=(-d -w 0 -s "-screen 0 1600x1000x24")
else
  xvfb_args=(-a -s "-screen 0 1600x1000x24")
fi

TMP_ISOLATION="$(mktemp -d "${TMPDIR:-/tmp}/hortus-linux-test.XXXXXX")"
cleanup() {
  rm -rf "$TMP_ISOLATION"
}
trap cleanup EXIT

mkdir -p "${TMP_ISOLATION}/config" "${TMP_ISOLATION}/cache" "${TMP_ISOLATION}/data"

export GDK_BACKEND=x11
export GSK_RENDERER=cairo
export GSETTINGS_BACKEND=memory
export NO_AT_BRIDGE=1
export GTK_A11Y=none
export GTK_USE_PORTAL=0
export GIO_USE_VFS=local
export HORTUS_VIRTUAL_SCREEN=1

export XDG_CONFIG_HOME="${TMP_ISOLATION}/config"
export XDG_CACHE_HOME="${TMP_ISOLATION}/cache"
export XDG_DATA_HOME="${TMP_ISOLATION}/data"
export HORTUS_CONFIG_DIR="${TMP_ISOLATION}/config/hortus"
export HORTUS_CACHE_DIR="${TMP_ISOLATION}/cache/hortus"
export HORTUS_DATA_DIR="${TMP_ISOLATION}/data/hortus"

if [[ -z "${HORTUS_KATEX_FONTS_DIR:-}" && -d "${ROOT}/apps/macos/Resources/Fonts/KaTeX" ]]; then
  export HORTUS_KATEX_FONTS_DIR="${ROOT}/apps/macos/Resources/Fonts/KaTeX"
fi

if [[ "${1:-}" == "--exec" ]]; then
  shift
  if [[ $# -eq 0 ]]; then
    echo "用法：$0 --exec <command> [args...]" >&2
    exit 2
  fi
  xvfb-run "${xvfb_args[@]}" "$@"
  exit $?
fi

if [[ "${1:-}" == "--all-gates" ]]; then
  shift
  cd "$ROOT"
  cargo test --manifest-path "${ROOT}/apps/linux/Cargo.toml" --locked --no-default-features --no-run
  export HORTUS_REQUIRE_GTK_TESTS=1
  xvfb-run "${xvfb_args[@]}" cargo test --manifest-path "${ROOT}/apps/linux/Cargo.toml" --locked --features automation -- --test-threads=1 "$@"
  exit $?
fi

cd "$ROOT"

cargo_args=()
libtest_args=()
seen_sep=0
for arg in "$@"; do
  if [[ "$seen_sep" == "0" && "$arg" == "--" ]]; then
    seen_sep=1
    continue
  fi
  if [[ "$seen_sep" == "0" ]]; then
    cargo_args+=("$arg")
  else
    libtest_args+=("$arg")
  fi
done

has_manifest=0
has_locked=0
has_features=0
has_no_run=0
for arg in "${cargo_args[@]}"; do
  case "$arg" in
    --manifest-path|--manifest-path=*) has_manifest=1 ;;
    --locked) has_locked=1 ;;
    --no-default-features|--features|--features=*|-F|-F*|--all-features) has_features=1 ;;
    --no-run) has_no_run=1 ;;
  esac
done

has_test_threads=0
for arg in "${libtest_args[@]}"; do
  case "$arg" in
    --test-threads|--test-threads=*) has_test_threads=1 ;;
  esac
done

cmd=(cargo test)
if [[ "$has_manifest" == "0" ]]; then
  cmd+=(--manifest-path "${ROOT}/apps/linux/Cargo.toml")
fi
if [[ "$has_locked" == "0" ]]; then
  cmd+=(--locked)
fi
if [[ "$has_features" == "0" ]]; then
  cmd+=(--features automation)
fi
if [[ "${#cargo_args[@]}" -gt 0 ]]; then
  cmd+=("${cargo_args[@]}")
fi

if [[ "$has_no_run" == "0" ]]; then
  if [[ "$has_test_threads" == "0" ]]; then
    libtest_args+=(--test-threads=1)
  fi
  cmd+=(-- "${libtest_args[@]}")
elif [[ "$seen_sep" == "1" ]]; then
  cmd+=(-- "${libtest_args[@]}")
fi

xvfb-run "${xvfb_args[@]}" "${cmd[@]}"
