#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Android 标准测试与发包门禁流水线：
#   Gate 1 (--unit)          : 文案门禁 + 公开树检查 + 全量 JVM 单测（解析 TEST-*.xml）
#   Gate 2 (--instrumented)  : 后台无窗隔离 AVD 跑通全部 androidTest（支持 --class 定向）+ logcat 致命异常扫描
#   Gate 3 (--release-smoke) : 签名 Release R8 APK 静态验签 + 无窗真装端到端冒烟（演示库 + 01/02/05/09 压测）
#   Gate 4 (--visual-shots)  : 手机 (1080x2400/420dpi) 与平板 (2560x1600/320dpi) 明暗关键屏截图集
# 默认无参或 --all-gates 顺序跑通全部 4 道门禁。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

PACKAGE_NAME="io.github.groundgrounder.hortus"
TEST_PACKAGE_NAME="${PACKAGE_NAME}.test"
MAIN_ACTIVITY="${PACKAGE_NAME}/.MainActivity"
EXTRA_OPEN_VAULT="io.github.groundgrounder.hortus.OPEN_VAULT"
EXTRA_OPEN_NOTE="io.github.groundgrounder.hortus.OPEN_NOTE"
EXPECTED_SIGNER_SHA256="744ac25930da3520f7c67244830d1decf1067622b45b95335845ab56b6a7875b"
SIGNING_ENV_DEFAULT="${HOME}/.config/hortus-android-signing/signing.env"
DEVICE_VAULT="/sdcard/Documents/HortusReleaseSmokeVault"
SYSIMG_REL="system-images/android-36.1/google_apis/arm64-v8a/"

RUN_UNIT=0
RUN_INSTRUMENTED=0
RUN_RELEASE_SMOKE=0
RUN_VISUAL_SHOTS=0
ANY_FLAG=0
TEST_CLASS=""
RELEASE_APK_ARG=""
OUTPUT_DIR="${ROOT}/target/reports/android-test"

while (( $# > 0 )); do
  case "$1" in
    --unit)
      RUN_UNIT=1; ANY_FLAG=1; shift ;;
    --instrumented)
      RUN_INSTRUMENTED=1; ANY_FLAG=1; shift ;;
    --class)
      TEST_CLASS="${2:-}"; shift 2 ;;
    --release-smoke)
      RUN_RELEASE_SMOKE=1; ANY_FLAG=1; shift ;;
    --release-apk)
      RELEASE_APK_ARG="${2:-}"; shift 2 ;;
    --visual-shots)
      RUN_VISUAL_SHOTS=1; ANY_FLAG=1; shift ;;
    --output)
      OUTPUT_DIR="${2:-}"; shift 2 ;;
    --all-gates)
      RUN_UNIT=1; RUN_INSTRUMENTED=1; RUN_RELEASE_SMOKE=1; RUN_VISUAL_SHOTS=1; ANY_FLAG=1; shift ;;
    -h|--help)
      sed -n '2,9p' "${BASH_SOURCE[0]}"
      exit 0 ;;
    *)
      printf '未知参数: %s\n' "$1" >&2
      exit 2 ;;
  esac
done

if (( ANY_FLAG == 0 )); then
  RUN_UNIT=1
  RUN_INSTRUMENTED=1
  RUN_RELEASE_SMOKE=1
  RUN_VISUAL_SHOTS=1
fi

OUTPUT_DIR="$(python3 -B -c 'import os,sys; print(os.path.abspath(os.path.expanduser(sys.argv[1])))' "$OUTPUT_DIR")"
mkdir -p "$OUTPUT_DIR"

# 1. 自动探测 Rust、JDK 17、Android SDK 与 NDK
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
  export PATH="$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
fi

if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/java" ]]; then
  for candidate in \
    "/Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home" \
    "/Applications/Android Studio.app/Contents/jbr/Contents/Home"; do
    if [[ -x "$candidate/bin/java" ]]; then
      export JAVA_HOME="$candidate"
      break
    fi
  done
fi
if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/java" ]]; then
  printf '%s\n' '错误：未找到可用的 JDK 17（请设置 JAVA_HOME）' >&2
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

if [[ -z "${ANDROID_NDK_HOME:-}" || ! -d "${ANDROID_NDK_HOME}" ]]; then
  if [[ -d "$ANDROID_HOME/ndk" ]]; then
    ndk_found="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1 || true)"
    if [[ -n "$ndk_found" ]]; then
      export ANDROID_NDK_HOME="$ndk_found"
    fi
  fi
  if [[ -z "${ANDROID_NDK_HOME:-}" && -d "/opt/homebrew/share/android-ndk" ]]; then
    export ANDROID_NDK_HOME="$(cd "/opt/homebrew/share/android-ndk" && pwd -P)"
  fi
