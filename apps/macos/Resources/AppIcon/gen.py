# SPDX-License-Identifier: AGPL-3.0-only
# Hortus 图标（方案 E 叶页）：平面版、macOS 26/27 Liquid Glass Icon Composer 资源与可选预览导出
# 默认运行仅更新仓内受控资源且幂等：python3 -B apps/macos/Resources/AppIcon/gen.py
# 需要生成预览图时请显式传入目录：python3 -B apps/macos/Resources/AppIcon/gen.py --preview-dir /tmp/hortus-icon-preview
import argparse
import json
import pathlib
import shutil
import subprocess

OUT = pathlib.Path(__file__).parent
ICON_BUNDLE = OUT / "Hortus.icon"
ASSETS_DIR = ICON_BUNDLE / "Assets"
LAYERS_DIR = OUT / "layers"

# 品牌核心色域：森林绿底板 + 奶白叶片 + 鼠尾草叶脉（平面版与 Liquid Glass 分层同源）
FOREST_TOP, FOREST_BOTTOM, CREAM = "#2F5D46", "#1E3F30", "#F3EFE3"
FLAT_MIDRIB, FLAT_VEIN = "#7FA88A", "#9DB9A3"
GLASS_MIDRIB, GLASS_VEIN = "#4B785B", "#649074"

LEAF = "M300 724 C300 480 480 300 724 300 C724 544 544 724 300 724 Z"
# Icon Composer 1024×1024 画布即完整图标形状；前景放大 1.28 以对齐 Apple 一方图标视觉占比
GLASS_SCALE = 1.28
FULL = f'transform="translate(512 512) scale({GLASS_SCALE}) translate(-512 -512)"'

MIDRIB_STROKE = 15
VEIN_STROKE = 18
VEIN_ROWS = (446, 520, 594)
VEIN_RIGHT_MARGIN = 30.0
VEIN_LEFT_OFFSET = 4.0  # >= (VEIN_STROKE/2 - MIDRIB_STROKE/2) * sqrt(2)，避免副脉左端突出主脉

ICTOOL = pathlib.Path(
    "/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool"
)
RENDITIONS = ("Default", "Dark", "ClearLight", "ClearDark", "TintedLight", "TintedDark")


def _leaf_right_bezier(t: float) -> tuple[float, float]:
    """叶片右缘三次贝塞尔曲线：从 (724, 300) 经 (724, 544) 与 (544, 724) 到 (300, 724)。"""
    u = 1.0 - t
    x = u**3 * 724.0 + 3.0 * u**2 * t * 724.0 + 3.0 * u * t**2 * 544.0 + t**3 * 300.0
    y = u**3 * 300.0 + 3.0 * u**2 * t * 544.0 + 3.0 * u * t**2 * 724.0 + t**3 * 724.0
    return x, y


def leaf_right_x(target_y: float) -> float:
    lo, hi = 0.0, 1.0
    for _ in range(60):
        mid = (lo + hi) * 0.5
        if _leaf_right_bezier(mid)[1] < target_y:
            lo = mid
        else:
            hi = mid
    return _leaf_right_bezier((lo + hi) * 0.5)[0]


def svg(body: str, size: int = 1024) -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" '
        f'viewBox="0 0 {size} {size}">{body}</svg>\n'
    )


def line(x1: float, y1: float, x2: float, y2: float, width: float, color: str) -> str:
    return (
        f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" '
        f'stroke="{color}" stroke-width="{width}" stroke-linecap="round"/>'
    )


def gradient(prefix: str) -> str:
    return (
        f'<linearGradient id="{prefix}g" x1="0" y1="0" x2="0" y2="1">'
        f'<stop offset="0" stop-color="{FOREST_TOP}"/>'
        f'<stop offset="1" stop-color="{FOREST_BOTTOM}"/></linearGradient>'
    )


def leaf_path() -> str:
    return f'<path d="{LEAF}" fill="{CREAM}"/>'


