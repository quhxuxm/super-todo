//! Language flag for backend messages shown in the interface. The frontend
//! owns the choice and pushes it here through `set_ui_language`.

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_language_en(english: bool) {
    ENGLISH.store(english, Ordering::Relaxed);
}

pub fn language_is_en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Picks the English or Chinese wording for a backend message.
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if language_is_en() {
        en
    } else {
        zh
    }
}

/// Same as `tr` for already formatted messages.
pub fn tf(zh: String, en: String) -> String {
    if language_is_en() {
        en
    } else {
        zh
    }
}