fi

ADB="$ANDROID_HOME/platform-tools/adb"
EMULATOR="$ANDROID_HOME/emulator/emulator"
BUILD_TOOLS_DIR="$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
APKSIGNER="$BUILD_TOOLS_DIR/apksigner"
ZIPALIGN="$BUILD_TOOLS_DIR/zipalign"

# 2. 隔离后台无窗模拟器生命周期管理
TMP_ROOT=""
EMU_PID=""
EMU_SERIAL=""
EMU_PORT=""

cleanup() {
  local exit_code=$?
  set +e
  if [[ -n "$EMU_SERIAL" && -x "$ADB" ]]; then
    "$ADB" -s "$EMU_SERIAL" emu kill >/dev/null 2>&1 || true
  fi
  if [[ -n "$EMU_PID" ]]; then
    local waited=0
    while kill -0 "$EMU_PID" >/dev/null 2>&1 && (( waited < 15 )); do
      sleep 1
      waited=$((waited + 1))
    done
    if kill -0 "$EMU_PID" >/dev/null 2>&1; then
      kill -9 "$EMU_PID" >/dev/null 2>&1 || true
      wait "$EMU_PID" >/dev/null 2>&1 || true
    fi
  fi
  if [[ -n "$TMP_ROOT" && -d "$TMP_ROOT" ]]; then
    rm -rf "$TMP_ROOT"
  fi
  exit "$exit_code"
}
trap cleanup EXIT INT TERM

ensure_tmp_root() {
  if [[ -z "$TMP_ROOT" ]]; then
    TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/hortus-android-test.XXXXXX")"
  fi
}

pick_free_emulator_port() {
  python3 -B - <<'PY'
import socket
for port in range(5560, 5680, 2):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s1, socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s2:
        try:
            s1.bind(('127.0.0.1', port))
            s2.bind(('127.0.0.1', port + 1))
            print(port)
            break
        except OSError:
            continue
PY
}

ensure_headless_emulator() {
  if [[ -n "$EMU_SERIAL" ]]; then
    return 0
  fi
  local sysimg_abs="${ANDROID_HOME}/${SYSIMG_REL}"
  if [[ ! -d "$sysimg_abs" ]]; then
    printf '错误：未找到已安装的持久化系统镜像 %s\n' "$sysimg_abs" >&2
    exit 1
  fi
  ensure_tmp_root
  local avd_home="$TMP_ROOT/avd"
  local avd_name="hortus_headless_api36"
  local avd_dir="$avd_home/${avd_name}.avd"
  mkdir -p "$avd_dir"

  cat > "$avd_home/${avd_name}.ini" <<EOF
avd.ini.encoding=UTF-8
path=$avd_dir
target=android-36.1
EOF

  cat > "$avd_dir/config.ini" <<EOF
AvdId=$avd_name
PlayStore.enabled=false
abi.type=arm64-v8a
avd.ini.displayname=Hortus Headless API 36.1
avd.ini.encoding=UTF-8
disk.dataPartition.size=6G
fastboot.chosenSnapshotFile=
fastboot.forceChosenSnapshotBoot=no
fastboot.forceColdBoot=yes
fastboot.forceFastBoot=no
hw.accelerometer=yes
hw.arc=false
hw.audioInput=no
hw.battery=yes
hw.camera.back=none
hw.camera.front=none
hw.cpu.arch=arm64
hw.cpu.ncore=4
hw.dPad=no
hw.gps=yes
hw.gpu.enabled=yes
hw.gpu.mode=auto
hw.initialOrientation=portrait
hw.keyboard=yes
hw.lcd.density=420
hw.lcd.height=2400
hw.lcd.width=1080
hw.mainKeys=no
hw.ramSize=4096
hw.sdCard=yes
hw.trackBall=no
image.sysdir.1=$SYSIMG_REL
sdcard.size=512M
showDeviceFrame=no
skin.dynamic=yes
tag.display=Google APIs
tag.id=google_apis
target=android-36.1
vm.heapSize=512
EOF

  EMU_PORT="$(pick_free_emulator_port)"
  if [[ -z "$EMU_PORT" ]]; then
    printf '%s\n' '错误：未找到空闲模拟器端口' >&2
    exit 1
  fi
  EMU_SERIAL="emulator-${EMU_PORT}"
  printf '启动后台无窗隔离模拟器 %s (port=%s, ANDROID_AVD_HOME=%s)...\n' "$avd_name" "$EMU_PORT" "$avd_home"
  ANDROID_AVD_HOME="$avd_home" "$EMULATOR" \
    -avd "$avd_name" \
    -port "$EMU_PORT" \
    -no-window -no-audio -no-boot-anim -no-snapshot-save \
    -gpu auto \
    > "$OUTPUT_DIR/emulator-boot.log" 2>&1 &
  EMU_PID=$!

  "$ADB" start-server >/dev/null 2>&1 || true
  local deadline=$(( $(date +%s) + 240 ))
  while (( $(date +%s) < deadline )); do
    if ! kill -0 "$EMU_PID" >/dev/null 2>&1; then
      printf '错误：模拟器进程提前退出，见 %s/emulator-boot.log\n' "$OUTPUT_DIR" >&2
      tail -n 40 "$OUTPUT_DIR/emulator-boot.log" >&2 || true
      exit 1
    fi
    local booted
    booted="$("$ADB" -s "$EMU_SERIAL" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r' || true)"
    if [[ "$booted" == "1" ]]; then
      local pm_ok
      pm_ok="$("$ADB" -s "$EMU_SERIAL" shell pm path android 2>/dev/null || true)"
      if [[ "$pm_ok" == *"package:"* ]]; then
        "$ADB" -s "$EMU_SERIAL" shell wm dismiss-keyguard >/dev/null 2>&1 || true
        "$ADB" -s "$EMU_SERIAL" shell settings put global window_animation_scale 0 >/dev/null 2>&1 || true
        "$ADB" -s "$EMU_SERIAL" shell settings put global transition_animation_scale 0 >/dev/null 2>&1 || true
        "$ADB" -s "$EMU_SERIAL" shell settings put global animator_duration_scale 0 >/dev/null 2>&1 || true
        printf '模拟器就绪: %s\n' "$EMU_SERIAL"
        return 0
      fi
    fi
    sleep 2
  done
  printf '错误：等待模拟器 %s 启动超时\n' "$EMU_SERIAL" >&2
  exit 1
}