def veins_markup(midrib_color: str, vein_color: str) -> str:
    # 先画三条水平文本行副脉，再叠绘主脉，使主脉形成干脆连贯的脊线且右缘自然圆角留白
    rows = []
    for y in VEIN_ROWS:
        x_mid = 1024.0 - y
        x_right = leaf_right_x(float(y))
        x1 = x_mid + VEIN_LEFT_OFFSET
        x2 = x_right - VEIN_RIGHT_MARGIN - (VEIN_STROKE * 0.5)
        rows.append(line(x1, y, x2, y, VEIN_STROKE, vein_color))
    midrib = line(342.0, 682.0, 664.0, 360.0, MIDRIB_STROKE, midrib_color)
    return "".join(rows) + midrib


def flat_body(prefix: str) -> str:
    return (
        f'<defs>{gradient(prefix)}</defs>'
        f'<rect x="100" y="100" width="824" height="824" rx="185" fill="url(#{prefix}g)"/>'
        f"{leaf_path()}{veins_markup(FLAT_MIDRIB, FLAT_VEIN)}"
    )


def icon_document() -> dict:
    return {
        "fill": {
            "linear-gradient": [
                "extended-srgb:0.20784,0.40784,0.30980,1.00000",
                "extended-srgb:0.10588,0.23137,0.17255,1.00000",
            ],
            "orientation": {
                "start": {"x": 0.5, "y": 0.0},
                "stop": {"x": 0.5, "y": 1.0},
            },
        },
        "fill-specializations": [
            {
                "appearance": "dark",
                "value": "system-dark",
            }
        ],
        "groups": [
            {
                "name": "Veins",
                "lighting": "combined",
                "shadow": {
                    "kind": "neutral",
                    "opacity": 0.18,
                },
                "specular": True,
                "translucency": {
                    "enabled": True,
                    "value": 0.08,
                },
                "layers": [
                    {
                        "name": "3-veins",
                        "image-name": "3-veins.svg",
                        "glass": False,
                        "fill-specializations": [
                            {
                                "appearance": "dark",
                                "value": {
                                    "solid": "extended-srgb:0.86667,0.93333,0.88627,1.00000"
                                },
                            }
                        ],
                        "position": {
                            "scale": 1,
                            "translation-in-points": [0, 0],
                        },
                    }
                ],
            },
            {
                "name": "Leaf",
                "lighting": "individual",
                "shadow": {
                    "kind": "layer-color",
                    "opacity": 0.55,
                },
                "specular": True,
                "translucency": {
                    "enabled": True,
                    "value": 0.24,
                },
                "layers": [
                    {
                        "name": "2-leaf",
                        "image-name": "2-leaf.svg",
                        "glass": True,
                        "fill": {
                            "linear-gradient": [
                                "extended-srgb:0.97647,0.96078,0.91765,1.00000",
                                "extended-srgb:0.91765,0.89412,0.83137,1.00000",
                            ],
                            "orientation": {
                                "start": {"x": 0.5, "y": 0.0},
                                "stop": {"x": 0.5, "y": 1.0},
                            },
                        },
                        "fill-specializations": [
                            {
                                "appearance": "dark",
                                "value": {
                                    "linear-gradient": [
                                        "extended-srgb:0.32157,0.64706,0.47059,1.00000",
                                        "extended-srgb:0.18039,0.44706,0.31373,1.00000",
                                    ],
                                    "orientation": {
                                        "start": {"x": 0.5, "y": 0.0},
                                        "stop": {"x": 0.5, "y": 1.0},
                                    },
                                },
                            }
                        ],
                        "position": {
                            "scale": 1,
                            "translation-in-points": [0, 0],
                        },
                    }
                ],
            },
        ],
        "supported-platforms": {
            "squares": [
                "macOS",
            ]
        },
    }


