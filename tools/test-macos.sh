#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
python3 -B tools/test-math-checks.py
./tools/build-macos.sh
export HORTUS_TEST_BACKGROUND=1
test_cmd=(
  swift test --package-path apps/macos -Xswiftc -warnings-as-errors
  -Xlinker "$PWD/target/release/libhortus_ffi.a"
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
