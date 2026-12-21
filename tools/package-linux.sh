#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
set -euo pipefail

smoke_installed_single_file() (
  set -euo pipefail
  cd "$XDG_RUNTIME_DIR"
  printf '# Cold start\n' > note.md
  printf '# Hot handoff\n' > handoff.md
  printf '# Desktop launch\n' > desktop.md

  find_window() {
    local pattern="$1" window
    if ! window="$(timeout 15s xdotool search --sync --onlyvisible --name "$pattern")" ||
       [[ ! "$window" =~ ^[0-9]+$ ]]; then
      printf 'Expected one visible window matching %s, got %q\n' "$pattern" "$window" >&2
      return 1
    fi
    printf '%s\n' "$window"
  }

  local primary_pid="" initial_window hot_window desktop_window
  touch cli.log hot.log desktop.log
  trap 'if [[ -n "$primary_pid" ]]; then kill "$primary_pid" 2>/dev/null || true; fi; cat cli.log hot.log desktop.log' EXIT

  /usr/bin/hortus-gtk note.md >cli.log 2>&1 &
  primary_pid=$!
  initial_window="$(find_window '^note\.md$')"
  kill -0 "$primary_pid"
  printf 'Cold CLI opened note.md in window %s\n' "$initial_window"

  timeout 15s /usr/bin/hortus-gtk --open note.md --open handoff.md >hot.log 2>&1
  hot_window="$(find_window '^handoff\.md$')"
  test "$(find_window '^note\.md$')" = "$initial_window"
  kill -0 "$primary_pid"
  printf 'Hot CLI kept note.md in window %s and opened handoff.md in window %s\n' "$initial_window" "$hot_window"

  kill "$primary_pid"
  wait "$primary_pid" || test "$?" -eq 143
  primary_pid=""
  timeout 15s gio launch /usr/share/applications/io.github.groundgrounder.Hortus.desktop "$PWD/desktop.md" >desktop.log 2>&1
  desktop_window="$(find_window '^desktop\.md$')"
  primary_pid="$(gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.GetConnectionUnixProcessID io.github.groundgrounder.Hortus |
    sed -n 's/^(uint32 \([0-9][0-9]*\),)$/\1/p')"
  test -n "$primary_pid"
  kill -0 "$primary_pid"
  printf 'Desktop launch opened desktop.md in window %s\n' "$desktop_window"
  if grep -En '(Gtk|Gdk|GLib|Adwaita|Pango|Vte)[^:]*-(WARNING|CRITICAL)|panicked at' cli.log hot.log desktop.log; then
    exit 1
  fi
)

smoke_installed_folder_vault() (
  set -euo pipefail
  local demo_vault="$1"
  local gui_bin="${HORTUS_SMOKE_GUI_BIN:-/usr/bin/hortus-gtk}"
  if [[ ! -x "$gui_bin" ]]; then
    printf 'Expected executable GUI binary at %s\n' "$gui_bin" >&2
    return 1
  fi
  cd "$XDG_RUNTIME_DIR"
  touch cold.log restore.log

  local active_pid=""
  trap 'if [[ -n "$active_pid" ]]; then kill "$active_pid" 2>/dev/null || true; fi; cat cold.log restore.log' EXIT

  x11_window_helper() {
    python3 -B - "$@" <<'PY'
import ctypes
import ctypes.util
import os
import sys
import time
from pathlib import Path

mode = sys.argv[1]
lib_candidates = []
found = ctypes.util.find_library("X11")
if found:
    lib_candidates.append(found)
lib_candidates.extend([
    "libX11.so.6",
    "/usr/lib/x86_64-linux-gnu/libX11.so.6",
    "/usr/lib64/libX11.so.6",
    "/usr/lib/libX11.so.6",
])
lib_candidates.extend(str(p) for p in sorted(Path("/nix/store").glob("*-lib[xX]11-*/lib/libX11.so.6")))

x11 = None
last_err = None
for cand in lib_candidates:
    try:
        x11 = ctypes.cdll.LoadLibrary(cand)
        break
    except OSError as exc:
        last_err = exc
if x11 is None:
    raise SystemExit(f"failed to load libX11.so.6: {last_err}")

x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
x11.XDefaultRootWindow.restype = ctypes.c_ulong
x11.XQueryTree.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)),
    ctypes.POINTER(ctypes.c_uint),
]
x11.XQueryTree.restype = ctypes.c_int
x11.XFree.argtypes = [ctypes.c_void_p]
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XFlush.argtypes = [ctypes.c_void_p]

