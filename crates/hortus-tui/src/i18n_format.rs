// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Localized composite copy helpers re-exported through `crate::i18n`.

use crate::i18n::{Key, Lang, tr};
use hortus_agent::api::ApiError;

pub fn format_agent_role(_lang: Lang, model_short: &str) -> String {
    format!("Agent · {model_short}")
}

pub fn format_effort_indicator(lang: Lang, effort_label: &str) -> String {
    match lang {
        Lang::En => format!("{}: {effort_label}", tr(lang, Key::AgentEffortLabel)),
        Lang::Zh => format!("{}：{effort_label}", tr(lang, Key::AgentEffortLabel)),
    }
}

pub fn format_thought_header(lang: Lang, open: bool, effort_label: &str, secs: f32) -> String {
    let tri = if open { "▾" } else { "▸" };
    match lang {
        Lang::En => format!("{tri} Thinking · {effort_label} · {secs:.1}s"),
        Lang::Zh => format!("{tri} 思考 · {effort_label} · {secs:.1} 秒"),
    }
}

pub fn format_model_switched(lang: Lang, model_full: &str) -> String {
    match lang {
        Lang::En => format!("Switched model to {model_full}"),
        Lang::Zh => format!("模型已切换为 {model_full}"),
    }
}

pub fn format_effort_switched(lang: Lang, effort_label: &str) -> String {
    match lang {
        Lang::En => format!("Thinking effort set to {effort_label}"),
        Lang::Zh => format!("思考强度已设为「{effort_label}」"),
    }
}

pub fn format_perm_switched(lang: Lang, perm_label: &str) -> String {
    match lang {
        Lang::En => format!("Permission mode set to {perm_label}"),
        Lang::Zh => format!("权限已切换为「{perm_label}」"),
    }
}

pub fn format_models_ok(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En if count == 0 => "Connected · endpoint reachable".into(),
        Lang::Zh if count == 0 => "连接正常 · 接口可达".into(),
        Lang::En => format!("Connected · {count} models"),
        Lang::Zh => format!("连接正常 · {count} 个模型"),
    }
}

pub fn format_diagram_error(lang: Lang, err: &str) -> String {
    let low = err.to_ascii_lowercase();
    let detail = if low.contains("large") || low.contains("exceed") || low.contains("limit") {
        match lang {
            Lang::En => "Input is too large",
            Lang::Zh => "内容超出上限",
        }
    } else if low.contains("unsupported") {
        match lang {
            Lang::En => "Unsupported diagram type",
            Lang::Zh => "暂不支持该图表类型",
        }
    } else if low.contains("font") {
        match lang {
            Lang::En => "Unable to load diagram fonts",
            Lang::Zh => "无法加载图表字体",
        }
    } else if low.contains("empty") {
        match lang {
            Lang::En => "Diagram source is empty",
            Lang::Zh => "图表内容为空",
        }
    } else {
        match lang {
            Lang::En => "Check the diagram syntax",
            Lang::Zh => "请检查图表语法",
        }
    };
    let prefix = tr(lang, Key::DiagramErrorPrefix);
    match lang {
        Lang::En => format!("{prefix}: {detail}"),
        Lang::Zh => format!("{prefix}：{detail}"),
    }
}

pub fn format_math_error(lang: Lang, err: &str) -> String {
    let low = err.to_ascii_lowercase();
    let detail = if low.contains("large")
        || low.contains("limit")
        || low.contains("depth")
        || low.contains("nest")
        || low.contains("max")
    {
        match lang {
            Lang::En => "Expression exceeds complexity limit",
            Lang::Zh => "表达式超出复杂度上限",
        }
    } else if low.contains("font") {
        match lang {
            Lang::En => "Unable to load formula fonts",
            Lang::Zh => "无法加载公式字体",
        }
    } else if low.contains("empty") {
        match lang {
            Lang::En => "Formula source is empty",
            Lang::Zh => "公式内容为空",
        }
    } else {
        match lang {
            Lang::En => "Check the formula syntax",
            Lang::Zh => "请检查公式语法",
        }
    };
    let prefix = tr(lang, Key::MathErrorPrefix);
    match lang {
        Lang::En => format!("{prefix}: {detail}"),
        Lang::Zh => format!("{prefix}：{detail}"),
    }
}

