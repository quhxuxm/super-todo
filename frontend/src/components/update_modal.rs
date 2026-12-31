use dioxus::prelude::*;

use crate::api::{DownloadProgress, UpdateInfo};
use crate::components::icons::Icon;
use crate::i18n::{t, t_args};

#[component]
pub fn UpdateModal(
    current_version: String,
    info: Option<UpdateInfo>,
    busy: bool,
    installed: bool,
    checked: bool,
    progress: DownloadProgress,
    error: Option<String>,
    updates_dir: Option<String>,
    saved_path: Option<String>,
    on_check: EventHandler<()>,
    on_install: EventHandler<()>,
    on_relaunch: EventHandler<()>,
    on_open_storage: EventHandler<()>,
) -> Element {

    let percent = match progress.total {
        Some(total) if total > 0 => {
            ((progress.downloaded as f64 / total as f64) * 100.0).min(100.0) as u32
        }
        _ => 0,
    };
    let progress_text = if let Some(total) = progress.total {
        format!(
            "{} / {}",
            human_bytes(progress.downloaded),
            human_bytes(total as usize)
        )
    } else {
        human_bytes(progress.downloaded)
    };
    let controls_busy = busy;

    rsx! {
        div { class: "settings-tab-content update-modal",
                p { class: "update-intro",
                    {t("update.intro")}
                }
                p { class: "update-current-version",
                    {t_args("update.current_version", &[current_version.as_str()])}
                }

                if let Some(dir) = updates_dir.as_ref() {
                    div {
                        class: "update-location",
                        div { class: "update-location-head",
                            label { class: "field-label", {t("update.location.unified")} }
                            span { class: "update-location-hint",
                                {t("update.location.hint")}
                            }
                        }
                        code { class: "storage-path-value", "{dir}" }
                        div { class: "update-location-actions",
                            button {
                                r#type: "button",
                                class: "btn-secondary btn-small",
                                disabled: controls_busy,
                                onclick: move |_| on_open_storage.call(()),
                                {t("update.location.open")}
                            }
                        }
                    }
                }

                if let Some(message) = error.as_ref() {
                    p { class: "update-error", role: "alert", "{message}" }
                }

                if installed {
                    div { class: "update-state",
                        div { class: "update-version",
                            Icon { name: "check", size: 18 }
                            span { {t("update.installed")} }
                        }
                        p { class: "update-notes",
                            {t("update.installed_hint")}
                        }
                        if let Some(path) = saved_path.as_ref() {
                            p { class: "update-saved-path",
                                {t_args("update.download_dir.saved_to", &[path.as_str()])}
                            }
                        }
                    }
                } else if let Some(release) = info.as_ref() {
                    div { class: "update-state",
                        div { class: "update-version",
                            span { class: "update-version-new", "v{release.version}" }
                        }
                        if let Some(date) = release.date.as_ref() {
                            p { class: "update-date", "{date}" }
                        }
                        if let Some(body) = release.body.as_ref().filter(|body| !body.trim().is_empty()) {
                            div { class: "update-release-notes",
                                div { class: "update-release-notes-title", {t("update.release_notes")} }
                                div { class: "update-notes",
                                    for (is_item, text) in parse_release_notes(body) {
                                        if is_item {
                                            div { class: "update-notes-item",
                                                span { class: "update-notes-bullet", "•" }
                                                span { "{text}" }
                                            }
                                        } else {
                                            div { class: "update-notes-line", "{text}" }
                                        }
                                    }
                                }
                            }
                        }
                        if busy {
                            div { class: "update-progress",
                                div { class: "update-progress-bar",
                                    div {
                                        class: "update-progress-fill",
                                        style: "width: {percent}%;",
                                        role: "progressbar",
                                        aria_valuenow: "{percent}",
                                        aria_valuemin: "0",
                                        aria_valuemax: "100",
                                    }
                                }
                                span { class: "update-progress-text", "{progress_text}" }
                            }
                        }
                    }
                } else if checked {
                    div { class: "update-state update-state-empty",
                        Icon { name: "check", size: 18 }
                        span { {t("update.up_to_date")} }
                    }
                }

                div { class: "update-actions",
                    if installed {
                        button {
                            r#type: "button",
                            class: "btn-primary",
                            disabled: controls_busy,
                            onclick: move |_| on_relaunch.call(()),
                            {t("update.restart_now")}
                        }
                    } else if let Some(release) = info.as_ref() {
                        button {
                            r#type: "button",
                            class: "btn-primary",
                            disabled: controls_busy,
                            onclick: move |_| on_install.call(()),
                            if busy {
                                {t("update.installing")}
                            } else {
                                {t_args("update.install_version", &[release.version.as_str()])}
                            }
                        }
                    } else {
                        button {
                            r#type: "button",
                            class: "btn-primary",
                            disabled: controls_busy,
                            onclick: move |_| on_check.call(()),
                            if busy {
                                {t("update.checking")}
                            } else {
                                {t("update.check_again")}
                            }
                        }
                    }
                }
        }
    }
}

fn parse_release_notes(body: &str) -> Vec<(bool, String)> {
    body.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let bullet = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "));
            let text = match bullet {
                Some(item) => item.trim().to_string(),
                None => trimmed.trim_start_matches('#').trim().to_string(),
            };
            Some((bullet.is_some(), text))
        })
        .collect()
}

fn human_bytes(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}
