// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Ten official dark/light theme presets and the native ANSI 16-color theme.

use crate::theme::{Palette, Rgb};
use std::borrow::Cow;

macro_rules! make_palette {
    (
        $slug:expr, $dark:expr, $ansi:expr;
        $doc:expr, $mantle:expr, $bar:expr, $node:expr, $nhead:expr, $nstr:expr,
        $cont:expr, $cstr:expr, $arow:expr, $foc:expr, $chip:expr;
        $ipri:expr, $isec:expr, $imut:expr, $acc:expr, $afill:expr, $aon:expr;
        $hd:expr, $lnk:expr, $mth:expr, $ic:expr;
        $skw:expr, $sfn:expr, $sst:expr, $snu:expr, $sty:expr, $sat:expr, $scm:expr;
        $err:expr, $edge:expr, $rule:expr, $afg:expr, $abg:expr, $dfg:expr, $dbg:expr
    ) => {
        Palette {
            slug: Cow::Borrowed($slug),
            dark: $dark,
            ansi: $ansi,
            doc_bg: Rgb::hex($doc),
            mantle_bg: Rgb::hex($mantle),
            bar_bg: Rgb::hex($bar),
            node_bg: Rgb::hex($node),
            node_header_bg: Rgb::hex($nhead),
            node_stroke: Rgb::hex($nstr),
            container_bg: Rgb::hex($cont),
            container_stroke: Rgb::hex($cstr),
            active_row_bg: Rgb::hex($arow),
            focus_bg: Rgb::hex($foc),
            code_chip_bg: Rgb::hex($chip),
            ink_primary: Rgb::hex($ipri),
            ink_secondary: Rgb::hex($isec),
            ink_muted: Rgb::hex($imut),
            accent: Rgb::hex($acc),
            accent_fill: Rgb::hex($afill),
            accent_on_fill: Rgb::hex($aon),
            heading_fg: Rgb::hex($hd),
            link_fg: Rgb::hex($lnk),
            math_fg: Rgb::hex($mth),
            inline_code_fg: Rgb::hex($ic),
            syn_kw: Rgb::hex($skw),
            syn_fn: Rgb::hex($sfn),
            syn_str: Rgb::hex($sst),
            syn_num: Rgb::hex($snu),
            syn_type: Rgb::hex($sty),
            syn_attr: Rgb::hex($sat),
            syn_comment: Rgb::hex($scm),
            err_fg: Rgb::hex($err),
            edge_fg: Rgb::hex($edge),
            rule_strong: Rgb::hex($rule),
            add_fg: Rgb::hex($afg),
            add_bg: Rgb::hex($abg),
            del_fg: Rgb::hex($dfg),
            del_bg: Rgb::hex($dbg),
        }
    };
}

pub const CATPPUCCIN_MOCHA: Palette = make_palette!(
    "catppuccin_mocha", true, false;
    0x1E1E2E, 0x181825, 0x141420, 0x252638, 0x2A2B3F, 0x45475A,
    0x1B1C2B, 0x36384C, 0x2A2B3D, 0x272838, 0x2C2D3D;
    0xCDD6F4, 0xBAC2DE, 0x9399B2, 0x89B4FA, 0x2756B3, 0xFFFFFF;
    0xCBA6F7, 0x89DCEB, 0xFAB387, 0xF5C2E7;
    0xCBA6F7, 0x89B4FA, 0xA6E3A1, 0xFAB387, 0xF9E2AF, 0x89DCEB, 0x9399B2;
    0xF38BA8, 0x7F849C, 0x45475A, 0xA6E3A1, 0x262C31, 0xF38BA8, 0x2E2332
);

pub const CATPPUCCIN_LATTE: Palette = make_palette!(
    "catppuccin_latte", false, false;
    0xEFF1F5, 0xE6E9EF, 0xDCE0E8, 0xE4E7EE, 0xDADEE8, 0xACB0BE,
    0xE8EBF1, 0xC5C9D4, 0xD5D9E2, 0xE6E8EE, 0xE2E4EA;
    0x4C4F69, 0x52556E, 0x555870, 0x1E66F5, 0x1E66F5, 0xFFFFFF;
    0x8839EF, 0x046999, 0xB84700, 0x8839EF;
    0x8839EF, 0x1E66F5, 0x2D7A1E, 0xB84700, 0x8F6200, 0x046999, 0x555870;
    0xB50D31, 0x7C7F93, 0xACB0BE, 0x2B721D, 0xD7E2DD, 0xB50D31, 0xE4D7E0
);

