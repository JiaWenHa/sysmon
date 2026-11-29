//! Internationalization: pick the UI language from the system locale.
//!
//! `tr(zh, en)` returns the Chinese string when the locale starts with `zh`
//! (e.g. `zh_CN`, `zh_TW`), and the English string otherwise. The language is
//! detected once at startup from `LANG` / `LC_ALL` / `LC_MESSAGES`.

use std::sync::atomic::{AtomicU8, Ordering};

pub const ZH: u8 = 0;
pub const EN: u8 = 1;

static LANG: AtomicU8 = AtomicU8::new(ZH);

/// Detect the locale once at startup.
pub fn init() {
    let lang = std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .or_else(|_| std::env::var("LC_MESSAGES"))
        .unwrap_or_default();
    let is_zh = lang.to_ascii_lowercase().starts_with("zh");
    LANG.store(if is_zh { ZH } else { EN }, Ordering::Relaxed);
}

/// Return the localized string: `zh` for Chinese locales, `en` otherwise.
#[inline]
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if LANG.load(Ordering::Relaxed) == ZH {
        zh
    } else {
        en
    }
}

/// Whether the current locale is English (non-Chinese).
#[inline]
pub fn is_en() -> bool {
    LANG.load(Ordering::Relaxed) == EN
}

/// Format a canonical `M月D日` day key for display: English → `M/D`.
#[inline]
pub fn fmt_day(day: &str) -> String {
    if is_en() {
        day.replace('月', "/").replace('日', "")
    } else {
        day.to_string()
    }
}

/// Format with a localized template. `format!` requires a string literal, so a
/// macro is needed to pick the template at runtime:
/// `trf!("{} 条", "{} entries", n)`.
macro_rules! trf {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() {
            format!($en $(, $arg)*)
        } else {
            format!($zh $(, $arg)*)
        }
    };
}
