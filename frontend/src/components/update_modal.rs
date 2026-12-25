use dioxus::prelude::*;

use crate::api::{self, DownloadProgress, UpdateDownloadLocation, UpdateInfo};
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
    download_location: Option<UpdateDownloadLocation>,
    location_busy: bool,
    location_error: Option<String>,
    saved_path: Option<String>,
    on_check: EventHandler<()>,
    on_install: EventHandler<Option<String>>,
    on_save_location: EventHandler<Option<String>>,
    on_relaunch: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let mut dir = use_signal(|| {
        download_location
            .as_ref()
            .map(|location| location.dir.clone())
            .unwrap_or_default()
    });
    let mut picking = use_signal(|| false);
    let mut local_error = use_signal(|| None::<String>);
    let location_dir = download_location
        .as_ref()
        .map(|location| location.dir.clone())
        .unwrap_or_default();
    let default_dir = download_location
        .as_ref()
        .map(|location| location.default_dir.clone())
        .unwrap_or_default();
    use_effect(use_reactive!(|location_dir| {
        dir.set(location_dir);
    }));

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
    let draft = dir();
    let controls_busy = busy || location_busy || picking();
    let location_message = local_error().or(location_error);

    rsx! {
        div { class: "modal-overlay update-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| on_close.call(()) }
            div {
                class: "modal-card update-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: t("update.title"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {t("update.title")} }
                    button {
                        class: "icon-btn modal-close",
                        title: t("update.close"),
                        aria_label: t("update.close_aria"),
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "update-intro",
                    {t("update.intro")}
                }
                p { class: "update-current-version",
                    {t_args("update.current_version", &[current_version.as_str()])}
                }

                if download_location.is_some() {
                    form {
                        class: "update-location",
                        onsubmit: move |event| {
                            event.prevent_default();
                            if controls_busy {
                                return;
                            }
                            local_error.set(None);
                            on_save_location.call(dir_choice(dir()));
                        },
                        div { class: "update-location-head",
                            label { class: "field-label", r#for: "update-download-dir", {t("update.download_dir.label")} }
                            span { class: "update-location-hint",
                                {t_args("update.download_dir.default_hint", &[default_dir.as_str()])}
                            }
                        }
                        div { class: "storage-input-row",
                            input {
                                id: "update-download-dir",
                                class: "text-input",
                                r#type: "text",
                                autocomplete: "off",
                                spellcheck: "false",
                                placeholder: t("update.download_dir.placeholder"),
                                value: "{draft}",
                                disabled: controls_busy,
                                oninput: move |event| {
                                    dir.set(event.value());
                                    local_error.set(None);
                                },
                            }
                            button {
                                r#type: "button",
                                class: "btn-secondary btn-small",
                                disabled: controls_busy,
                                onclick: move |_| {
                                    if controls_busy {
                                        return;
                                    }
                                    picking.set(true);
                                    local_error.set(None);
                                    spawn(async move {
                                        match api::update_choose_download_directory().await {
                                            Ok(Some(selected)) => dir.set(selected),
                                            Ok(None) => {}
                                            Err(message) => local_error.set(Some(message)),
                                        }
                                        picking.set(false);
                                    });
                                },
                                {t("update.download_dir.choose")}
                            }
                        }
                        div { class: "update-location-actions",
                            button {
                                r#type: "button",
                                class: "btn-secondary btn-small",
                                disabled: controls_busy,
                                onclick: {
                                    let default_dir = default_dir.clone();
                                    move |_| {
                                        dir.set(default_dir.clone());
                                        local_error.set(None);
                                    }
                                },
                                {t("update.download_dir.use_default")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary btn-small",
                                disabled: controls_busy,
                                if location_busy {
                                    {t("update.download_dir.saving")}
                                } else {
                                    {t("update.download_dir.save")}
                                }
                            }
                        }
                    }
                }

                if let Some(message) = location_message.as_ref() {
                    p { class: "update-error update-location-error", role: "alert", "{message}" }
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
                            onclick: move |_| on_install.call(dir_choice(dir())),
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
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        disabled: busy,
                        onclick: move |_| on_close.call(()),
                        {t("update.close")}
                    }
                }
            }
        }
    }
}

fn dir_choice(dir: String) -> Option<String> {
    let dir = dir.trim().to_string();
    if dir.is_empty() {
        None
    } else {
        Some(dir)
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