pub const TOKYONIGHT_NIGHT: Palette = make_palette!(
    "tokyonight_night", true, false;
    0x1A1B26, 0x16161E, 0x13131A, 0x222536, 0x282C40, 0x414868,
    0x181923, 0x313750, 0x24283B, 0x222430, 0x272937;
    0xC0CAF5, 0xA9B1D6, 0x8B93BA, 0x7AA2F7, 0x2E58B8, 0xFFFFFF;
    0xBB9AF7, 0x7DCFFF, 0xE0AF68, 0x7DCFFF;
    0xBB9AF7, 0x7AA2F7, 0x9ECE6A, 0xE0AF68, 0x2AC3DE, 0x7DCFFF, 0x8B93BA;
    0xF7768E, 0x737AA2, 0x414868, 0x9ECE6A, 0x242826, 0xF7768E, 0x2D2029
);

pub const TOKYONIGHT_DAY: Palette = make_palette!(
    "tokyonight_day", false, false;
    0xE1E2E7, 0xD8DAE3, 0xCFD1DB, 0xD4D7E2, 0xC9CDDC, 0x969EC2,
    0xDADCE5, 0xB3B9D2, 0xC8CCDC, 0xD7D9DF, 0xD1D3DA;
    0x1F2A48, 0x344166, 0x424E72, 0x1B5EC9, 0x1B5EC9, 0xFFFFFF;
    0x6E33C4, 0x005C7D, 0x7A5213, 0x6E33C4;
    0x6E33C4, 0x1B5EC9, 0x3A5E1B, 0x7A5213, 0x00637A, 0x005C7D, 0x424E72;
    0xAD1843, 0x5E6789, 0x969EC2, 0x345817, 0xCBD0D2, 0xAD1843, 0xDBCAD7
);

pub const GRUVBOX_DARK_MEDIUM: Palette = make_palette!(
    "gruvbox_dark_medium", true, false;
    0x282828, 0x1D2021, 0x191B1C, 0x32302F, 0x3C3836, 0x665C54,
    0x232424, 0x504945, 0x32302F, 0x32312F, 0x383633;
    0xEBDBB2, 0xD5C4A1, 0xBDAE93, 0x83A598, 0x3B6E71, 0xFBF1C7;
    0xFABD2F, 0x83A598, 0xFE8019, 0xD3869B;
    0xFB4934, 0xB8BB26, 0x8EC07C, 0xFE8019, 0xFABD2F, 0x83A598, 0xBDAE93;
    0xFB4934, 0x928374, 0x665C54, 0xB8BB26, 0x2E3122, 0xFB4934, 0x352423
);

pub const GRUVBOX_LIGHT_MEDIUM: Palette = make_palette!(
    "gruvbox_light_medium", false, false;
    0xFBF1C7, 0xEFE4BE, 0xE8DAB2, 0xEFE2B7, 0xE5D6A7, 0xA89984,
    0xF5EBC2, 0xC9BA98, 0xE2D3A8, 0xF1E7BF, 0xECE2BA;
    0x3C3836, 0x504945, 0x524A45, 0x076678, 0x076678, 0xFBF1C7;
    0x9A3404, 0x076678, 0x7D5108, 0x8F3F71;
    0x9D0006, 0x635F0B, 0x38694B, 0x7D5108, 0x8E5805, 0x076678, 0x524A45;
    0x9D0006, 0x7C6F64, 0xA89984, 0x585509, 0xE3D9AC, 0x9D0006, 0xE9D2AF
);

pub const KANAGAWA_WAVE: Palette = make_palette!(
    "kanagawa_wave", true, false;
    0x1F1F28, 0x16161D, 0x13131A, 0x2A2A37, 0x343445, 0x54546D,
    0x1B1B23, 0x3D3D50, 0x282B3C, 0x28282F, 0x2E2E34;
    0xDCD7BA, 0xC8C093, 0x9E9B93, 0x7E9CD8, 0x2D4F67, 0xDCD7BA;
    0x7FB4CA, 0x7E9CD8, 0xE6C384, 0xD27E99;
    0x957FB8, 0x7E9CD8, 0x98BB6C, 0xE6C384, 0x7FB4CA, 0x7AA89F, 0x9E9B93;
    0xFF7A7E, 0x727169, 0x54546D, 0x98BB6C, 0x222526, 0xFF7A7E, 0x2B1C22
);

