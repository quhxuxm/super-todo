use dioxus::prelude::*;

use crate::api::{self, SqliteLocation};
use crate::components::settings_draft::SettingsDrafts;
use crate::focus_selector_if_desktop;
use crate::i18n::t;

/// Settings dialog for the folder that holds `super-todo.db`. Saving a new
/// folder only takes effect after restarting the app.
#[component]
pub fn StorageModal(
    location: SqliteLocation,
    busy: bool,
    error: Option<String>,
    mut drafts: Signal<SettingsDrafts>,
    on_relaunch: EventHandler<()>,
    on_edit: EventHandler<()>,
) -> Element {
    let mut picking = use_signal(|| false);
    let mut local_error = use_signal(|| None::<String>);

    use_effect(move || focus_selector_if_desktop("#storage-dir"));

    let draft = drafts().storage_dir;
    let message = local_error().or(error);
    let busy = busy || picking();
    let default_dir = location.default_dir.clone();

    rsx! {
        div { class: "settings-tab-content storage-modal",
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

            div {
                class: "storage-form",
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
                                let mut next = drafts();
                                next.storage_dir = event.value();
                                drafts.set(next);
                                local_error.set(None);
                                on_edit.call(());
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
                                        Ok(Some(selected)) => {
                                            let mut next = drafts();
                                            next.storage_dir = selected;
                                            drafts.set(next);
                                            on_edit.call(());
                                        }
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
                        onclick: {
                            let default_dir = default_dir.clone();
                            move |_| {
                                let mut next = drafts();
                                next.storage_dir = default_dir.clone();
                                drafts.set(next);
                                local_error.set(None);
                                on_edit.call(());
                            }
                        },
                        {t("storage.use_default")}
                    }
                }
            }
        }
    }
}