class XWindowAttributes(ctypes.Structure):
    _fields_ = [
        ("x", ctypes.c_int),
        ("y", ctypes.c_int),
        ("width", ctypes.c_int),
        ("height", ctypes.c_int),
        ("border_width", ctypes.c_int),
        ("depth", ctypes.c_int),
        ("visual", ctypes.c_void_p),
        ("root", ctypes.c_ulong),
        ("c_class", ctypes.c_int),
        ("bit_gravity", ctypes.c_int),
        ("win_gravity", ctypes.c_int),
        ("backing_store", ctypes.c_int),
        ("backing_planes", ctypes.c_ulong),
        ("backing_pixel", ctypes.c_ulong),
        ("save_under", ctypes.c_int),
        ("colormap", ctypes.c_ulong),
        ("map_installed", ctypes.c_int),
        ("map_state", ctypes.c_int),
        ("all_event_masks", ctypes.c_long),
        ("your_event_mask", ctypes.c_long),
        ("do_not_propagate_mask", ctypes.c_long),
        ("override_redirect", ctypes.c_int),
        ("screen", ctypes.c_void_p),
    ]

x11.XGetWindowAttributes.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.POINTER(XWindowAttributes),
]
x11.XGetWindowAttributes.restype = ctypes.c_int

class XClientMessageData(ctypes.Union):
    _fields_ = [("l", ctypes.c_long * 5)]

class XClientMessageEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("data", XClientMessageData),
    ]

x11.XSendEvent.argtypes = [
    ctypes.c_void_p,
    ctypes.c_ulong,
    ctypes.c_int,
    ctypes.c_long,
    ctypes.POINTER(XClientMessageEvent),
]
x11.XSendEvent.restype = ctypes.c_int

dpy = x11.XOpenDisplay(os.environ["DISPLAY"].encode("utf-8"))
if not dpy:
    raise SystemExit("XOpenDisplay failed")
root = x11.XDefaultRootWindow(dpy)

try:
    if mode == "wait":
        pid = int(sys.argv[2])
        timeout_s = float(sys.argv[3])
        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                raise SystemExit(f"process {pid} exited before mapping a window")
            root_ret = ctypes.c_ulong()
            parent_ret = ctypes.c_ulong()
            children = ctypes.POINTER(ctypes.c_ulong)()
            nchildren = ctypes.c_uint()
            if x11.XQueryTree(dpy, root, ctypes.byref(root_ret), ctypes.byref(parent_ret), ctypes.byref(children), ctypes.byref(nchildren)):
                try:
                    best = None
                    for i in range(nchildren.value):
                        win = children[i]
                        attrs = XWindowAttributes()
                        if x11.XGetWindowAttributes(dpy, win, ctypes.byref(attrs)):
                            if attrs.map_state == 2 and attrs.width >= 300 and attrs.height >= 200:
                                area = attrs.width * attrs.height
                                if best is None or area > best[1]:
                                    best = (win, area)
                    if best is not None:
                        print(best[0])
                        raise SystemExit(0)
                finally:
                    if children:
                        x11.XFree(children)
            time.sleep(0.05)
        raise SystemExit(f"timed out after {timeout_s}s waiting for mapped X11 window")
    elif mode == "close":
        win_id = int(sys.argv[2])
        wm_protocols = x11.XInternAtom(dpy, b"WM_PROTOCOLS", 0)
        wm_delete = x11.XInternAtom(dpy, b"WM_DELETE_WINDOW", 0)
        ev = XClientMessageEvent()
        ev.type = 33  # ClientMessage
        ev.window = win_id
        ev.message_type = wm_protocols
        ev.format = 32
        ev.data.l[0] = wm_delete
        ev.data.l[1] = 0
        x11.XSendEvent(dpy, win_id, 0, 0, ctypes.byref(ev))
        x11.XFlush(dpy)
    else:
        raise SystemExit(f"unknown mode: {mode}")
finally:
    x11.XCloseDisplay(dpy)
