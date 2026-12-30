use dioxus::prelude::*;

use crate::api::ProxySettings;
use crate::components::settings_draft::{ProxyDraft, SettingsDrafts};
use crate::focus_selector_if_desktop;
use crate::i18n::t;

pub fn parse_proxy_settings(draft: &ProxyDraft) -> Result<ProxySettings, String> {
    if draft.enabled && !matches!(draft.scheme.as_str(), "http" | "socks5") {
        return Err(t("proxy.error.invalid_scheme").to_string());
    }
    let port = draft.port.trim().parse::<u16>().unwrap_or(0);
    if draft.enabled && draft.host.trim().is_empty() {
        return Err(t("proxy.error.invalid_host").to_string());
    }
    if draft.enabled && port == 0 {
        return Err(t("proxy.error.invalid_port").to_string());
    }
    Ok(ProxySettings {
        enabled: draft.enabled,
        scheme: draft.scheme.clone(),
        host: draft.host.trim().to_string(),
        port,
        username: draft.username.trim().to_string(),
        password: draft.password.clone(),
    })
}

#[component]
pub fn ProxyModal(
    settings: ProxySettings,
    busy: bool,
    testing: bool,
    error: Option<String>,
    test_ok: bool,
    mut drafts: Signal<SettingsDrafts>,
    on_test: EventHandler<ProxySettings>,
    on_edit: EventHandler<()>,
) -> Element {
    use_effect(move || focus_selector_if_desktop("#proxy-host"));

    let draft = drafts().proxy;
    let current_enabled = draft.enabled;
    let aria_checked = if current_enabled { "true" } else { "false" };
    let busy = busy || testing;
    let message = error;
    let ok = test_ok;
    let _ = settings;

    rsx! {
        div { class: "settings-tab-content proxy-modal",
            p { class: "theme-intro", {t("proxy.intro")} }

            if let Some(message) = message.as_ref() {
                p { class: "update-error", role: "alert", "{message}" }
            } else if ok {
                p { class: "proxy-test-ok", {t("proxy.test_ok")} }
            }

            div {
                class: "storage-form",
                div { class: "sync-toggle-row",
                    div { class: "sync-toggle-copy",
                        div { class: "sync-toggle-title", {t("proxy.enable")} }
                    }
                    button {
                        r#type: "button",
                        class: if current_enabled { "sync-switch on" } else { "sync-switch" },
                        role: "switch",
                        aria_checked: "{aria_checked}",
                        aria_label: t("proxy.enable"),
                        disabled: busy,
                        onclick: move |_| {
                            let mut next = drafts();
                            next.proxy.enabled = !next.proxy.enabled;
                            drafts.set(next);
                            on_edit.call(());
                        },
                    }
                }

                div { class: "proxy-field-row",
                    div { class: "field proxy-field-scheme",
                        label { class: "field-label", r#for: "proxy-scheme", {t("proxy.scheme")} }
                        select {
                            id: "proxy-scheme",
                            class: "select-input",
                            value: "{draft.scheme}",
                            disabled: busy,
                            onchange: move |event| {
                                let mut next = drafts();
                                next.proxy.scheme = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                            option { value: "http", "HTTP" }
                            option { value: "socks5", "SOCKS5" }
                        }
                    }
                    div { class: "field proxy-field-port",
                        label { class: "field-label", r#for: "proxy-port", {t("proxy.port")} }
                        input {
                            id: "proxy-port",
                            class: "text-input",
                            r#type: "number",
                            min: "1",
                            max: "65535",
                            value: "{draft.port}",
                            disabled: busy,
                            oninput: move |event| {
                                let mut next = drafts();
                                next.proxy.port = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                        }
                    }
                }

                div { class: "field",
                    label { class: "field-label", r#for: "proxy-host", {t("proxy.host")} }
                    input {
                        id: "proxy-host",
                        class: "text-input",
                        r#type: "text",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: t("proxy.host_placeholder"),
                        value: "{draft.host}",
                        disabled: busy,
                        oninput: move |event| {
                            let mut next = drafts();
                            next.proxy.host = event.value();
                            drafts.set(next);
                            on_edit.call(());
                        },
                    }
                }

                div { class: "proxy-field-row",
                    div { class: "field",
                        label { class: "field-label", r#for: "proxy-username", {t("proxy.username")} }
                        input {
                            id: "proxy-username",
                            class: "text-input",
                            r#type: "text",
                            autocomplete: "off",
                            spellcheck: "false",
                            value: "{draft.username}",
                            disabled: busy,
                            oninput: move |event| {
                                let mut next = drafts();
                                next.proxy.username = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                        }
                    }
                    div { class: "field",
                        label { class: "field-label", r#for: "proxy-password", {t("proxy.password")} }
                        input {
                            id: "proxy-password",
                            class: "text-input",
                            r#type: "password",
                            autocomplete: "off",
                            value: "{draft.password}",
                            disabled: busy,
                            oninput: move |event| {
                                let mut next = drafts();
                                next.proxy.password = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                        }
                    }
                }

                div { class: "storage-actions",
                    button {
                        r#type: "button",
                        class: "btn-secondary",
                        disabled: busy || !current_enabled,
                        onclick: move |_| {
                            let draft = drafts().proxy;
                            if let Ok(input) = parse_proxy_settings(&draft) {
                                on_test.call(input);
                            }
                        },
                        if testing {
                            {t("proxy.testing")}
                        } else {
                            {t("proxy.test")}
                        }
                    }
                }
            }
        }
    }
}
