use dioxus::prelude::*;

use crate::api::{self, SqliteLocation};
use crate::components::icons::Icon;
use crate::focus_selector_if_desktop;
use crate::i18n::t;

/// Settings dialog for the folder that holds `super-todo.db`. Saving a new
/// folder only takes effect after restarting the app.
#[component]
pub fn StorageModal(
    location: SqliteLocation,
    busy: bool,
    error: Option<String>,
    on_save: EventHandler<String>,
    on_relaunch: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let mut dir = use_signal(|| location.dir.clone());
    let mut picking = use_signal(|| false);
    let mut local_error = use_signal(|| None::<String>);

    let location_dir = location.dir.clone();
    use_effect(use_reactive!(|location_dir| {
        dir.set(location_dir);
    }));
    use_effect(move || focus_selector_if_desktop("#storage-dir"));

    let draft = dir();
    let message = local_error().or(error);
    let busy = busy || picking();
    let default_dir = location.default_dir.clone();

    rsx! {
        div { class: "modal-overlay storage-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }
            div {
                class: "modal-card storage-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: t("storage.title"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {t("storage.title")} }
                    button {
                        class: "icon-btn modal-close",
                        title: t("storage.close"),
                        aria_label: t("storage.close_aria"),
                        disabled: busy,
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "theme-intro", {t("storage.intro")} }

                if let Some(message) = message.as_ref() {
                    p { class: "update-error", role: "alert", "{message}" }
                }

                div { class: "storage-info",
                    div { class: "storage-path-block",
                        span { class: "field-label", {t("storage.current")} }
                        code { class: "storage-path-value", "{location.current_dir}" }
                    }
                    div { class: "storage-path-block",
                        span { class: "field-label", {t("storage.default")} }
                        code { class: "storage-path-value", "{location.default_dir}" }
                    }
                }

                form {
                    class: "storage-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        if busy {
                            return;
                        }
                        local_error.set(None);
                        on_save.call(dir().trim().to_string());
                    },
                    div { class: "field",
                        label { class: "field-label", r#for: "storage-dir", {t("storage.dir_label")} }
                        div { class: "storage-input-row",
                            input {
                                id: "storage-dir",
                                class: "text-input",
                                r#type: "text",
                                autocomplete: "off",
                                spellcheck: "false",
                                placeholder: t("storage.placeholder"),
                                value: "{draft}",
                                disabled: busy,
                                oninput: move |event| {
                                    dir.set(event.value());
                                    local_error.set(None);
                                },
                            }
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| {
                                    if busy {
                                        return;
                                    }
                                    picking.set(true);
                                    local_error.set(None);
                                    spawn(async move {
                                        match api::sqlite_choose_directory().await {
                                            Ok(Some(selected)) => dir.set(selected),
                                            Ok(None) => {}
                                            Err(message) => local_error.set(Some(message)),
                                        }
                                        picking.set(false);
                                    });
                                },
                                {t("storage.choose")}
                            }
                        }
                    }

                    if location.restart_required {
                        div { class: "storage-notice",
                            span { {t("storage.saved")} }
                            button {
                                r#type: "button",
                                class: "btn-primary btn-small",
                                disabled: busy,
                                onclick: move |_| on_relaunch.call(()),
                                {t("storage.restart_now")}
                            }
                        }
                    }

                    div { class: "storage-actions",
                        button {
                            r#type: "button",
                            class: "btn-secondary",
                            disabled: busy,
                            onclick: move |_| {
                                dir.set(default_dir.clone());
                                local_error.set(None);
                            },
                            {t("storage.use_default")}
                        }
                        div { class: "storage-actions-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| on_close.call(()),
                                {t("storage.close")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: busy,
                                if busy {
                                    {t("storage.saving")}
                                } else {
                                    {t("storage.save")}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