PY
  }

  local session_file="${HORTUS_CACHE_DIR}/session.toml"
  local target_note="Markdown field guide.md"
  if [[ ! -f "${demo_vault}/${target_note}" ]]; then
    target_note="Start here.md"
  fi

  # 1. Cold start with --vault and --open
  "$gui_bin" --vault "$demo_vault" --open "$target_note" --width 1280 --height 820 >cold.log 2>&1 &
  active_pid=$!
  local win1
  win1="$(x11_window_helper wait "$active_pid" 15)"
  printf 'Cold folder launch mapped window %s\n' "$win1"

  local waited=0
  while (( waited < 100 )); do
    if [[ -s "$session_file" ]] && grep -Fq "$demo_vault" "$session_file" && grep -Fq "$target_note" "$session_file"; then
      break
    fi
    sleep 0.1
    waited=$((waited + 1))
  done
  if [[ ! -s "$session_file" ]] || ! grep -Fq "$demo_vault" "$session_file" || ! grep -Fq "$target_note" "$session_file"; then
    printf 'session.toml was not populated with expected vault/note:\n' >&2
    cat "$session_file" >&2 || true
    return 1
  fi
  printf 'Verified session.toml populated (%s)\n' "$session_file"

  x11_window_helper close "$win1"
  if ! timeout 10s bash -c "while kill -0 '$active_pid' 2>/dev/null; do sleep 0.05; done"; then
    printf 'Cold folder window did not exit cleanly after WM_DELETE_WINDOW\n' >&2
    return 1
  fi
  wait "$active_pid"
  active_pid=""

  if ! grep -Fq "$demo_vault" "$session_file" || ! grep -Fq "$target_note" "$session_file"; then
    printf 'session.toml lost vault/note after clean close:\n' >&2
    cat "$session_file" >&2 || true
    return 1
  fi

  # 2. Second no-arg cold start must restore vault and tab cleanly
  "$gui_bin" >restore.log 2>&1 &
  active_pid=$!
  local win2
  win2="$(x11_window_helper wait "$active_pid" 15)"
  printf 'Second no-arg cold start mapped restored window %s\n' "$win2"

  local gdbus_bin=""
  if command -v gdbus >/dev/null 2>&1; then
    gdbus_bin="$(command -v gdbus)"
  else
    gdbus_bin="$(compgen -G '/nix/store/*-glib-*-bin/bin/gdbus' | head -n 1 || true)"
  fi
  if [[ -n "$gdbus_bin" ]]; then
    local restored_tab=0
    local tries=0
    while (( tries < 80 )); do
      local desc
      desc="$("$gdbus_bin" call --session --dest io.github.groundgrounder.Hortus \
        --object-path /io/github/groundgrounder/Hortus/window/1 \
        --method org.gtk.Actions.Describe close-tab 2>/dev/null || true)"
      if [[ "$desc" == *"((true,"* ]]; then
        restored_tab=1
        break
      fi
      sleep 0.1
      tries=$((tries + 1))
    done
    if [[ "$restored_tab" != "1" ]]; then
      printf 'Restored window did not report an open tab via DBus close-tab action\n' >&2
      return 1
    fi
    printf 'Verified restored window has active open tab via DBus\n'
  else
    sleep 1.5
  fi

  x11_window_helper close "$win2"
  if ! timeout 10s bash -c "while kill -0 '$active_pid' 2>/dev/null; do sleep 0.05; done"; then
    printf 'Restored folder window did not exit cleanly after WM_DELETE_WINDOW\n' >&2
    return 1
  fi
  wait "$active_pid"
  active_pid=""

  if ! grep -Fq "$demo_vault" "$session_file" || ! grep -Fq "$target_note" "$session_file"; then
    printf 'session.toml lost vault/note after restored session exit:\n' >&2
    cat "$session_file" >&2 || true
    return 1
  fi

  if grep -En '(Gtk|Gdk|GLib|Adwaita|Pango|Vte)[^:]*-(WARNING|CRITICAL)|panicked at' cold.log restore.log; then
    return 1
  fi
  printf 'Folder vault cold-start and restore smoke passed\n'
)

if [[ "$#" -eq 1 && "$1" == --smoke-single-file-inner ]]; then
  smoke_installed_single_file
  exit
fi

if [[ "$#" -eq 2 && "$1" == --smoke-folder-vault-inner ]]; then
  smoke_installed_folder_vault "$2"
  exit
fi