def write_preview(preview_dir: pathlib.Path, export_renditions: bool) -> None:
    preview_dir.mkdir(parents=True, exist_ok=True)
    parts = [
        '<rect width="1200" height="600" fill="#ECECEC"/>',
        '<rect y="600" width="1200" height="600" fill="#1F1F1F"/>',
    ]
    for half, y0 in (("L", 0), ("D", 600)):
        x = 30
        for index, size in enumerate((400, 200, 128, 64, 32, 16)):
            parts.append(
                f'<svg x="{x}" y="{y0 + 300 - size / 2}" width="{size}" height="{size}" '
                f'viewBox="0 0 1024 1024">{flat_body(half + str(index))}</svg>'
            )
            x += size + 50
    (preview_dir / "preview.svg").write_text(svg("".join(parts), 1200), encoding="utf-8")

    if export_renditions and ICTOOL.is_file():
        rendition_dir = preview_dir / "macos27"
        rendition_dir.mkdir(parents=True, exist_ok=True)
        for rendition in RENDITIONS:
            subprocess.run(
                [
                    str(ICTOOL),
                    str(ICON_BUNDLE),
                    "--export-image",
                    "--output-file",
                    str(rendition_dir / f"Hortus-{rendition}.png"),
                    "--platform",
                    "macOS",
                    "--rendition",
                    rendition,
                    "--width",
                    "256",
                    "--height",
                    "256",
                    "--scale",
                    "2",
                    "--design-generation",
                    "27",
                ],
                check=True,
                stdout=subprocess.DEVNULL,
            )


def generate(preview_dir: pathlib.Path | None, export_renditions: bool) -> None:
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    LAYERS_DIR.mkdir(parents=True, exist_ok=True)

    # 清理旧版前景不透明底图，底板由 Hortus.icon 顶层原生渐变与 system-dark 承担
    for stale in (ASSETS_DIR / "1-background.svg", LAYERS_DIR / "1-background.svg"):
        if stale.exists():
            stale.unlink()

    leaf_svg = svg(f"<g {FULL}>{leaf_path()}</g>")
    veins_svg = svg(f"<g {FULL}>{veins_markup(GLASS_MIDRIB, GLASS_VEIN)}</g>")
    check_svg = svg(
        f'<defs>{gradient("c")}</defs>'
        f'<rect width="1024" height="1024" fill="url(#cg)"/>'
        f"<g {FULL}>{leaf_path()}{veins_markup(GLASS_MIDRIB, GLASS_VEIN)}</g>"
    )

    (OUT / "hortus-icon.svg").write_text(svg(flat_body("f")), encoding="utf-8")
    (ASSETS_DIR / "2-leaf.svg").write_text(leaf_svg, encoding="utf-8")
    (ASSETS_DIR / "3-veins.svg").write_text(veins_svg, encoding="utf-8")
    (LAYERS_DIR / "2-leaf.svg").write_text(leaf_svg, encoding="utf-8")
    (LAYERS_DIR / "3-veins.svg").write_text(veins_svg, encoding="utf-8")
    (LAYERS_DIR / "check.svg").write_text(check_svg, encoding="utf-8")
    (ICON_BUNDLE / "icon.json").write_text(
        json.dumps(icon_document(), indent=2) + "\n", encoding="utf-8"
    )

    if preview_dir is not None:
        write_preview(preview_dir, export_renditions)


def main() -> None:
    parser = argparse.ArgumentParser(description="生成 Hortus macOS 应用图标资源")
    parser.add_argument(
        "--preview-dir",
        type=pathlib.Path,
        default=None,
        help="可选预览导出目录（默认不在仓库内生成预览文件）",
    )
    parser.add_argument(
        "--export-renditions",
        action="store_true",
        help="配合 --preview-dir 使用本机 ictool 导出 macOS 27 六态 PNG",
    )
    args = parser.parse_args()
    generate(args.preview_dir, args.export_renditions)
    print("ok")


if __name__ == "__main__":
    main()
