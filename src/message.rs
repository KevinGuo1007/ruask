//! ruask 自己的提示与报错：每条都有英文和简体中文两种写法。
//! 语言在解析参数之前确定（见 `main::message_language`），因此参数和配置错误也能按所选语言显示。

use std::sync::OnceLock;

use crate::query::Language;

static LANGUAGE: OnceLock<Language> = OnceLock::new();

pub fn set_language(language: Language) {
    let _ = LANGUAGE.set(language);
}

pub fn language() -> Language {
    LANGUAGE.get().copied().unwrap_or(Language::En)
}

/// `msg!("English {x}", "中文 {x}")`：按当前语言格式化其中一条。
macro_rules! msg {
    ($en:literal, $zh:literal $(, $arg:expr)* $(,)?) => {
        match $crate::message::language() {
            $crate::query::Language::En => format!($en $(, $arg)*),
            $crate::query::Language::Zh => format!($zh $(, $arg)*),
        }
    };
}
pub(crate) use msg;