if [[ "$#" -eq 1 && "$1" == --smoke-folder-vault ]]; then
  script_path="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  smoke_dir="$(mktemp -d)"
  trap 'rm -rf -- "$smoke_dir"' EXIT
  export XDG_CONFIG_HOME="$smoke_dir/config" XDG_CACHE_HOME="$smoke_dir/cache"
  export XDG_DATA_HOME="$smoke_dir/data" XDG_STATE_HOME="$smoke_dir/state" XDG_RUNTIME_DIR="$smoke_dir/run"
  mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS HORTUS_ALLOW_REAL_DISPLAY
  export HORTUS_CONFIG_DIR="$XDG_CONFIG_HOME/hortus" HORTUS_CACHE_DIR="$XDG_CACHE_HOME/hortus"
  export HORTUS_DATA_DIR="$XDG_DATA_HOME/hortus"
  export GDK_BACKEND=x11 GSK_RENDERER=cairo GSETTINGS_BACKEND=memory GTK_A11Y=none GTK_USE_PORTAL=0 NO_AT_BRIDGE=1 GIO_USE_VFS=local
  if [[ -z "${HORTUS_KATEX_FONTS_DIR:-}" && -d "${repo_root}/apps/macos/Resources/Fonts/KaTeX" ]]; then
    export HORTUS_KATEX_FONTS_DIR="${repo_root}/apps/macos/Resources/Fonts/KaTeX"
  fi
  demo_copy="$smoke_dir/demo-vault"
  if [[ -d "${repo_root}/fixtures/demo-vault" ]]; then
    cp -a "${repo_root}/fixtures/demo-vault" "$demo_copy"
  else
    mkdir -p "$demo_copy"
    printf '# Start here\n\nCold start folder vault smoke fixture.\n' > "${demo_copy}/Start here.md"
  fi
  xvfb_help="$(xvfb-run --help 2>&1 || true)"
  if [[ "$xvfb_help" == *"--auto-display"* ]]; then
    xvfb_args=(-d -w 0 -s '-screen 0 1440x1000x24 -nolisten tcp')
  else
    xvfb_args=(-a -s '-screen 0 1440x1000x24 -nolisten tcp')
  fi
  xvfb-run "${xvfb_args[@]}" dbus-run-session -- bash "$script_path" --smoke-folder-vault-inner "$demo_copy"
  exit
fi

if [[ "$#" -eq 1 && "$1" == --smoke-single-file ]]; then
  script_path="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
  smoke_dir="$(mktemp -d)"
  trap 'rm -rf -- "$smoke_dir"' EXIT
  export XDG_CONFIG_HOME="$smoke_dir/config" XDG_CACHE_HOME="$smoke_dir/cache"
  export XDG_DATA_HOME="$smoke_dir/data" XDG_STATE_HOME="$smoke_dir/state" XDG_RUNTIME_DIR="$smoke_dir/run"
  mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS HORTUS_ALLOW_REAL_DISPLAY
  export HORTUS_CONFIG_DIR="$XDG_CONFIG_HOME/hortus" HORTUS_CACHE_DIR="$XDG_CACHE_HOME/hortus"
  export HORTUS_DATA_DIR="$XDG_DATA_HOME/hortus"
  export GDK_BACKEND=x11 GSK_RENDERER=cairo GSETTINGS_BACKEND=memory GTK_A11Y=none GTK_USE_PORTAL=0
  xvfb-run -a -s '-screen 0 1440x1000x24 -nolisten tcp' dbus-run-session -- bash "$script_path" --smoke-single-file-inner
  exit
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

DEFAULT_VERSION="$(python3 -B -c 'import pathlib, tomllib; print(tomllib.loads(pathlib.Path("apps/linux/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"])')"
VERSION="$DEFAULT_VERSION"
ARCH="x86_64-linux"
DIST_DIR="${ROOT}/build/linux/dist"
mkdir -p "$DIST_DIR"

usage() {
  cat <<'EOF'
Usage: tools/package-linux.sh [--version X.Y.Z] [--nix] [--tarball] [--deb] [--rpm] [--all]
       tools/package-linux.sh --smoke-single-file
       tools/package-linux.sh --smoke-folder-vault
EOF
}

if [[ "$#" -eq 0 ]]; then
  usage >&2
  exit 2
fi