pub fn format_vim_unknown_command(lang: Lang, cmd: &str) -> String {
    let prefix = tr(lang, Key::StatusVimUnknownCommand);
    match lang {
        Lang::En => format!("{prefix}: {cmd}"),
        Lang::Zh => format!("{prefix}：「{cmd}」"),
    }
}

pub fn format_jumped_heading(lang: Lang, title: &str) -> String {
    let prefix = tr(lang, Key::StatusJumpedHeading);
    match lang {
        Lang::En => format!("{prefix}: {title}"),
        Lang::Zh => format!("{prefix}：「{title}」"),
    }
}

pub fn format_restored_file(lang: Lang, id: &str) -> String {
    let prefix = tr(lang, Key::StatusRestoredFile);
    match lang {
        Lang::En => format!("{prefix}: {id}"),
        Lang::Zh => format!("{prefix}：「{id}」"),
    }
}

pub fn format_opened_folder(lang: Lang, name: &str) -> String {
    let prefix = tr(lang, Key::StatusOpenedFolder);
    match lang {
        Lang::En => format!("{prefix}: {name}"),
        Lang::Zh => format!("{prefix}：「{name}」"),
    }
}

pub fn format_created_note(lang: Lang, name: &str) -> String {
    let prefix = tr(lang, Key::StatusCreatedNote);
    match lang {
        Lang::En => format!("{prefix}: {name}"),
        Lang::Zh => format!("{prefix}：「{name}」"),
    }
}

pub fn format_created_folder(lang: Lang, name: &str) -> String {
    let prefix = tr(lang, Key::StatusCreatedFolder);
    match lang {
        Lang::En => format!("{prefix}: {name}"),
        Lang::Zh => format!("{prefix}：「{name}」"),
    }
}

pub fn format_renamed_entry(lang: Lang, name: &str) -> String {
    let prefix = tr(lang, Key::StatusRenamedEntry);
    match lang {
        Lang::En => format!("{prefix}: {name}"),
        Lang::Zh => format!("{prefix}：「{name}」"),
    }
}

pub fn format_theme_warning(lang: Lang, detail: &str) -> String {
    let prefix = tr(lang, Key::StatusThemeWarning);
    match lang {
        Lang::En => format!("{prefix}: {detail}"),
        Lang::Zh => format!("{prefix}：{detail}"),
    }
}

pub fn format_cli_effort_unsupported(lang: Lang, effort_label: &str) -> String {
    match lang {
        Lang::En => format!("CLI tool does not support effort {effort_label}"),
        Lang::Zh => format!("当前命令行工具不支持思考强度「{effort_label}」"),
    }
}

pub fn format_unknown_model(lang: Lang, query: &str) -> String {
    match lang {
        Lang::En => format!("Model not found: {query}"),
        Lang::Zh => format!("未找到模型：「{query}」"),
    }
}

pub fn localized_api_error(lang: Lang, err: ApiError) -> &'static str {
    match err {
        ApiError::AuthRequired => tr(lang, Key::AgentErrAuthRequired),
        ApiError::RateLimited => tr(lang, Key::AgentErrRateLimited),
        ApiError::NetworkError => tr(lang, Key::AgentErrNetwork),
        ApiError::Timeout => tr(lang, Key::AgentErrTimeout),
        ApiError::InvalidConfig => tr(lang, Key::AgentErrInvalidConfig),
        ApiError::ToolsUnsupported => tr(lang, Key::AgentErrToolsUnsupported),
        ApiError::ProtocolError => tr(lang, Key::AgentErrProtocol),
        ApiError::TurnBusy => tr(lang, Key::AgentErrTurnBusy),
        ApiError::ApprovalExpired => tr(lang, Key::AgentErrApprovalExpired),
        ApiError::Cancelled => tr(lang, Key::AgentTurnCancelled),
        ApiError::Closed => tr(lang, Key::AgentErrClosed),
        ApiError::StepLimit => tr(lang, Key::AgentErrStepLimit),
    }
}