pub const KANAGAWA_LOTUS: Palette = make_palette!(
    "kanagawa_lotus", false, false;
    0xF2ECBC, 0xE8E1B4, 0xE0D9AC, 0xE5DEA9, 0xDAD29E, 0xA09C82,
    0xEDE6B8, 0xC2BC98, 0xDAD3A4, 0xE9E3B7, 0xE3DDB4;
    0x393856, 0x484864, 0x4E4D63, 0x3D598A, 0x3D598A, 0xF9F6DF;
    0x583F7A, 0x2D5C75, 0x8C4B00, 0x7A3252;
    0x583F7A, 0x3D598A, 0x48612B, 0x8C4B00, 0x325D73, 0x2D5C75, 0x4E4D63;
    0xA32435, 0x716E61, 0xA09C82, 0x445C28, 0xDAD7A9, 0xA32435, 0xE5D3AB
);

pub const ROSE_PINE: Palette = make_palette!(
    "rose_pine", true, false;
    0x191724, 0x1F1D2E, 0x151320, 0x26233A, 0x302D48, 0x524F67,
    0x1C1A29, 0x3E3B52, 0x2A273F, 0x23212E, 0x292735;
    0xE0DEF4, 0xC5C2DF, 0x9B97B8, 0xC4A7E7, 0x31748F, 0xF5F4FC;
    0xEBBCBA, 0x9CCFD8, 0xF6C177, 0xEBBCBA;
    0xC4A7E7, 0x9CCFD8, 0xF6C177, 0xF6C177, 0x9CCFD8, 0xEBBCBA, 0x9B97B8;
    0xEB6F92, 0x6E6A86, 0x524F67, 0x9CCFD8, 0x2B2F3F, 0xEB6F92, 0x332538
);

pub const ROSE_PINE_DAWN: Palette = make_palette!(
    "rose_pine_dawn", false, false;
    0xFAF4ED, 0xF2E9E1, 0xEBE1D8, 0xEDE4DC, 0xE4DAD1, 0x9893A5,
    0xF5EEE7, 0xC7C1C8, 0xE4DBD3, 0xF1EBE6, 0xECE6E1;
    0x464261, 0x575279, 0x5C577A, 0x286983, 0x286983, 0xFFFAF3;
    0x94465B, 0x286983, 0x915908, 0x94465B;
    0x6E548A, 0x286983, 0x2A6B60, 0x915908, 0x286983, 0x94465B, 0x5C577A;
    0x9E425B, 0x797593, 0x9893A5, 0x21606B, 0xE2E0DA, 0x9E425B, 0xECDCD7
);

pub const ANSI_THEME: Palette = Palette {
    slug: Cow::Borrowed("ansi"),
    ansi: true,
    ..CATPPUCCIN_MOCHA
};

pub const BUILTIN_PRESETS: [&Palette; 10] = [
    &CATPPUCCIN_MOCHA,
    &CATPPUCCIN_LATTE,
    &TOKYONIGHT_NIGHT,
    &TOKYONIGHT_DAY,
    &GRUVBOX_DARK_MEDIUM,
    &GRUVBOX_LIGHT_MEDIUM,
    &KANAGAWA_WAVE,
    &KANAGAWA_LOTUS,
    &ROSE_PINE,
    &ROSE_PINE_DAWN,
];

pub const THEME_FAMILIES: [(&str, &str, &str, &str); 5] = [
    (
        "catppuccin",
        "Catppuccin",
        "catppuccin_mocha",
        "catppuccin_latte",
    ),
    (
        "tokyonight",
        "Tokyo Night",
        "tokyonight_night",
        "tokyonight_day",
    ),
    (
        "gruvbox",
        "Gruvbox",
        "gruvbox_dark_medium",
        "gruvbox_light_medium",
    ),
    ("kanagawa", "Kanagawa", "kanagawa_wave", "kanagawa_lotus"),
    ("rosepine", "Rosé Pine", "rose_pine", "rose_pine_dawn"),
];

pub fn preset_by_slug(slug: &str) -> Option<Palette> {
    let normalized = slug.trim().to_ascii_lowercase().replace('-', "_");
    if normalized == "ansi" {
        return Some(ANSI_THEME.clone());
    }
    BUILTIN_PRESETS
        .iter()
        .find(|p| p.slug == normalized.as_str())
        .map(|p| (*p).clone())
}
