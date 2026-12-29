use dioxus::prelude::*;

use crate::api::ProxySettings;
use crate::components::icons::Icon;
use crate::focus_selector_if_desktop;
use crate::i18n::t;

#[component]
pub fn ProxyModal(
    settings: ProxySettings,
    busy: bool,
    testing: bool,
    error: Option<String>,
    test_ok: bool,
    on_save: EventHandler<ProxySettings>,
    on_test: EventHandler<ProxySettings>,
    on_close: EventHandler<()>,
) -> Element {
    let mut enabled = use_signal(|| settings.enabled);
    let mut scheme = use_signal(|| settings.scheme.clone());
    let mut host = use_signal(|| settings.host.clone());
    let mut port = use_signal(|| settings.port.to_string());
    let mut username = use_signal(|| settings.username.clone());
    let mut password = use_signal(|| settings.password.clone());
    let mut local_error = use_signal(|| None::<String>);
    let mut local_ok = use_signal(|| false);

    let settings_key = (
        settings.enabled,
        settings.scheme.clone(),
        settings.host.clone(),
        settings.port,
        settings.username.clone(),
        settings.password.clone(),
    );
    use_effect(use_reactive!(|settings_key| {
        let (is_enabled, proxy_scheme, proxy_host, proxy_port, proxy_user, proxy_pass) = settings_key;
        enabled.set(is_enabled);
        scheme.set(proxy_scheme);
        host.set(proxy_host);
        port.set(proxy_port.to_string());
        username.set(proxy_user);
        password.set(proxy_pass);
        local_error.set(None);
        local_ok.set(false);
    }));
    use_effect(move || focus_selector_if_desktop("#proxy-host"));

    let current_enabled = enabled();
    let aria_checked = if current_enabled { "true" } else { "false" };
    let busy = busy || testing;
    let message = local_error().or(error);
    let ok = local_ok() || test_ok;

    rsx! {
        div { class: "modal-overlay storage-modal-overlay", role: "presentation",
            div { class: "modal-backdrop", onclick: move |_| { if !busy { on_close.call(()); } } }
            div {
                class: "modal-card storage-modal proxy-modal",
                role: "dialog",
                aria_modal: "true",
                aria_label: t("proxy.title"),
                div { class: "modal-head",
                    h2 { class: "modal-title", {t("proxy.title")} }
                    button {
                        class: "icon-btn modal-close",
                        title: t("proxy.close"),
                        aria_label: t("proxy.close_aria"),
                        disabled: busy,
                        onclick: move |_| on_close.call(()),
                        Icon { name: "close", size: 17 }
                    }
                }

                p { class: "theme-intro", {t("proxy.intro")} }

                if let Some(message) = message.as_ref() {
                    p { class: "update-error", role: "alert", "{message}" }
                } else if ok {
                    p { class: "proxy-test-ok", {t("proxy.test_ok")} }
                }

                form {
                    class: "storage-form",
                    onsubmit: move |event| {
                        event.prevent_default();
                        if busy {
                            return;
                        }
                        match form_input(
                            enabled(),
                            scheme(),
                            host(),
                            port(),
                            username(),
                            password(),
                        ) {
                            Ok(input) => {
                                local_error.set(None);
                                local_ok.set(false);
                                on_save.call(input);
                            }
                            Err(message) => local_error.set(Some(message)),
                        }
                    },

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
                                enabled.toggle();
                                local_error.set(None);
                                local_ok.set(false);
                            },
                        }
                    }

                    div { class: "proxy-field-row",
                        div { class: "field proxy-field-scheme",
                            label { class: "field-label", r#for: "proxy-scheme", {t("proxy.scheme")} }
                            select {
                                id: "proxy-scheme",
                                class: "select-input",
                                value: "{scheme()}",
                                disabled: busy,
                                onchange: move |event| {
                                    scheme.set(event.value());
                                    local_error.set(None);
                                    local_ok.set(false);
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
                                value: "{port()}",
                                disabled: busy,
                                oninput: move |event| {
                                    port.set(event.value());
                                    local_error.set(None);
                                    local_ok.set(false);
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
                            value: "{host()}",
                            disabled: busy,
                            oninput: move |event| {
                                host.set(event.value());
                                local_error.set(None);
                                local_ok.set(false);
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
                                value: "{username()}",
                                disabled: busy,
                                oninput: move |event| {
                                    username.set(event.value());
                                    local_error.set(None);
                                    local_ok.set(false);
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
                                value: "{password()}",
                                disabled: busy,
                                oninput: move |event| {
                                    password.set(event.value());
                                    local_error.set(None);
                                    local_ok.set(false);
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
                                if let Ok(input) = form_input(
                                    enabled(),
                                    scheme(),
                                    host(),
                                    port(),
                                    username(),
                                    password(),
                                ) {
                                    local_error.set(None);
                                    local_ok.set(false);
                                    on_test.call(input);
                                }
                            },
                            if testing {
                                {t("proxy.testing")}
                            } else {
                                {t("proxy.test")}
                            }
                        }
                        div { class: "storage-actions-right",
                            button {
                                r#type: "button",
                                class: "btn-secondary",
                                disabled: busy,
                                onclick: move |_| on_close.call(()),
                                {t("proxy.close")}
                            }
                            button {
                                r#type: "submit",
                                class: "btn-primary",
                                disabled: busy,
                                if busy && !testing {
                                    {t("proxy.saving")}
                                } else {
                                    {t("proxy.save")}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn form_input(
    enabled: bool,
    scheme: String,
    host: String,
    port: String,
    username: String,
    password: String,
) -> Result<ProxySettings, String> {
    let port = port.trim().parse::<u16>().unwrap_or(0);
    if enabled && host.trim().is_empty() {
        return Err(t("proxy.error.invalid_host").to_string());
    }
    if enabled && port == 0 {
        return Err(t("proxy.error.invalid_port").to_string());
    }
    Ok(ProxySettings {
        enabled,
        scheme,
        host: host.trim().to_string(),
        port,
        username: username.trim().to_string(),
        password,
    })
}