scan_logcat_fatal() {
  local logfile="$1"
  local label="$2"
  local hits
  hits="$(grep -En 'FATAL EXCEPTION|ANR in |OutOfMemoryError|StackOverflowError' "$logfile" || true)"
  if [[ -n "$hits" ]]; then
    printf 'FAIL [%s]: logcat 命中严重异常：\n%s\n' "$label" "$hits" >&2
    exit 1
  fi
  printf 'PASS [%s]: logcat 4 类致命异常 0 命中\n' "$label"
}

prepare_stress_vault() {
  ensure_tmp_root
  local vault_dir="$TMP_ROOT/stress-vault"
  rm -rf "$vault_dir"
  mkdir -p "$vault_dir"
  cp -R "$ROOT/fixtures/demo-vault/." "$vault_dir/"
  python3 -B - "$vault_dir" <<'PY'
import sys
from pathlib import Path

vault = Path(sys.argv[1])
zwj = "\U0001F468\u200D\U0001F469\u200D\U0001F467\u200D\U0001F466"
extb = "\U0001F680\U0001F9EA"

# Rich markdown note for visual inspection & smoke.
rich = """---
title: Hortus 综合预览
tags: [android, editor, preview]
status: active
---

# Hortus 综合排版样本

正文包含 **加粗文本**、*斜体*、`inlineCode()`、==高亮标记== 以及 [[01-stress-cjk|长文档样本]]。

- [ ] 待完成验证项
- [x] 已完成排版统一

> 引用段落保持克制左竖线与统一阅读行距。

> [!NOTE] 提示块
> 实时预览与源码态共用同一原生文本引擎。

```kotlin
fun greet(name: String): String {
    val label = "Hortus"
    return "$label: $name"
}
```

$$
\\int_{0}^{\\infty} e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}
$$

| 模块 | 状态 | 说明 |
| :--- | :---: | ---: |
| 编辑器 | 统一 | 实时预览与源码合一 |
| 滚动条 | 统一 | 固定权重零抖动 |

```mermaid
flowchart LR
    A[阅读] --> B[实时预览]
    B --> C[源码模式]
    C --> A
```

""" + "\n\n".join(f"## 章节 {i}\n\n段落 {i} 用于验证阅读态与编辑态平滑滚动以及滚动条位置与粗细一致。" for i in range(1, 22)) + "\n"
(vault / "00-rich-demo.md").write_text(rich, encoding="utf-8")

# 01: ~1.2 MB dense CJK + emoji markdown.
cjk_mix = "这里是一段密集中文正文内容，包含常见汉字与标点符号，用来压测移动端长文实时预览与透明滑窗。"
ascii_mix = "Mixed **bold** and `code` tokens for wrapping check. "
lines_01 = ["# 百万字级中文实时预览压测样本\n"]
for i in range(2, 4600):
    if i % 10 == 0:
        lines_01.append(f"## 第 {i // 10} 节 · 中文标题 {zwj} {extb} ({i})\n")
    else:
        lines_01.append(f"第{i}行：{cjk_mix}{ascii_mix}{cjk_mix[:24]}{zwj}{extb} end.\n")
(vault / "01-stress-cjk.md").write_text("".join(lines_01), encoding="utf-8")

# 02: Large 120-row table (>200 cells summary card).
rows_02 = ["# 超大表格摘要压测样本\n\n", "| C1 | C2 | C3 | C4 | C5 |\n", "| :--- | :---: | ---: | :--- | :--- |\n"]
for r in range(120):
    rows_02.append(f"| R{r}A | R{r}B | R{r}C | R{r}D | R{r}E |\n")
(vault / "02-large-table.md").write_text("".join(rows_02), encoding="utf-8")

# 05: 24.5K single ultra-long line.
unit = f"超长单行测试_{zwj}{extb}_word_"
long_line = unit * ((24500 // len(unit)) + 1)
(vault / "05-long-line.md").write_text(f"{long_line}\n\n## Tail Heading\n\nEnd line.\n", encoding="utf-8")

# 09: ~5 MB markdown.
md_cjk = "示例中文段落包含 **加粗文字**、*斜体*、`代码` 与常规说明，用于验证五兆文档透明滑窗实时预览。"
md_ascii = "Markdown prose with **bold** and *italic* plus `inline` tokens. "
lines_09 = ["# 五兆级超大型文档合成样本\n"]
for i in range(2, 26000):
    if i % 50 == 0:
        lines_09.append(f"## 章节 {i // 50} · 综合内容标题 {zwj} {extb} [{i}]\n")
    elif i % 17 == 0:
        lines_09.append(f"- 列表 {i}: {md_cjk}{md_ascii}({i})\n")
    else:
        lines_09.append(f"P{i}: {md_cjk}{md_ascii}补{i}。\n")
(vault / "09-stress-5mb.md").write_text("".join(lines_09), encoding="utf-8")
PY

  "$ADB" -s "$EMU_SERIAL" shell rm -rf "$DEVICE_VAULT"
  "$ADB" -s "$EMU_SERIAL" shell mkdir -p "$DEVICE_VAULT"
  for item in "$vault_dir"/*; do
    "$ADB" -s "$EMU_SERIAL" push "$item" "$DEVICE_VAULT/" >/dev/null
  done
}

# Python UIAutomator 辅助函数：按 content-desc / text 轮询点击控件（支持中英双语候选）。
tap_ui_control() {
  local labels_csv="$1"
  python3 -B - "$ADB" "$EMU_SERIAL" "$labels_csv" <<'PY'
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET

adb, serial, labels_csv = sys.argv[1], sys.argv[2], sys.argv[3]
labels = [x.strip() for x in labels_csv.split("|") if x.strip()]
deadline = time.monotonic() + 18.0
last_error = ""
while time.monotonic() < deadline:
    try:
        subprocess.run([adb, "-s", serial, "shell", "uiautomator", "dump", "/sdcard/hortus-ui.xml"],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
        raw = subprocess.run([adb, "-s", serial, "shell", "cat", "/sdcard/hortus-ui.xml"],
                             check=True, capture_output=True, text=True, timeout=10).stdout
        root = ET.fromstring(raw)
        for node in root.iter("node"):
            desc = node.attrib.get("content-desc", "")
            text = node.attrib.get("text", "")
            enabled = node.attrib.get("enabled", "true") == "true"
            if enabled and (desc in labels or text in labels):
                bounds = node.attrib.get("bounds", "")
                m = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", bounds)
                if m:
                    x1, y1, x2, y2 = map(int, m.groups())
                    cx, cy = (x1 + x2) // 2, (y1 + y2) // 2
                    subprocess.run([adb, "-s", serial, "shell", "input", "tap", str(cx), str(cy)], check=True)
                    sys.exit(0)
    except Exception as exc:
        last_error = str(exc)
    time.sleep(0.8)
raise SystemExit(f"未在界面找到可用控件: {labels} ({last_error})")
PY
}

assert_ui_text_absent() {
  local needle="$1"
  python3 -B - "$ADB" "$EMU_SERIAL" "$needle" <<'PY'
import subprocess
import sys
import xml.etree.ElementTree as ET

adb, serial, needle = sys.argv[1], sys.argv[2], sys.argv[3]
subprocess.run([adb, "-s", serial, "shell", "uiautomator", "dump", "/sdcard/hortus-ui.xml"],
               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
raw = subprocess.run([adb, "-s", serial, "shell", "cat", "/sdcard/hortus-ui.xml"],
                     check=True, capture_output=True, text=True).stdout
root = ET.fromstring(raw)
for node in root.iter("node"):
    if needle in node.attrib.get("text", "") or needle in node.attrib.get("content-desc", ""):
        raise SystemExit(f"不应出现的退役文案命中: {needle}")
PY
}

assert_app_alive() {
  local label="$1"
  local pid
  pid="$("$ADB" -s "$EMU_SERIAL" shell pidof "$PACKAGE_NAME" 2>/dev/null | tr -d '\r' || true)"
  if [[ -z "$pid" ]]; then
    printf 'FAIL [%s]: 应用进程未存活\n' "$label" >&2
    exit 1
  fi
}

take_shot() {
  local name="$1"
  local dest="$OUTPUT_DIR/shots/${name}.png"
  mkdir -p "$OUTPUT_DIR/shots"
  "$ADB" -s "$EMU_SERIAL" exec-out screencap -p > "$dest"
  local bytes
  bytes="$(wc -c < "$dest" | tr -d ' ')"
  if (( bytes < 4096 )); then
    printf 'FAIL [shot %s]: 截图体积异常过小 (%s B)\n' "$name" "$bytes" >&2
    exit 1
  fi
}

open_note_on_device() {
  local note_path="$1"
  "$ADB" -s "$EMU_SERIAL" shell am start -W -S \
    -n "$MAIN_ACTIVITY" \
    --es "$EXTRA_OPEN_VAULT" "$DEVICE_VAULT" \
    --es "$EXTRA_OPEN_NOTE" "$note_path" \
    >/dev/null
  sleep 2
}

# ==================== Gate 1: 静态检查 + 全量 JVM 单测 ====================
UNIT_SUMMARY=""
if (( RUN_UNIT == 1 )); then
  printf '%s\n' '=== Gate 1: 静态检查与全量 JVM 单测 ==='
  python3 -B tools/check-ui-copy.py --no-write
  python3 -B tools/check-public-tree.py
  (
    cd apps/android
    ./gradlew :app:testDebugUnitTest --rerun-tasks --no-daemon
  )
  UNIT_SUMMARY="$(python3 -B - <<'PY'
import glob
import json
import sys
import xml.etree.ElementTree as ET

files = sorted(glob.glob("apps/android/app/build/test-results/testDebugUnitTest/TEST-*.xml"))
if not files:
    raise SystemExit("未找到任何 TEST-*.xml 结果文件")
tests = failures = errors = skipped = 0
for path in files:
    root = ET.parse(path).getroot()
    tests += int(root.attrib.get("tests", 0))
    failures += int(root.attrib.get("failures", 0))
    errors += int(root.attrib.get("errors", 0))
    skipped += int(root.attrib.get("skipped", 0))
summary = {"suites": len(files), "tests": tests, "failures": failures, "errors": errors, "skipped": skipped}
print(json.dumps(summary))
if tests <= 0 or failures > 0 or errors > 0 or skipped > 0:
    sys.exit(1)
PY
)"
  printf 'PASS [Gate 1]: %s\n' "$UNIT_SUMMARY"
fi

# ==================== Gate 2: 全量 androidTest 仪器回归 ====================
INSTRUMENTED_SUMMARY=""
if (( RUN_INSTRUMENTED == 1 )); then
  printf '%s\n' '=== Gate 2: 后台无窗全量 androidTest 仪器回归 ==='
  ./tools/build-android.sh --debug
  (
    cd apps/android
    ./gradlew :app:assembleDebugAndroidTest \
      "-PhortusVersionCode=$(git rev-list --count HEAD)" \
      "-PhortusNdkPath=${ANDROID_NDK_HOME}" \
      --no-daemon
  )
  ensure_headless_emulator
  "$ADB" -s "$EMU_SERIAL" install -r -t "apps/android/app/build/outputs/apk/debug/app-debug.apk" >/dev/null
  "$ADB" -s "$EMU_SERIAL" install -r -t "apps/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk" >/dev/null
  "$ADB" -s "$EMU_SERIAL" shell appops set "$PACKAGE_NAME" MANAGE_EXTERNAL_STORAGE allow >/dev/null 2>&1 || true
  "$ADB" -s "$EMU_SERIAL" logcat -c

  inst_args=(-w -r)
  if [[ -n "$TEST_CLASS" ]]; then
    inst_args+=(-e class "$TEST_CLASS")
  fi
  set +e
  "$ADB" -s "$EMU_SERIAL" shell am instrument "${inst_args[@]}" "${TEST_PACKAGE_NAME}/androidx.test.runner.AndroidJUnitRunner" \
    | tee "$OUTPUT_DIR/instrumented.log"
  inst_rc=${PIPESTATUS[0]}
  set -e
  "$ADB" -s "$EMU_SERIAL" logcat -d > "$OUTPUT_DIR/instrumented-logcat.txt"
  if (( inst_rc != 0 )); then
    printf 'FAIL [Gate 2]: am instrument 退出码 %s\n' "$inst_rc" >&2
    exit 1
  fi
  if ! grep -q 'INSTRUMENTATION_CODE: -1' "$OUTPUT_DIR/instrumented.log"; then
    printf 'FAIL [Gate 2]: 缺少 INSTRUMENTATION_CODE: -1，见 %s/instrumented.log\n' "$OUTPUT_DIR" >&2
    exit 1
  fi
  if grep -q 'FAILURES!!!' "$OUTPUT_DIR/instrumented.log" || grep -Eq 'INSTRUMENTATION_STATUS_CODE: -(1|2)([[:space:]]|$)' "$OUTPUT_DIR/instrumented.log"; then
    printf 'FAIL [Gate 2]: 仪器测试存在失败项，见 %s/instrumented.log\n' "$OUTPUT_DIR" >&2
    exit 1
  fi
  scan_logcat_fatal "$OUTPUT_DIR/instrumented-logcat.txt" "Gate 2"
  INSTRUMENTED_SUMMARY="$(grep -E 'OK \([0-9]+ tests?\)' "$OUTPUT_DIR/instrumented.log" | tail -n 1 || true)"
  printf 'PASS [Gate 2]: %s\n' "${INSTRUMENTED_SUMMARY:-done}"
fi

# ==================== Gate 3: 签名 Release R8 APK 端到端冒烟 ====================
RELEASE_APK=""
if (( RUN_RELEASE_SMOKE == 1 || RUN_VISUAL_SHOTS == 1 )); then
  if [[ -n "$RELEASE_APK_ARG" ]]; then
    RELEASE_APK="$(python3 -B -c 'import os,sys; print(os.path.abspath(os.path.expanduser(sys.argv[1])))' "$RELEASE_APK_ARG")"
  elif (( RUN_RELEASE_SMOKE == 1 )); then
    printf '%s\n' '=== Gate 3a: 构建正式签名 Release R8 APK ==='
    if [[ ! -f "$SIGNING_ENV_DEFAULT" ]]; then
      printf '错误：未找到签名配置文件 %s\n' "$SIGNING_ENV_DEFAULT" >&2
      exit 1
    fi
    (
      set +x
      set -a
      # shellcheck disable=SC1090
      source "$SIGNING_ENV_DEFAULT"
      set +a
      ./tools/build-android.sh --release
    )
    if [[ ! -f "build/android/hortus-release-arm64.apk" ]]; then
      printf '%s\n' '错误：未产出已签名 build/android/hortus-release-arm64.apk' >&2
      exit 1
    fi
    RELEASE_APK="$OUTPUT_DIR/hortus-release-arm64.apk"
    cp "build/android/hortus-release-arm64.apk" "$RELEASE_APK"
  fi
fi

if (( RUN_RELEASE_SMOKE == 1 )); then
  printf '%s\n' '=== Gate 3b: Release APK 静态验签与 16 KB 对齐检查 ==='
  python3 -B tools/check-android-smoke.py \
    --apk "$RELEASE_APK" \
    --release \
    --static-only \
    --expect-signer-sha256 "$EXPECTED_SIGNER_SHA256" \
    --output "$OUTPUT_DIR/release-static"
  "$APKSIGNER" verify --print-certs "$RELEASE_APK" > "$OUTPUT_DIR/apksigner-verify.txt"
  "$ZIPALIGN" -c -P 16 4 "$RELEASE_APK"
  printf 'PASS [Gate 3b]: apksigner + zipalign 16KB 验签通过\n'

  printf '%s\n' '=== Gate 3c: 后台无窗真装签名 Release APK 端到端冒烟 ==='
  ensure_headless_emulator
  "$ADB" -s "$EMU_SERIAL" uninstall "$TEST_PACKAGE_NAME" >/dev/null 2>&1 || true
  "$ADB" -s "$EMU_SERIAL" uninstall "$PACKAGE_NAME" >/dev/null 2>&1 || true
  "$ADB" -s "$EMU_SERIAL" install -r "$RELEASE_APK" >/dev/null
  "$ADB" -s "$EMU_SERIAL" shell appops set "$PACKAGE_NAME" MANAGE_EXTERNAL_STORAGE allow >/dev/null 2>&1 || true
  prepare_stress_vault
  "$ADB" -s "$EMU_SERIAL" logcat -c

  # 1. 冷启动首页
  "$ADB" -s "$EMU_SERIAL" shell am start -W -S -n "$MAIN_ACTIVITY" >/dev/null
  sleep 2
  assert_app_alive "release cold start home"

  # 2. 富文档阅读与滚动 + 源码/编辑切换
  open_note_on_device "00-rich-demo.md"
  assert_app_alive "release rich reading"
  "$ADB" -s "$EMU_SERIAL" shell input swipe 540 1800 540 500 350
  sleep 1
  "$ADB" -s "$EMU_SERIAL" shell input swipe 540 500 540 1800 350
  sleep 1
  tap_ui_control "Source mode|源码模式"
  sleep 2
  assert_app_alive "release readonly source"
  tap_ui_control "Edit note|编辑笔记"
  sleep 2
  assert_app_alive "release editing source"
  tap_ui_control "Source mode|源码模式"
  sleep 2
  assert_app_alive "release editing live preview"
  tap_ui_control "Done|完成"
  sleep 2

  # 3. 大文件（01 / 02 / 05 / 09）切入完整实时预览编辑 + 滑窗滚动（断言无退役降级文案）
  for sample in "01-stress-cjk.md" "02-large-table.md" "05-long-line.md" "09-stress-5mb.md"; do
    open_note_on_device "$sample"
    assert_app_alive "release open $sample"
    tap_ui_control "Edit note|编辑笔记"
    sleep 3
    assert_app_alive "release edit $sample"
    assert_ui_text_absent "simplified editing"
    assert_ui_text_absent "精简编辑模式"
    assert_ui_text_absent "Previous section"
    assert_ui_text_absent "上一段"
    "$ADB" -s "$EMU_SERIAL" shell input swipe 540 1850 540 450 280
    sleep 1
    "$ADB" -s "$EMU_SERIAL" shell input swipe 540 1850 540 450 280
    sleep 1
    "$ADB" -s "$EMU_SERIAL" shell input swipe 540 450 540 1850 280
    sleep 1
    assert_app_alive "release scroll $sample"
    tap_ui_control "Done|完成"
    sleep 2
  done

  # 4. 平板 / 手机分辨率切换稳定性
  "$ADB" -s "$EMU_SERIAL" shell wm size 2560x1600
  "$ADB" -s "$EMU_SERIAL" shell wm density 320
  sleep 2
  assert_app_alive "release tablet resize"
  "$ADB" -s "$EMU_SERIAL" shell wm size 1080x2400
  "$ADB" -s "$EMU_SERIAL" shell wm density 420
  sleep 2
  assert_app_alive "release phone resize"

  "$ADB" -s "$EMU_SERIAL" logcat -d > "$OUTPUT_DIR/release-logcat.txt"
  scan_logcat_fatal "$OUTPUT_DIR/release-logcat.txt" "Gate 3c"
  printf 'PASS [Gate 3]: 签名 Release R8 APK 端到端冒烟全部通过\n'
fi

# ==================== Gate 4: 手机 + 平板明暗关键屏截图集 ====================
if (( RUN_VISUAL_SHOTS == 1 )); then
  printf '%s\n' '=== Gate 4: 手机 + 平板双形态明暗关键屏截图 ==='
  ensure_headless_emulator
  if ! "$ADB" -s "$EMU_SERIAL" shell pm path "$PACKAGE_NAME" >/dev/null 2>&1; then
    if [[ -n "$RELEASE_APK" && -f "$RELEASE_APK" ]]; then
      "$ADB" -s "$EMU_SERIAL" install -r "$RELEASE_APK" >/dev/null
    elif [[ -f "apps/android/app/build/outputs/apk/debug/app-debug.apk" ]]; then
      "$ADB" -s "$EMU_SERIAL" install -r -t "apps/android/app/build/outputs/apk/debug/app-debug.apk" >/dev/null
    else
      printf '%s\n' '错误：未安装可截图的 APK，请传 --release-apk 或先运行 --release-smoke' >&2
      exit 1
    fi
    "$ADB" -s "$EMU_SERIAL" shell appops set "$PACKAGE_NAME" MANAGE_EXTERNAL_STORAGE allow >/dev/null 2>&1 || true
  fi
  if ! "$ADB" -s "$EMU_SERIAL" shell test -f "$DEVICE_VAULT/00-rich-demo.md" >/dev/null 2>&1; then
    prepare_stress_vault
  fi

  capture_form_factor() {
    local form="$1"
    local size="$2"
    local density="$3"
    "$ADB" -s "$EMU_SERIAL" shell wm size "$size"
    "$ADB" -s "$EMU_SERIAL" shell wm density "$density"
    sleep 1
    for theme in light dark; do
      if [[ "$theme" == "dark" ]]; then
        "$ADB" -s "$EMU_SERIAL" shell cmd uimode night yes >/dev/null
      else
        "$ADB" -s "$EMU_SERIAL" shell cmd uimode night no >/dev/null
      fi
      sleep 1
      # 1. 首页（含最近文件夹列表，验证左上角无品牌 logo）+ 2. 设置页（原生 M3 字号 Slider 与分组圆角）
      open_note_on_device "00-rich-demo.md"
      sleep 1
      "$ADB" -s "$EMU_SERIAL" shell am start -W -S -n "$MAIN_ACTIVITY" >/dev/null
      sleep 2
      take_shot "${form}-${theme}-home"
      tap_ui_control "Settings|设置"
      sleep 2
      take_shot "${form}-${theme}-settings"
      # 3. 阅读态 + 4. 只读源码态 + 5. 实时预览编辑态
      open_note_on_device "00-rich-demo.md"
      sleep 2
      take_shot "${form}-${theme}-reading"
      tap_ui_control "Source mode|源码模式"
      sleep 2
      take_shot "${form}-${theme}-readonly-source"
      tap_ui_control "Source mode|源码模式"
      sleep 1
      tap_ui_control "Edit note|编辑笔记"
      sleep 2
      take_shot "${form}-${theme}-live-preview-edit"
      # 6. 大文件完整实时预览编辑态
      open_note_on_device "01-stress-cjk.md"
      sleep 2
      tap_ui_control "Edit note|编辑笔记"
      sleep 3
      take_shot "${form}-${theme}-large-live-preview-edit"
    done
  }

  capture_form_factor "phone" "1080x2400" "420"
  capture_form_factor "tablet" "2560x1600" "320"

  "$ADB" -s "$EMU_SERIAL" shell wm size reset >/dev/null 2>&1 || true
  "$ADB" -s "$EMU_SERIAL" shell wm density reset >/dev/null 2>&1 || true
  "$ADB" -s "$EMU_SERIAL" shell cmd uimode night no >/dev/null 2>&1 || true
  printf 'PASS [Gate 4]: 截图已输出至 %s/shots/\n' "$OUTPUT_DIR"
fi

# 输出汇总 JSON
python3 -B - "$OUTPUT_DIR" "$UNIT_SUMMARY" "$INSTRUMENTED_SUMMARY" "$RELEASE_APK" <<'PY'
import hashlib
import json
import os
import sys
from pathlib import Path

out_dir = Path(sys.argv[1])
unit_raw = sys.argv[2]
inst_raw = sys.argv[3]
release_apk = sys.argv[4]
shots_dir = out_dir / "shots"
shots = sorted(p.name for p in shots_dir.glob("*.png")) if shots_dir.is_dir() else []
apk_info = None
if release_apk and os.path.isfile(release_apk):
    data = Path(release_apk).read_bytes()
    apk_info = {
        "path": release_apk,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
    }
summary = {
    "unit": json.loads(unit_raw) if unit_raw else None,
    "instrumented": inst_raw or None,
    "releaseApk": apk_info,
    "shots": shots,
}
(out_dir / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
PY

printf '全部选定 Android 门禁通过，产物目录: %s\n' "$OUTPUT_DIR"
