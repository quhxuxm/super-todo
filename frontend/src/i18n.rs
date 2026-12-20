//! Interface language: Chinese (default) or English. The choice is stored on
//! this device and shared with the backend so its messages match the UI.

use dioxus::prelude::*;
use wasm_bindgen::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Zh, Lang::En];

    pub fn id(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }

    /// The language's own name, never translated.
    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文",
            Lang::En => "English",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Lang::Zh => "简体中文界面",
            Lang::En => "English interface",
        }
    }

    pub fn from_stored(value: &str) -> Lang {
        if value == "en" {
            Lang::En
        } else {
            Lang::Zh
        }
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = __superTodoLang)]
    fn stored_lang() -> String;

    #[wasm_bindgen(js_name = __superTodoSetLang)]
    fn persist_lang(lang: &str);
}

pub static LANG: GlobalSignal<Lang> = Signal::global(|| Lang::from_stored(&stored_lang()));

pub fn current_lang() -> Lang {
    LANG()
}

pub fn is_en() -> bool {
    LANG() == Lang::En
}

/// Switches the interface language and remembers it on this device.
pub fn apply_lang(lang: Lang) {
    *LANG.write() = lang;
    persist_lang(lang.id());
}

/// Picks the string for the current interface language.
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    match LANG() {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// Short priority name shown in pickers and tooltips.
pub fn priority_label(priority: super_todo_core::Priority) -> &'static str {
    use super_todo_core::Priority;
    match priority {
        Priority::Low => tr("低", "Low"),
        Priority::Medium => tr("中", "Medium"),
        Priority::High => tr("高", "High"),
    }
}

/// Same as `tr` for already formatted strings.
pub fn tf(zh: String, en: String) -> String {
    match LANG() {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// Looks up a message from `crates/todo-core/locales/*.properties` in the
/// current interface language.
pub fn t(key: &'static str) -> &'static str {
    let lang = LANG();
    super_todo_core::set_language(lang.id());
    super_todo_core::t(key)
}

/// Same as `t` but substitutes `{0}`, `{1}`, ... with `args`.
pub fn t_args<S: AsRef<str>>(key: &'static str, args: &[S]) -> String {
    let lang = LANG();
    super_todo_core::set_language(lang.id());
    super_todo_core::t_args(key, args)
}
