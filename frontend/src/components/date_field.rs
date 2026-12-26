use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use wasm_bindgen::JsCast;
use super_todo_core::{date_part, time_part, PICKER_DEFAULT_TIME};

use crate::components::icons::Icon;
use crate::date;
use crate::i18n::{is_en, tf, tr};

const WEEKDAY_LABELS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];
const WEEKDAY_LABELS_EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

/// Prominent date field with a custom, large calendar picker dialog.
///
/// A hidden native date input is kept for label/test/form semantics, while the
/// visible card opens our own calendar overlay so the picker looks the same and
/// stays comfortably sized on macOS, Windows, Linux, Android and the browser.
#[component]
pub fn DateField(
    id: String,
    label: String,
    value: String,
    today: String,
    compact: bool,
    on_change: EventHandler<String>,
    #[props(default)]
    disabled: bool,
) -> Element {
    let is_empty = value.trim().is_empty();
    let initial_source = if is_empty {
        today.clone()
    } else {
        value.clone()
    };
    let (initial_year, initial_month) = date::parse_iso_date(&initial_source)
        .map(|(year, month, _)| (year, month))
        .or_else(|| date::parse_iso_date(&today).map(|(year, month, _)| (year, month)))
        .unwrap_or((2026, 1));

    let mut open = use_signal(|| false);
    let mut view_year = use_signal(|| initial_year);
    let mut view_month = use_signal(|| initial_month);
    let mut selected_time = use_signal(|| picker_time(&initial_source));

    let (main, hint) = if is_empty {
        if compact {
            (
                tr("选择日期", "Pick a date").to_string(),
                tr("点击打开日历", "Click to open the calendar").to_string(),
            )
        } else {
            (
                tf(format!("选择{label}"), format!("Pick {label}")),
                tr("点击打开日历", "Click to open the calendar").to_string(),
            )
        }
    } else {
        date::date_field_summary(&value, &today)
    };
    let mut field_class = String::from(if compact {
        if is_empty {
            "date-field date-field-card compact is-empty"
        } else {
            "date-field date-field-card compact"
        }
    } else if is_empty {
        "date-field date-field-card is-empty"
    } else {
        "date-field date-field-card"
    });
    if disabled {
        field_class.push_str(" disabled");
    }
    let icon_size = if compact { 15 } else { 19 };
    let chevron_size = if compact { 12 } else { 16 };

    let open_source = initial_source;

    let is_open = open();
    let current_year = view_year();
    let current_month = view_month();
    let cells = date::month_calendar_days(current_year, current_month);
    let today_for_button = today.clone();
    let value_for_cells = date_part(&open_source).to_string();
    let today_for_cells = today.clone();
    let (hour, minute) = selected_time();

    rsx! {
        div {
            class: "{field_class}",
            role: "button",
            tabindex: if disabled { "-1" } else { "0" },
            aria_disabled: if disabled { "true" } else { "false" },
            title: if compact { hint.clone() } else { String::new() },
            aria_label: tf(format!("选择{label}"), format!("Pick {label}")),
            onclick: {
                let source = open_source.clone();
                move |_| {
                    if !disabled {
                        open_date_picker(&source, open, view_year, view_month, selected_time);
                    }
                }
            },
            onkeydown: move |event| {
                if !disabled && event.key() == Key::Enter {
                    event.prevent_default();
                    open_date_picker(&open_source, open, view_year, view_month, selected_time);
                }
            },
            span { class: "date-field-icon", aria_hidden: "true",
                Icon { name: "calendar", size: icon_size }
            }
            span { class: "date-field-copy",
                span { class: "date-field-value", "{main}" }
                span { class: "date-field-hint", "{hint}" }
            }
            if !is_empty && !disabled {
                button {
                    class: "date-field-clear",
                    r#type: "button",
                    title: tf(format!("清除{label}"), format!("Clear {label}")),
                    aria_label: tf(format!("清除{label}"), format!("Clear {label}")),
                    onclick: move |event| {
                        event.stop_propagation();
                        on_change.call(String::new());
                    },
                    Icon { name: "close", size: 12 }
                }
            }
            span { class: "date-field-chevron", aria_hidden: "true",
                Icon { name: "chevron-down", size: chevron_size }
            }
            input {
                id: "{id}",
                class: "date-field-native date-input",
                r#type: "datetime-local",
                tabindex: "-1",
                aria_hidden: "true",
                value: "{value}",
                disabled: disabled,
                oninput: move |event| on_change.call(event.value()),
                onchange: move |event| on_change.call(event.value()),
            }
        }

        if is_open && !disabled {
            dialog {
                class: "date-picker-overlay",
                onmounted: move |event| {
                    if let Some(dialog) = event
                        .data()
                        .try_as_web_event()
                        .and_then(|element| element.dyn_into::<web_sys::HtmlDialogElement>().ok())
                    {
                        let _ = dialog.show_modal();
                    }
                },
                oncancel: move |event| {
                    event.prevent_default();
                    open.set(false);
                },
                div { class: "date-picker-backdrop", onclick: move |_| open.set(false) }

                div { class: "date-picker-card", role: "dialog", aria_label: tf(format!("选择{label}"), format!("Pick {label}")),
                    div { class: "date-picker-head",
                        button {
                            class: "date-picker-nav",
                            r#type: "button",
                            title: tr("上个月", "Previous month"),
                            aria_label: tr("上个月", "Previous month"),
                            onclick: move |_| {
                                let (year, month) = date::shift_month(view_year(), view_month(), -1);
                                view_year.set(year);
                                view_month.set(month);
                            },
                            Icon { name: "chevron-left", size: 17 }
                        }
                        div { class: "date-picker-month", "{date::month_title(current_year, current_month)}" }
                        button {
                            class: "date-picker-nav",
                            r#type: "button",
                            title: tr("下个月", "Next month"),
                            aria_label: tr("下个月", "Next month"),
                            onclick: move |_| {
                                let (year, month) = date::shift_month(view_year(), view_month(), 1);
                                view_year.set(year);
                                view_month.set(month);
                            },
                            Icon { name: "chevron-right", size: 17 }
                        }
                    }

                    div { class: "date-picker-weekdays",
                        for label in if is_en() { &WEEKDAY_LABELS_EN } else { &WEEKDAY_LABELS } {
                            span { key: "{label}", class: "date-picker-weekday", "{label}" }
                        }
                    }

                    div { class: "date-picker-grid",
                        for (year, month, day) in cells {
                            {
                                let iso = date::iso_from_parts(year, month, day);
                                let in_month = year == current_year && month == current_month;
                                let is_today = iso.as_str() == today_for_cells.as_str();
                                let is_selected = iso.as_str() == value_for_cells.as_str();
                                let mut class = String::from("date-picker-day");
                                if !in_month {
                                    class.push_str(" outside");
                                }
                                if is_today {
                                    class.push_str(" today");
                                }
                                if is_selected {
                                    class.push_str(" selected");
                                }
                                let iso_for_click = iso.clone();
                                let label = if is_selected {
                                    tf(format!("{iso}（已选择）"), format!("{iso} (selected)"))
                                } else if is_today {
                                    tf(format!("{iso}（今天）"), format!("{iso} (today)"))
                                } else {
                                    iso.clone()
                                };
                                rsx! {
                                    button {
                                        key: "{iso}",
                                        r#type: "button",
                                        class: "{class}",
                                        aria_label: "{label}",
                                        onclick: move |_| {
                                            on_change.call(combine(&iso_for_click, selected_time()));
                                            open.set(false);
                                        },
                                        "{day}"
                                    }
                                }
                            }
                        }
                    }

                    div { class: "date-picker-time-row", role: "group", aria_label: tr("时间", "Time"),
                        span { class: "date-picker-time-label", aria_hidden: "true", {tr("时间", "Time")} }
                        TimeSpinner {
                            label: tr("小时", "Hour"),
                            value: hour,
                            max: 23,
                            on_change: move |hour| selected_time.write().0 = hour,
                        }
                        span { class: "date-picker-time-separator", aria_hidden: "true", ":" }
                        TimeSpinner {
                            label: tr("分钟", "Minute"),
                            value: minute,
                            max: 59,
                            on_change: move |minute| selected_time.write().1 = minute,
                        }
                    }

                    div { class: "date-picker-foot",
                        div { class: "date-picker-quick",
                            if !is_empty {
                                button {
                                    r#type: "button",
                                    class: "date-picker-link",
                                    onclick: move |_| {
                                        on_change.call(String::new());
                                        open.set(false);
                                    },
                                    {tr("清除", "Clear")}
                                }
                            }
                            button {
                                r#type: "button",
                                class: "date-picker-link primary",
                                onclick: move |_| {
                                    on_change.call(combine(date_part(&today_for_button), selected_time()));
                                    open.set(false);
                                },
                                {tr("今天", "Today")}
                            }
                        }
                        div { class: "date-picker-quick",
                            button {
                                r#type: "button",
                                class: "date-picker-link date-picker-cancel",
                                onclick: move |_| open.set(false),
                                {tr("取消", "Cancel")}
                            }
                            button {
                                r#type: "button",
                                class: "date-picker-link date-picker-confirm",
                                onclick: move |_| {
                                    on_change.call(combine(&value_for_cells, selected_time()));
                                    open.set(false);
                                },
                                {tr("确定", "Confirm")}
                            }
                        }
                    }
                }
            }
        }
    }
}

