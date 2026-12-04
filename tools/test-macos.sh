#!/bin/zsh
set -euo pipefail
cd "${0:A:h:h}"
python3 -B tools/test-math-checks.py
./tools/build-macos.sh
test_cmd=(
  swift test --package-path apps/macos -Xswiftc -warnings-as-errors
  -Xlinker "$PWD/target/release/libhortus_ffi.a"
  -Xlinker -framework -Xlinker CoreFoundation -Xlinker -framework -Xlinker CoreServices
  -Xlinker -framework -Xlinker Security -Xlinker -liconv --no-parallel
)
if [[ -t 1 ]]; then
  "${test_cmd[@]}"
else
  # 非 TTY 管道下 swiftpm-testing 按块缓冲 stdout，通过 PTY 实时逐行刷出日志并保留真实退出码。
  python3 -B -c 'import os, pty, sys; st = pty.spawn(sys.argv[1:]); sys.exit(os.waitstatus_to_exitcode(st) if os.WIFEXITED(st) else 128 + os.WTERMSIG(st))' "${test_cmd[@]}"
fi