DO_NIX=0
DO_TARBALL=0
DO_DEB=0
DO_RPM=0

while [[ "$#" -gt 0 ]]; do
  arg="$1"
  case "$arg" in
    --version)
      if [[ "$#" -lt 2 ]]; then
        echo "Missing value for --version" >&2
        usage >&2
        exit 2
      fi
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${arg#--version=}"
      shift
      ;;
    --nix) DO_NIX=1; shift ;;
    --tarball) DO_TARBALL=1; shift ;;
    --deb) DO_DEB=1; shift ;;
    --rpm) DO_RPM=1; shift ;;
    --all) DO_NIX=1; DO_TARBALL=1; DO_DEB=1; DO_RPM=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ -z "$VERSION" ]]; then
  echo "ERROR: resolved package version is empty" >&2
  exit 2
fi

if [[ "$DO_NIX" == "0" && "$DO_TARBALL" == "0" && "$DO_DEB" == "0" && "$DO_RPM" == "0" ]]; then
  usage >&2
  exit 2
fi

BINS_READY=0
ensure_release_bins() {
  if [[ "$BINS_READY" == "1" ]]; then
    return 0
  fi
  # Always run production build (--no-default-features) so automation flags cannot leak into packages.
  bash "${ROOT}/tools/build-linux.sh"
  BINS_READY=1
}

run_nix() {
  nix build .#hortus-cli -o "${ROOT}/build/linux/result-cli"
  nix build .#hortus-linux -o "${ROOT}/build/linux/result-linux"
  echo "Nix outputs ready:"
  echo "  ${ROOT}/build/linux/result-cli"
  echo "  ${ROOT}/build/linux/result-linux"
}

run_tarball() {
  python3 "${ROOT}/tools/linux-third-party-notices.py" --check
  ensure_release_bins

  local gui_stage="${ROOT}/build/linux/stage-gui/hortus-linux-${VERSION}-${ARCH}"
  local cli_stage="${ROOT}/build/linux/stage-cli/hortus-cli-${VERSION}-${ARCH}"
  rm -rf "${ROOT}/build/linux/stage-gui" "${ROOT}/build/linux/stage-cli"

  mkdir -p \
    "${gui_stage}/bin" \
    "${gui_stage}/share/applications" \
    "${gui_stage}/share/metainfo" \
    "${gui_stage}/share/icons/hicolor/scalable/apps" \
    "${gui_stage}/share/licenses/hortus-linux" \
    "${gui_stage}/share/hortus/fonts/KaTeX"
  cp -f "${ROOT}/build/linux/bin/hortus-gtk" "${gui_stage}/bin/hortus-gtk"
  cp -f "${ROOT}/build/linux/bin/hortus" "${gui_stage}/bin/hortus"
  chmod 755 "${gui_stage}/bin/hortus-gtk" "${gui_stage}/bin/hortus"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.desktop" \
    "${gui_stage}/share/applications/io.github.groundgrounder.Hortus.desktop"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.metainfo.xml" \
    "${gui_stage}/share/metainfo/io.github.groundgrounder.Hortus.metainfo.xml"
  cp -f "${ROOT}/apps/linux/data/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg" \
    "${gui_stage}/share/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg"
  cp -f "${ROOT}/LICENSE" "${gui_stage}/share/licenses/hortus-linux/LICENSE"
  cp -f "${ROOT}/apps/linux/data/THIRD_PARTY_NOTICES.txt" \
    "${gui_stage}/share/licenses/hortus-linux/THIRD_PARTY_NOTICES.txt"
  cp -f "${ROOT}/apps/macos/Resources/Fonts/KaTeX/"KaTeX_*.ttf \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/OFL.txt" \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt" \
    "${gui_stage}/share/hortus/fonts/KaTeX/"

  local gui_tgz="${DIST_DIR}/hortus-linux-${VERSION}-${ARCH}.tar.gz"
  tar -C "${ROOT}/build/linux/stage-gui" -czf "$gui_tgz" "hortus-linux-${VERSION}-${ARCH}"

  mkdir -p "${cli_stage}/bin" "${cli_stage}/share/licenses/hortus-cli"
  cp -f "${ROOT}/build/linux/bin/hortus" "${cli_stage}/bin/hortus"
  chmod 755 "${cli_stage}/bin/hortus"
  cp -f "${ROOT}/LICENSE" "${cli_stage}/share/licenses/hortus-cli/LICENSE"

  local cli_tgz="${DIST_DIR}/hortus-cli-${VERSION}-${ARCH}.tar.gz"
  tar -C "${ROOT}/build/linux/stage-cli" -czf "$cli_tgz" "hortus-cli-${VERSION}-${ARCH}"

  echo "Tarballs written:"
  echo "  ${gui_tgz}"
  echo "  ${cli_tgz}"
}