fn open_date_picker(
    source: &str,
    mut open: Signal<bool>,
    mut view_year: Signal<i64>,
    mut view_month: Signal<i64>,
    mut selected_time: Signal<(u8, u8)>,
) {
    crate::blur_active_element();
    let (year, month) = date::parse_iso_date(source)
        .map(|(year, month, _)| (year, month))
        .unwrap_or((2026, 1));
    view_year.set(year);
    view_month.set(month);
    selected_time.set(picker_time(source));
    open.set(true);
}

fn picker_time(source: &str) -> (u8, u8) {
    let parse = |time: &str| {
        let (hour, minute) = time.split_once(':')?;
        let hour: u8 = hour.parse().ok()?;
        let minute: u8 = minute.parse().ok()?;
        (hour < 24 && minute < 60).then_some((hour, minute))
    };
    time_part(source)
        .and_then(parse)
        .or_else(|| parse(PICKER_DEFAULT_TIME))
        .expect("valid date picker default time")
}

fn combine(day: &str, (hour, minute): (u8, u8)) -> String {
    if day.is_empty() {
        String::new()
    } else {
        format!("{day}T{hour:02}:{minute:02}")
    }
}

#[component]
fn TimeSpinner(label: &'static str, value: u8, max: u8, on_change: EventHandler<u8>) -> Element {
    let mut draft = use_signal(|| None::<String>);
    let display = draft().unwrap_or_else(|| format!("{value:02}"));
    let mut step = move |delta: i16| {
        let next = (i16::from(value) + delta).rem_euclid(i16::from(max) + 1);
        draft.set(None);
        on_change.call(next as u8);
    };
    rsx! {
        div { class: "date-picker-spinner",
            input {
                r#type: "text",
                role: "spinbutton",
                inputmode: "numeric",
                maxlength: "2",
                aria_label: "{label}",
                aria_valuemin: "0",
                aria_valuemax: "{max}",
                aria_valuenow: "{value}",
                value: "{display}",
                oninput: move |event| {
                    let text: String = event.value().chars().filter(char::is_ascii_digit).take(2).collect();
                    if let Ok(number) = text.parse::<u8>() {
                        on_change.call(number.min(max));
                    }
                    draft.set(Some(text));
                },
                onblur: move |_| draft.set(None),
                onkeydown: move |event| {
                    match event.key() {
                        Key::ArrowUp => {
                            event.prevent_default();
                            step(1);
                        }
                        Key::ArrowDown => {
                            event.prevent_default();
                            step(-1);
                        }
                        Key::Enter => {
                            event.prevent_default();
                            draft.set(None);
                        }
                        _ => {}
                    }
                },
            }
            div { class: "date-picker-spinner-controls",
                for (delta, action, icon) in [(1, tr("增加", "Increase"), "chevron-up"), (-1, tr("减少", "Decrease"), "chevron-down")] {
                    button {
                        r#type: "button",
                        tabindex: "-1",
                        aria_label: "{action}{label}",
                        onclick: move |_| step(delta),
                        Icon { name: icon, size: 12 }
                    }
                }
            }
        }
    }
}
