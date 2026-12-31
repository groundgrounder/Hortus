#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
if ! command -v cargo >/dev/null 2>&1; then
  export PATH="$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
fi
python3 -B tools/test-math-checks.py
./tools/build-macos.sh
python3 -B tools/check-public-tree.py --app build/Hortus.app
export HORTUS_TEST_BACKGROUND=1
# 直接启动签名后的可执行文件，覆盖 Swift Testing 宿主不会进入的应用启动和布局周期。
python3 -B - <<'PYSMOKE'
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time

executable = Path("build/Hortus.app/Contents/MacOS/Hortus").resolve(strict=True)
reports = Path.home() / "Library/Logs/DiagnosticReports"
failure = re.compile(r"NSException|uncaught exception|layoutSubtreeIfNeeded|Update Constraints|"
                     r"unable to simultaneously satisfy constraints|NSDisplayCycle|300 (?:passes|iterations)",
                     re.IGNORECASE)


def smoke(mode):
    with tempfile.TemporaryDirectory(prefix="hortus-cold-") as temporary:
        root = Path(temporary)
        vault = root / "vault"
        vault.mkdir()
        note = vault / "index.md"
        note.write_text("# Hortus\\n\\n## Outline\\n", encoding="utf-8")
        arguments = {"empty": ["--empty"], "vault": [f"--vault={vault}", "--note=index.md"],
                     "standalone": [str(note)]}[mode]
        env = dict(os.environ, HORTUS_TEST_BACKGROUND="1", HORTUS_INSPECT_FOREGROUND="0",
                   HORTUS_CONFIG_DIR=str(root / "config"), HORTUS_CACHE_DIR=str(root / "cache"),
                   HORTUS_DATA_DIR=str(root / "data"))
        before = set(reports.glob("Hortus[-_]*.ips"))
        log = root / "stderr"
        cpu = []
        start = time.monotonic()
        with log.open("wb") as stream:
            process = subprocess.Popen([executable, *arguments], env=env, stderr=stream)
            try:
                while time.monotonic() - start < 10:
                    try:
                        process.wait(timeout=0.5)
                    except subprocess.TimeoutExpired:
                        sample = subprocess.run(["ps", "-p", str(process.pid), "-o", "%cpu="],
                                                capture_output=True, text=True, check=False)
                        if sample.returncode == 0 and sample.stdout.strip():
                            cpu.append(float(sample.stdout.strip()))
                        if failure.search(log.read_text(errors="replace")):
                            break
                    else:
                        break
            finally:
                alive = process.poll() is None
                elapsed = time.monotonic() - start
                if alive:
                    process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                    raise SystemExit(f"{mode}: SIGTERM timed out")
        stderr = log.read_text(errors="replace")
        crashes = set(reports.glob("Hortus[-_]*.ips")) - before
        print(f"Cold launch {mode}: pid={process.pid} {elapsed:.2f}s exit={process.returncode} "
              f"last CPU %={cpu[-6:]} new ips={len(crashes)}", flush=True)
        if (not alive or elapsed < 10 or process.returncode not in (-signal.SIGTERM, 0)
                or crashes or failure.search(stderr) or len(cpu) < 3 or min(cpu[-6:]) >= 95):
            raise SystemExit(f"{mode}: cold launch failed {crashes}\\n{stderr[-4096:]}")


for scenario in ("empty", "vault", "standalone"):
    smoke(scenario)
PYSMOKE
# Build test-mocks into an isolated target dir and restore pure Release bindings on exit.
generated_backup="$(mktemp -d "${TMPDIR:-/tmp}/hortus-generated-release.XXXXXX")"
cp -R apps/apple/Generated "$generated_backup/Generated"
restore_generated() {
  rm -rf apps/apple/Generated
  cp -R "$generated_backup/Generated" apps/apple/Generated
  rm -rf "$generated_backup"
}
trap restore_generated EXIT
rm -f "$PWD/target/test-mocks/release/libhortus_ffi.dylib" "$PWD/target/test-mocks/release/deps/libhortus_ffi.dylib"
MACOSX_DEPLOYMENT_TARGET=26.0 CARGO_PROFILE_RELEASE_STRIP=none \
  CARGO_TARGET_DIR="$PWD/target/test-mocks" cargo build --release -p hortus-ffi --features test-mocks
MACOSX_DEPLOYMENT_TARGET=26.0 CARGO_PROFILE_RELEASE_STRIP=none \
  CARGO_TARGET_DIR="$PWD/target/test-mocks-bindgen" cargo run --release -p hortus-ffi --features bindgen,test-mocks --bin hortus-bindgen -- generate \
    --library "$PWD/target/test-mocks/release/libhortus_ffi.dylib" --language swift \
    --config crates/hortus-ffi/uniffi.toml --out-dir apps/apple/Generated/bindings
cp apps/apple/Generated/bindings/HortusCore.swift apps/apple/Generated/HortusCore/
cp apps/apple/Generated/bindings/HortusFFI.h apps/apple/Generated/HortusFFI/
cp apps/apple/Generated/bindings/HortusFFI.modulemap apps/apple/Generated/HortusFFI/module.modulemap
test_cmd=(
  swift test --package-path apps/macos -Xswiftc -warnings-as-errors
  -Xlinker "$PWD/target/test-mocks/release/libhortus_ffi.a"
  -Xlinker -framework -Xlinker CoreFoundation -Xlinker -framework -Xlinker CoreServices
  -Xlinker -framework -Xlinker Security -Xlinker -liconv --no-parallel
)
# 始终通过 PTY 实时逐行刷出 swiftpm-testing 日志，同时校验真实完成汇总行，防止无头宿主退出码 0 提前静默截断测试。
python3 -B - "${test_cmd[@]}" <<'PY'
import os
import pty
import re
import sys

chunks = []


def read_master(fd):
    data = os.read(fd, 4096)
    if data:
        chunks.append(data)
    return data


status = pty.spawn(sys.argv[1:], read_master)
code = os.waitstatus_to_exitcode(status) if os.WIFEXITED(status) else 128 + os.WTERMSIG(status)
if code != 0:
    sys.exit(code)

text = b"".join(chunks).decode("utf-8", errors="replace")
plain = re.sub(r"\x1b\[[0-9;?]*[ -/]*[@-~]", "", text)
if not re.search(r"Test run with \d+ tests? in \d+ suites? passed", plain):
    sys.stderr.write("ERROR: swift test exited 0 without a completed Swift Testing summary line\n")
    sys.exit(1)
PY