run_deb() {
  python3 "${ROOT}/tools/linux-third-party-notices.py" --check
  ensure_release_bins

  local out_deb="${DIST_DIR}/hortus-linux_${VERSION}_amd64.deb"
  if command -v cargo-deb >/dev/null 2>&1 && [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
    local deb_args=(--no-build --offline -o "$out_deb")
    if [[ "$VERSION" != "$DEFAULT_VERSION" ]]; then
      deb_args+=(--deb-version "$VERSION")
    fi
    (
      cd "${ROOT}/apps/linux"
      cargo deb "${deb_args[@]}"
    )
    echo "Debian package written (cargo-deb): ${out_deb}"
    return 0
  fi

  local stage="${ROOT}/build/linux/stage-deb"
  rm -rf "$stage"
  mkdir -p \
    "${stage}/DEBIAN" \
    "${stage}/usr/bin" \
    "${stage}/usr/share/applications" \
    "${stage}/usr/share/metainfo" \
    "${stage}/usr/share/icons/hicolor/scalable/apps" \
    "${stage}/usr/share/licenses/hortus-linux" \
    "${stage}/usr/share/hortus/fonts/KaTeX"

  cp -f "${ROOT}/build/linux/bin/hortus-gtk" "${stage}/usr/bin/hortus-gtk"
  cp -f "${ROOT}/build/linux/bin/hortus" "${stage}/usr/bin/hortus"
  chmod 755 "${stage}/usr/bin/hortus-gtk" "${stage}/usr/bin/hortus"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.desktop" \
    "${stage}/usr/share/applications/io.github.groundgrounder.Hortus.desktop"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.metainfo.xml" \
    "${stage}/usr/share/metainfo/io.github.groundgrounder.Hortus.metainfo.xml"
  cp -f "${ROOT}/apps/linux/data/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg" \
    "${stage}/usr/share/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg"
  cp -f "${ROOT}/LICENSE" "${stage}/usr/share/licenses/hortus-linux/LICENSE"
  cp -f "${ROOT}/apps/linux/data/THIRD_PARTY_NOTICES.txt" \
    "${stage}/usr/share/licenses/hortus-linux/THIRD_PARTY_NOTICES.txt"
  cp -f "${ROOT}/apps/macos/Resources/Fonts/KaTeX/"KaTeX_*.ttf \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/OFL.txt" \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt" \
    "${stage}/usr/share/hortus/fonts/KaTeX/"

  local installed_kib
  installed_kib="$(du -sk "${stage}/usr" | awk '{print $1}')"
  cat > "${stage}/DEBIAN/control" <<EOF
Package: hortus-linux
Version: ${VERSION}
Section: editors
Priority: optional
Architecture: amd64
Maintainer: groundgrounder
Installed-Size: ${installed_kib}
Depends: libgtk-4-1 (>= 4.16), libadwaita-1-0 (>= 1.6), libvte-2.91-gtk4-0 (>= 0.76), librsvg2-common, webp-pixbuf-loader, gsettings-desktop-schemas, adwaita-icon-theme, hicolor-icon-theme
Description: Native GTK4 and libadwaita Markdown reader and editor
 Hortus Linux GUI with local Mermaid diagrams, math rendering, terminal, and Agent change review.
EOF

  if command -v dpkg-deb >/dev/null 2>&1; then
    dpkg-deb --root-owner-group --build "$stage" "$out_deb"
    dpkg-deb -I "$out_deb" >/dev/null
    dpkg-deb -c "$out_deb" >/dev/null
    echo "Debian package written (host dpkg-deb): ${out_deb}"
    return 0
  fi

  local rt=""
  if command -v podman >/dev/null 2>&1; then rt="podman"
  elif command -v docker >/dev/null 2>&1; then rt="docker"
  fi
  if [[ -n "$rt" ]] && "$rt" image exists "docker.m.daocloud.io/library/debian:stable" >/dev/null 2>&1; then
    "$rt" run --rm --network=none \
      -v "${stage}:/work/stage:ro" \
      -v "${DIST_DIR}:/work/dist" \
      docker.m.daocloud.io/library/debian:stable \
      bash -c "dpkg-deb --root-owner-group --build /work/stage /work/dist/hortus-linux_${VERSION}_amd64.deb && dpkg-deb -I /work/dist/hortus-linux_${VERSION}_amd64.deb && dpkg-deb -c /work/dist/hortus-linux_${VERSION}_amd64.deb"
    echo "Debian package written (offline container dpkg-deb): ${out_deb}"
    return 0
  fi

  echo "ERROR: no cargo-deb, host dpkg-deb, or cached debian:stable container available" >&2
  return 1
}

run_rpm() {
  python3 "${ROOT}/tools/linux-third-party-notices.py" --check
  ensure_release_bins

  local out_rpm="${DIST_DIR}/hortus-linux-${VERSION}-1.x86_64.rpm"
  if command -v cargo-generate-rpm >/dev/null 2>&1 && [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
    if [[ "$VERSION" != "$DEFAULT_VERSION" ]]; then
      echo "ERROR: --version (${VERSION}) does not match apps/linux/Cargo.toml (${DEFAULT_VERSION}) for cargo-generate-rpm backend" >&2
      return 1
    fi
    (
      cd "${ROOT}/apps/linux"
      cargo generate-rpm -o "$out_rpm"
    )
    if [[ ! -s "$out_rpm" ]]; then
      echo "ERROR: cargo-generate-rpm did not produce ${out_rpm}" >&2
      return 1
    fi
    echo "RPM package written (cargo-generate-rpm): ${out_rpm}"
    return 0
  fi

  local rpm_top="${ROOT}/build/linux/stage-rpm"
  rm -rf "$rpm_top"
  mkdir -p "${rpm_top}"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
  cat > "${rpm_top}/SPECS/hortus-linux.spec" <<EOF
%global debug_package %{nil}
%define _build_id_links none

Name:           hortus-linux
Version:        ${VERSION}
Release:        1
Summary:        Native GTK4 and libadwaita Markdown reader and editor
License:        AGPL-3.0-only
URL:            https://github.com/groundgrounder/Hortus
BuildArch:      x86_64
Requires:       gtk4 >= 4.16, libadwaita >= 1.6, vte291-gtk4 >= 0.76, librsvg2, webp-pixbuf-loader, gsettings-desktop-schemas, adwaita-icon-theme, hicolor-icon-theme

%description
Hortus Linux GUI with local Mermaid diagrams, math rendering, terminal, and Agent change review.

%prep
# Prebuilt binaries and assets are staged directly in %{_sourcedir}.

%build
# Binaries are already compiled by tools/build-linux.sh.

%install
mkdir -p %{buildroot}/usr/bin %{buildroot}/usr/share/applications %{buildroot}/usr/share/metainfo %{buildroot}/usr/share/icons/hicolor/scalable/apps %{buildroot}/usr/share/licenses/hortus-linux %{buildroot}/usr/share/hortus/fonts/KaTeX
install -m 755 %{_sourcedir}/hortus-gtk %{buildroot}/usr/bin/hortus-gtk
install -m 755 %{_sourcedir}/hortus %{buildroot}/usr/bin/hortus
install -m 644 %{_sourcedir}/io.github.groundgrounder.Hortus.desktop %{buildroot}/usr/share/applications/io.github.groundgrounder.Hortus.desktop
install -m 644 %{_sourcedir}/io.github.groundgrounder.Hortus.metainfo.xml %{buildroot}/usr/share/metainfo/io.github.groundgrounder.Hortus.metainfo.xml
install -m 644 %{_sourcedir}/io.github.groundgrounder.Hortus.svg %{buildroot}/usr/share/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg
install -m 644 %{_sourcedir}/LICENSE %{buildroot}/usr/share/licenses/hortus-linux/LICENSE
install -m 644 %{_sourcedir}/THIRD_PARTY_NOTICES.txt %{buildroot}/usr/share/licenses/hortus-linux/THIRD_PARTY_NOTICES.txt
install -m 644 %{_sourcedir}/katex/* %{buildroot}/usr/share/hortus/fonts/KaTeX/

%files
/usr/bin/hortus-gtk
/usr/bin/hortus
/usr/share/applications/io.github.groundgrounder.Hortus.desktop
/usr/share/metainfo/io.github.groundgrounder.Hortus.metainfo.xml
/usr/share/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg
/usr/share/licenses/hortus-linux/LICENSE
/usr/share/licenses/hortus-linux/THIRD_PARTY_NOTICES.txt
/usr/share/hortus/fonts/KaTeX/*
EOF
  cp -f "${ROOT}/build/linux/bin/hortus-gtk" "${rpm_top}/SOURCES/hortus-gtk"
  cp -f "${ROOT}/build/linux/bin/hortus" "${rpm_top}/SOURCES/hortus"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.desktop" "${rpm_top}/SOURCES/"
  cp -f "${ROOT}/apps/linux/data/io.github.groundgrounder.Hortus.metainfo.xml" "${rpm_top}/SOURCES/"
  cp -f "${ROOT}/apps/linux/data/icons/hicolor/scalable/apps/io.github.groundgrounder.Hortus.svg" "${rpm_top}/SOURCES/"
  cp -f "${ROOT}/LICENSE" "${rpm_top}/SOURCES/LICENSE"
  cp -f "${ROOT}/apps/linux/data/THIRD_PARTY_NOTICES.txt" "${rpm_top}/SOURCES/THIRD_PARTY_NOTICES.txt"
  mkdir -p "${rpm_top}/SOURCES/katex"
  cp -f "${ROOT}/apps/macos/Resources/Fonts/KaTeX/"KaTeX_*.ttf \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/OFL.txt" \
    "${ROOT}/apps/macos/Resources/Fonts/KaTeX/FONT_NOTICE.txt" \
    "${rpm_top}/SOURCES/katex/"

  if command -v rpmbuild >/dev/null 2>&1; then
    rpmbuild --define "_topdir ${rpm_top}" -bb "${rpm_top}/SPECS/hortus-linux.spec"
    local built_rpm
    built_rpm="$(find "${rpm_top}/RPMS" -name '*.rpm' | head -n 1)"
    if [[ -z "$built_rpm" || ! -s "$built_rpm" ]]; then
      echo "ERROR: host rpmbuild did not produce an RPM artifact" >&2
      return 1
    fi
    cp -f "$built_rpm" "$out_rpm"
    echo "RPM package written (host rpmbuild): ${out_rpm}"
    return 0
  fi

  local rt=""
  if command -v podman >/dev/null 2>&1; then rt="podman"
  elif command -v docker >/dev/null 2>&1; then rt="docker"
  fi
  if [[ -n "$rt" ]] && "$rt" image exists "registry.fedoraproject.org/fedora:latest" >/dev/null 2>&1; then
    if "$rt" run --rm --network=none registry.fedoraproject.org/fedora:latest bash -c 'command -v rpmbuild >/dev/null 2>&1'; then
      "$rt" run --rm --network=none \
        -v "${rpm_top}:/work/rpm" \
        -v "${DIST_DIR}:/work/dist" \
        registry.fedoraproject.org/fedora:latest \
        bash -c "rpmbuild --define '_topdir /work/rpm' -bb /work/rpm/SPECS/hortus-linux.spec && cp -f /work/rpm/RPMS/x86_64/*.rpm /work/dist/hortus-linux-${VERSION}-1.x86_64.rpm"
      if [[ ! -s "$out_rpm" ]]; then
        echo "ERROR: container rpmbuild did not produce ${out_rpm}" >&2
        return 1
      fi
      echo "RPM package written (offline container rpmbuild): ${out_rpm}"
      return 0
    fi
    echo "ERROR: offline RPM packaging requires cargo-generate-rpm or rpmbuild (not installed in cached fedora:latest without network)" >&2
    return 1
  fi

  echo "ERROR: no cargo-generate-rpm, host rpmbuild, or cached fedora:latest container available" >&2
  return 1
}

if [[ "$DO_NIX" == "1" ]]; then run_nix; fi
if [[ "$DO_TARBALL" == "1" ]]; then run_tarball; fi
if [[ "$DO_DEB" == "1" ]]; then run_deb; fi
if [[ "$DO_RPM" == "1" ]]; then run_rpm; fi
