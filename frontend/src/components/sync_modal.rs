use dioxus::prelude::*;
use super_todo_core::{GithubSyncConfigView, GithubSyncSettingsInput};

use crate::components::icons::Icon;
use crate::components::settings_draft::{SettingsDrafts, SyncDraft};
use crate::i18n::{t, t_args};
use crate::date;
use crate::focus_selector_if_desktop;

pub fn sync_form_input(
    draft: &SyncDraft,
    token_configured: bool,
) -> Result<GithubSyncSettingsInput, String> {
    if draft.enabled && !(token_configured || !draft.token.trim().is_empty()) {
        return Err(t("github.token.required").to_string());
    }

    let mut repo = draft.repository.trim().to_string();
    for prefix in [
        "https://github.com/",
        "http://github.com/",
        "https://www.github.com/",
        "github.com/",
    ] {
        if let Some(rest) = repo.strip_prefix(prefix) {
            repo = rest.to_string();
            break;
        }
    }
    let repo = repo
        .trim_matches('/')
        .strip_suffix(".git")
        .unwrap_or(repo.trim_matches('/'))
        .to_string();
    if draft.enabled || !repo.is_empty() {
        let parts: Vec<&str> = repo.split('/').collect();
        if parts.len() != 2
            || parts[0].is_empty()
            || parts[1].is_empty()
            || parts[0]
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
            || parts[1]
                .chars()
                .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        {
            return Err(t("github.validation.repo_required").to_string());
        }
    }
    let branch = draft.branch.trim().to_string();
    if branch.contains("..") || branch.contains("//") {
        return Err(t("github.branch.invalid").to_string());
    }
    let path = draft.path.trim().trim_matches('/').to_string();
    if path.contains("..") {
        return Err(t("github.validation.path_invalid").to_string());
    }
    Ok(GithubSyncSettingsInput {
        enabled: draft.enabled,
        token: draft.token.trim().to_string(),
        repository: repo,
        branch,
        path,
        name: String::new(),
    })
}

/// Configuration dialog for optional GitHub repository backups. The token field
/// is always rendered empty: the backend never sends a saved token back.
#[component]
pub fn SyncSettingsModal(
    config: GithubSyncConfigView,
    busy: bool,
    running: bool,
    error: Option<String>,
    mut drafts: Signal<SettingsDrafts>,
    on_edit: EventHandler<()>,
    on_select_profile: EventHandler<String>,
    on_create_profile: EventHandler<GithubSyncSettingsInput>,
    on_delete_profile: EventHandler<String>,
    on_pin_profile: EventHandler<(String, bool)>,
) -> Element {
    let saved_enabled = config.enabled;
    let token_configured = config.token_configured;
    let saved_repository = config.repository.clone().unwrap_or_default();
    let saved_branch = config.branch.clone().unwrap_or_else(|| "main".to_string());
    let saved_path = config
        .path
        .clone()
        .unwrap_or_else(|| "super-todo.db.b64".to_string());
    let last_sync_at = config.last_sync_at;
    let last_sync_error = config.last_sync_error.clone();

    let mut picker_open = use_signal(|| false);
    let mut picker_query = use_signal(String::new);
    let mut add_open = use_signal(|| false);
    let mut add_name = use_signal(String::new);
    let mut add_token = use_signal(String::new);
    let mut add_repository = use_signal(String::new);
    let mut add_branch = use_signal(String::new);
    let mut add_path = use_signal(String::new);
    let mut add_error = use_signal(|| None::<String>);

    let active_profile = config
        .profiles
        .iter()
        .find(|profile| Some(&profile.id) == config.active_id.as_ref())
        .cloned();
    let profile_count = config.profiles.len();
    let mut sorted_profiles = config.profiles.clone();
    sorted_profiles.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let query = picker_query().trim().to_lowercase();
    let visible_profiles: Vec<_> = sorted_profiles
        .into_iter()
        .filter(|profile| {
            query.is_empty()
                || profile.name.to_lowercase().contains(&query)
                || profile
                    .repository
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query)
        })
        .collect();

    let active_title = match active_profile.as_ref() {
        Some(profile) if !profile.name.trim().is_empty() => profile.name.clone(),
        Some(profile) => profile
            .repository
            .clone()
            .unwrap_or_else(|| t("github.ui.no_repository").to_string()),
        None => t("github.ui.no_repository").to_string(),
    };
    let active_detail = match active_profile.as_ref() {
        Some(profile) => {
            let repository = profile
                .repository
                .clone()
                .unwrap_or_else(|| t("github.ui.enter_repository_details").to_string());
            let branch = profile.branch.clone().unwrap_or_else(|| "main".to_string());
            let path = profile
                .path
                .clone()
                .unwrap_or_else(|| "super-todo.db.b64".to_string());
            if profile.name.trim() != repository {
                format!("{repository} · {branch} · {path}")
            } else {
                format!("{branch} · {path}")
            }
        }
        None => t("github.ui.first_profile_hint").to_string(),
    };

    use_effect(move || focus_selector_if_desktop("#sync-token"));

    let draft = drafts().sync;
    let current_enabled = draft.enabled;
    let current_token = draft.token;
    let current_repository = draft.repository;
    let current_branch = draft.branch;
    let current_path = draft.path;
    let locked = busy || running;
    let chevron_icon = if picker_open() { "chevron-up" } else { "chevron-down" };

    let (status_kind, status_icon, status_title, status_detail) = if running {
        (
            "running",
            "cloud",
            t("github.ui.syncing").to_string(),
            t("github.ui.syncing_detail").to_string(),
        )
    } else if let Some(message) = last_sync_error.clone() {
        (
            "error",
            "alert",
            t("github.ui.last_sync_failed").to_string(),
            message,
        )
    } else if saved_enabled && last_sync_at.is_some() {
        let when = date::format_sync_time(last_sync_at.unwrap_or_default());
        (
            "ok",
            "check",
            t_args("github.ui.last_synced", &[when.as_str()]),
            t_args(
                "github.ui.backup_location",
                &[saved_repository.as_str(), saved_path.as_str()],
            ),
        )
    } else if saved_enabled {
        (
            "idle",
            "cloud",
            t("github.ui.enabled_not_synced").to_string(),
            t("github.ui.enabled_not_synced_detail").to_string(),
        )
    } else {
        (
            "idle",
            "shield",
            t("github.ui.local_only_title").to_string(),
            t("github.ui.local_only_detail").to_string(),
        )
    };

    let token_placeholder = if token_configured {
        t("github.ui.token_placeholder_saved")
    } else {
        t("github.ui.token_placeholder_new")
    };
    let toggle_desc = if current_enabled {
        t("github.ui.sync_toggle_desc_on")
    } else {
        t("github.ui.sync_toggle_desc_off")
    };
    let aria_checked = if current_enabled { "true" } else { "false" };

    rsx! {
        div { class: "settings-tab-content sync-modal",
            div { class: "modal-form",
                div { class: "sync-toggle-row",
                    div { class: "sync-toggle-copy",
                        div { class: "sync-toggle-title", {t("github.ui.sync_toggle_title")} }
                        div { class: "sync-toggle-desc", "{toggle_desc}" }
                    }
                    button {
                        r#type: "button",
                        class: if current_enabled { "sync-switch on" } else { "sync-switch" },
                        role: "switch",
                        aria_checked: "{aria_checked}",
                        aria_label: t("github.ui.sync_toggle_title"),
                        disabled: locked,
                        onclick: move |_| {
                            let mut next = drafts();
                            next.sync.enabled = !next.sync.enabled;
                            drafts.set(next);
                            on_edit.call(());
                        },
                    }
                }

                div { class: "field sync-profile-field",
                    label { class: "field-label", {t("github.ui.current_repository")} }
                    button {
                        r#type: "button",
                        class: if picker_open() { "sync-picker-trigger open" } else { "sync-picker-trigger" },
                        aria_expanded: if picker_open() { "true" } else { "false" },
                        aria_haspopup: "listbox",
                        disabled: locked,
                        onclick: move |_| {
                            picker_open.set(!picker_open());
                            picker_query.set(String::new());
                        },
                        span { class: "sync-picker-trigger-icon", Icon { name: "git-branch", size: 16 } }
                        span { class: "sync-picker-trigger-copy",
                            span { class: "sync-picker-trigger-title", "{active_title}" }
                            span { class: "sync-picker-trigger-detail", "{active_detail}" }
                        }
                        if profile_count > 0 {
                            span { class: "sync-picker-trigger-count", "{profile_count}" }
                        }
                        Icon {
                            name: chevron_icon,
                            size: 16,
                        }
                    }
                    if picker_open() {
                        div {
                            class: "sync-picker-backdrop",
                            onclick: move |_| {
                                picker_open.set(false);
                                add_open.set(false);
                                add_error.set(None);
                            },
                        }
                        div { class: "sync-picker-panel",
                            div { class: "sync-picker-toolbar",
                                div { class: "sync-picker-search",
                                    Icon { name: "search", size: 14 }
                                    input {
                                        r#type: "text",
                                        autocomplete: "off",
                                        spellcheck: "false",
                                        placeholder: t("github.ui.search_profiles_placeholder"),
                                        value: "{picker_query()}",
                                        oninput: move |event| picker_query.set(event.value()),
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: if add_open() { "sync-picker-add active" } else { "sync-picker-add" },
                                    disabled: locked,
                                    onclick: move |_| {
                                        add_open.set(!add_open());
                                        add_error.set(None);
                                    },
                                    Icon { name: "plus", size: 14 }
                                    span { {t("github.ui.add")} }
                                }
                            }
                            if add_open() {
                                div { class: "sync-picker-add-form",
                                    div { class: "sync-picker-add-head",
                                        span { class: "sync-picker-add-title", {t("github.ui.add_profile_title")} }
                                        button {
                                            r#type: "button",
                                            class: "sync-picker-add-close",
                                            aria_label: t("github.ui.close"),
                                            disabled: locked,
                                            onclick: move |_| {
                                                add_open.set(false);
                                                add_error.set(None);
                                            },
                                            Icon { name: "close", size: 14 }
                                        }
                                    }
                                    div { class: "field",
                                        label { class: "field-label", {t("github.ui.name_optional")} }
                                        input {
                                            class: "text-input",
                                            r#type: "text",
                                            autocomplete: "off",
                                            spellcheck: "false",
                                            placeholder: t("github.ui.name_placeholder"),
                                            value: "{add_name()}",
                                            oninput: move |event| add_name.set(event.value()),
                                        }
                                    }
                                    div { class: "field",
                                        label { class: "field-label", {t("github.ui.token_label")} }
                                        input {
                                            class: "text-input",
                                            r#type: "password",
                                            autocomplete: "off",
                                            spellcheck: "false",
                                            placeholder: t("github.ui.token_placeholder_new"),
                                            value: "{add_token()}",
                                            oninput: move |event| add_token.set(event.value()),
                                        }
                                    }
                                    div { class: "field",
                                        label { class: "field-label", {t("github.ui.repository_label")} }
                                        input {
                                            class: "text-input",
                                            r#type: "text",
                                            autocomplete: "off",
                                            spellcheck: "false",
                                            placeholder: t("github.ui.repo_placeholder"),
                                            value: "{add_repository()}",
                                            oninput: move |event| add_repository.set(event.value()),
                                        }
                                    }
                                    div { class: "sync-repo-grid",
                                        div { class: "field",
                                            label { class: "field-label", {t("github.ui.branch_label")} }
                                            input {
                                                class: "text-input",
                                                r#type: "text",
                                                autocomplete: "off",
                                                spellcheck: "false",
                                                placeholder: t("github.ui.branch_placeholder"),
                                                value: "{add_branch()}",
                                                oninput: move |event| add_branch.set(event.value()),
                                            }
                                        }
                                        div { class: "field",
                                            label { class: "field-label", {t("github.ui.path_label")} }
                                            input {
                                                class: "text-input",
                                                r#type: "text",
                                                autocomplete: "off",
                                                spellcheck: "false",
                                                placeholder: t("github.ui.path_placeholder"),
                                                value: "{add_path()}",
                                                oninput: move |event| add_path.set(event.value()),
                                            }
                                        }
                                    }
                                    if let Some(message) = add_error() {
                                        div { class: "form-error",
                                            Icon { name: "alert", size: 15 }
                                            span { "{message}" }
                                        }
                                    }
                                    div { class: "sync-picker-add-actions",
                                        button {
                                            r#type: "button",
                                            class: "btn-secondary",
                                            disabled: locked,
                                            onclick: move |_| {
                                                add_open.set(false);
                                                add_error.set(None);
                                            },
                                            {t("github.ui.cancel")}
                                        }
                                        button {
                                            r#type: "button",
                                            class: "btn-primary",
                                            disabled: locked,
                                            onclick: move |_| {
                                                let draft = SyncDraft {
                                                    enabled: true,
                                                    token: add_token().trim().to_string(),
                                                    repository: add_repository(),
                                                    branch: add_branch(),
                                                    path: add_path(),
                                                };
                                                match sync_form_input(&draft, false) {
                                                    Ok(mut input) => {
                                                        input.name = add_name().trim().to_string();
                                                        add_error.set(None);
                                                        on_create_profile.call(input);
                                                        add_open.set(false);
                                                        add_name.set(String::new());
                                                        add_token.set(String::new());
                                                        add_repository.set(String::new());
                                                        add_branch.set(String::new());
                                                        add_path.set(String::new());
                                                        picker_open.set(false);
                                                    }
                                                    Err(message) => add_error.set(Some(message)),
                                                }
                                            },
                                            {t("github.ui.add_and_switch")}
                                        }
                                    }
                                }
                            }
                            if visible_profiles.is_empty() {
                                div { class: "sync-picker-empty",
                                    if profile_count == 0 {
                                        {t("github.ui.empty_profiles")}
                                    } else {
                                        {t("github.ui.no_matching_profiles")}
                                    }
                                }
                            } else {
                                div { class: "sync-picker-list", role: "listbox",
                                    for profile in visible_profiles.iter() {
                                        {
                                            let is_active = config.active_id.as_deref() == Some(profile.id.as_str());
                                            let id = profile.id.clone();
                                            let pin_id = profile.id.clone();
                                            let delete_id = profile.id.clone();
                                            let pinned = profile.pinned;
                                            let meta = format!(
                                                "{} · {} · {}",
                                                profile.repository.as_deref().unwrap_or("—"),
                                                profile.branch.as_deref().unwrap_or("main"),
                                                profile.path.as_deref().unwrap_or("super-todo.db.b64"),
                                            );
                                            let (status_class, status_label) = if profile.last_sync_error.is_some() {
                                                ("error", t("github.ui.sync_failed"))
                                            } else if profile.last_sync_at.is_some() {
                                                ("ok", t("github.ui.synced"))
                                            } else if profile.token_configured && profile.repository.is_some() {
                                                ("idle", t("github.ui.not_synced"))
                                            } else {
                                                ("idle", t("github.ui.needs_setup"))
                                            };
                                            let item_class = if is_active {
                                                "sync-picker-item active"
                                            } else {
                                                "sync-picker-item"
                                            };
                                            let pin_label = if pinned { t("github.ui.unpin") } else { t("github.ui.pin") };
                                            rsx! {
                                                div {
                                                    key: "{id}",
                                                    class: "{item_class}",
                                                    role: "option",
                                                    aria_selected: if is_active { "true" } else { "false" },
                                                    button {
                                                        r#type: "button",
                                                        class: "sync-picker-select",
                                                        disabled: locked,
                                                        onclick: move |_| {
                                                            picker_open.set(false);
                                                            if !is_active {
                                                                on_select_profile.call(id.clone());
                                                            }
                                                        },
                                                        span { class: "sync-picker-avatar", Icon { name: "git-branch", size: 15 } }
                                                        span { class: "sync-picker-item-copy",
                                                            span { class: "sync-picker-item-title",
                                                                span { class: "sync-picker-item-name", "{profile.name}" }
                                                                if is_active {
                                                                    span { class: "sync-picker-current",
                                                                        Icon { name: "check", size: 11 }
                                                                        span { {t("github.ui.current")} }
                                                                    }
                                                                }
                                                            }
                                                            span { class: "sync-picker-item-meta", "{meta}" }
                                                        }
                                                    }
                                                    span { class: "sync-picker-item-status status-{status_class}", "{status_label}" }
                                                    button {
                                                        r#type: "button",
                                                        class: if pinned { "sync-picker-action pinned" } else { "sync-picker-action" },
                                                        title: "{pin_label}",
                                                        aria_label: "{pin_label}",
                                                        disabled: locked,
                                                        onclick: move |_| {
                                                            on_pin_profile.call((pin_id.clone(), !pinned));
                                                        },
                                                        Icon { name: "star", size: 15 }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "sync-picker-action danger",
                                                        title: if profile_count <= 1 {
                                                            t("github.ui.keep_one_profile")
                                                        } else {
                                                            t("github.ui.delete_profile")
                                                        },
                                                        aria_label: t("github.ui.delete_profile"),
                                                        disabled: locked || profile_count <= 1,
                                                        onclick: move |_| {
                                                            on_delete_profile.call(delete_id.clone());
                                                        },
                                                        Icon { name: "trash", size: 15 }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "field",
                    label { class: "field-label", r#for: "sync-token", {t("github.ui.token_label")} }
                    input {
                        id: "sync-token",
                        class: "text-input",
                        r#type: "password",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: "{token_placeholder}",
                        value: "{current_token}",
                        oninput: move |event| {
                            let mut next = drafts();
                            next.sync.token = event.value();
                            drafts.set(next);
                            on_edit.call(());
                        },
                    }
                    div { class: "field-note",
                        Icon { name: "shield", size: 13 }
                        span {
                            {t("github.ui.token_note")}
                        }
                    }
                }

                div { class: "field",
                    label { class: "field-label", r#for: "sync-repository", {t("github.ui.repository_label")} }
                    input {
                        id: "sync-repository",
                        class: "text-input",
                        r#type: "text",
                        autocomplete: "off",
                        spellcheck: "false",
                        placeholder: t("github.ui.repo_placeholder"),
                        value: "{current_repository}",
                        oninput: move |event| {
                            let mut next = drafts();
                            next.sync.repository = event.value();
                            drafts.set(next);
                            on_edit.call(());
                        },
                    }
                    div { class: "field-note",
                        span { {t("github.ui.repo_note")} }
                    }
                }

                div { class: "sync-repo-grid",
                    div { class: "field",
                        label { class: "field-label", r#for: "sync-branch", {t("github.ui.branch_label")} }
                        input {
                            id: "sync-branch",
                            class: "text-input",
                            r#type: "text",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: t("github.ui.branch_placeholder"),
                            value: "{current_branch}",
                            oninput: move |event| {
                                let mut next = drafts();
                                next.sync.branch = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                        }
                    }
                    div { class: "field",
                        label { class: "field-label", r#for: "sync-path", {t("github.ui.path_label")} }
                        input {
                            id: "sync-path",
                            class: "text-input",
                            r#type: "text",
                            autocomplete: "off",
                            spellcheck: "false",
                            placeholder: t("github.ui.path_placeholder"),
                            value: "{current_path}",
                            oninput: move |event| {
                                let mut next = drafts();
                                next.sync.path = event.value();
                                drafts.set(next);
                                on_edit.call(());
                            },
                        }
                    }
                }

                div { class: "sync-status-card sync-status-{status_kind}",
                    span { class: "sync-status-icon", Icon { name: status_icon, size: 16 } }
                    div { class: "sync-status-copy",
                        div { class: "sync-status-title", "{status_title}" }
                        div { class: "sync-status-detail", "{status_detail}" }
                        if !saved_repository.is_empty() {
                            div { class: "sync-status-gist", "{saved_repository} · {saved_branch} · {saved_path}" }
                        }
                    }
                }

                if let Some(message) = error {
                    div { class: "form-error",
                        Icon { name: "alert", size: 15 }
                        span { "{message}" }
                    }
                }
            }
        }
    }
}
