use dioxus::prelude::*;

/// A compact hand-drawn icon set. Every glyph shares the same 24px grid and
/// inherits `currentColor`, so icons pick up button and badge colors.
#[component]
pub fn Icon(name: &'static str, size: u32) -> Element {
    rsx! {
        svg {
            class: "icon",
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.8",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            {match name {
                "check" => rsx! { path { d: "M5 12.6l4.2 4.2L19 7.2" } },
                "all" => rsx! {
                    path { d: "M4 13l2.5-7h11L20 13v5a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-5z" }
                    path { d: "M4 13h5l1.5 2.5h3L15 13h5" }
                },
                "today" => rsx! {
                    circle { cx: "12", cy: "12", r: "4" }
                    path { d: "M12 2.5v2M12 19.5v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2.5 12h2M19.5 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" }
                },
                "clock" => rsx! {
                    circle { cx: "12", cy: "12", r: "9" }
                    path { d: "M12 7.2V12l3.2 1.9" }
                },
                "upcoming" | "calendar" => rsx! {
                    rect { x: "3.5", y: "5", width: "17", height: "15.5", rx: "3" }
                    path { d: "M8 3v4M16 3v4M3.5 10h17" }
                    path { d: "M8 14h2M14 14h2M8 17.2h2" }
                },
                "completed" => rsx! {
                    circle { cx: "12", cy: "12", r: "9" }
                    path { d: "M8.3 12.3l2.5 2.5 4.9-5.2" }
                },
                "plus" => rsx! { path { d: "M12 5v14M5 12h14" } },
                "minus" => rsx! { path { d: "M5 12h14" } },
                "stop" => rsx! { rect { x: "6", y: "6", width: "12", height: "12", rx: "2", fill: "currentColor", stroke: "none" } },
                "git-branch" => rsx! {
                    circle { cx: "6.5", cy: "6", r: "2.2" }
                    circle { cx: "6.5", cy: "18", r: "2.2" }
                    circle { cx: "17.5", cy: "8", r: "2.2" }
                    path { d: "M6.5 8.2v7.6M8.7 6h2.8a4 4 0 0 1 4 4v0" }
                },
                "search" => rsx! {
                    circle { cx: "11", cy: "11", r: "7" }
                    path { d: "M20 20l-3.6-3.6" }
                },
                "star" => rsx! {
                    path { d: "M12 3.6l2.6 5.3 5.8.8-4.2 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.2-4.1 5.8-.8z" }
                },
                "close" => rsx! { path { d: "M6 6l12 12M18 6L6 18" } },
                "edit" => rsx! {
                    path { d: "M4 20h4L18.5 9.5a2.1 2.1 0 0 0-3-3L5 17v3z" }
                    path { d: "M13.5 7.5l3 3" }
                },
                "notes" => rsx! {
                    path { d: "M6 3.5h8l4 4V20a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 20V3.5z" }
                    path { d: "M14 3.5V8h4M9 12h6M9 16h5" }
                },
                "trash" => rsx! {
                    path { d: "M4 7h16M9 7V4.5h6V7M6.5 7l.8 12.2a1.8 1.8 0 0 0 1.8 1.8h5.8a1.8 1.8 0 0 0 1.8-1.8L17.5 7M10 11v6M14 11v6" }
                },
                "flag" => rsx! {
                    path { d: "M5 21V4M5 5c4-2.5 8 2.5 14 0v9c-6 2.5-10-2.5-14 0" }
                },
                "list" => rsx! {
                    path { d: "M8 6h12M8 12h12M8 18h12" }
                    circle { cx: "4", cy: "6", r: "1.1", fill: "currentColor", stroke: "none" }
                    circle { cx: "4", cy: "12", r: "1.1", fill: "currentColor", stroke: "none" }
                    circle { cx: "4", cy: "18", r: "1.1", fill: "currentColor", stroke: "none" }
                },
                "grid" => rsx! {
                    rect { x: "4", y: "4", width: "6.4", height: "6.4", rx: "1.7" }
                    rect { x: "13.6", y: "4", width: "6.4", height: "6.4", rx: "1.7" }
                    rect { x: "4", y: "13.6", width: "6.4", height: "6.4", rx: "1.7" }
                    rect { x: "13.6", y: "13.6", width: "6.4", height: "6.4", rx: "1.7" }
                },
                "repeat" => rsx! {
                    path { d: "M17 2.5l3.5 3.5L17 9.5" }
                    path { d: "M3.5 11V9.5a3.5 3.5 0 0 1 3.5-3.5h13.5" }
                    path { d: "M7 21.5L3.5 18 7 14.5" }
                    path { d: "M20.5 13v1.5a3.5 3.5 0 0 1-3.5 3.5H3.5" }
                },
                "sparkle" => rsx! {
                    path { d: "M11 3l1.8 5.2L18 10l-5.2 1.8L11 17l-1.8-5.2L4 10l5.2-1.8L11 3z" }
                    path { d: "M18.5 15l.9 2.6 2.6.9-2.6.9-.9 2.6-.9-2.6-2.6-.9 2.6-.9.9-2.6z" }
                },
                "heart" => rsx! {
                    path { d: "M12 20.4l-1.4-1.3C5.6 14.5 3 12.1 3 8.9A4.9 4.9 0 0 1 7.9 4c1.6 0 3.1.7 4.1 2 1-1.3 2.5-2 4.1-2A4.9 4.9 0 0 1 21 8.9c0 3.2-2.6 5.6-7.6 10.2L12 20.4z" }
                },
                "alert" => rsx! {
                    circle { cx: "12", cy: "12", r: "9" }
                    path { d: "M12 7.5v5.2" }
                    circle { cx: "12", cy: "16.3", r: "1.1", fill: "currentColor", stroke: "none" }
                },
                "restore" => rsx! {
                    path { d: "M4 5v5h5" }
                    path { d: "M5 10a8 8 0 1 1 1.8 8.4" }
                },
                "redo" => rsx! {
                    path { d: "M20 5v5h-5" }
                    path { d: "M19 10a8 8 0 1 0-1.8 8.4" }
                },
                "shuffle" => rsx! {
                    path { d: "M18 2l4 4-4 4" }
                    path { d: "M18 14l4 4-4 4" }
                    path { d: "M2 18h1.97a4 4 0 0 0 3.3-1.7l5.46-8.6A4 4 0 0 1 16.03 6H22" }
                    path { d: "M2 6h1.97a4 4 0 0 1 3.6 2.2" }
                    path { d: "M22 18h-5.97a4 4 0 0 1-3.3-1.8l-.36-.45" }
                },
                "lock" => rsx! {
                    rect { x: "5.5", y: "10.5", width: "13", height: "9.5", rx: "2.6" }
                    path { d: "M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5" }
                },
                "graph" => rsx! {
                    circle { cx: "6", cy: "6", r: "2.2" }
                    circle { cx: "6", cy: "18", r: "2.2" }
                    circle { cx: "17.5", cy: "12", r: "2.6" }
                    path { d: "M8.1 6.6l7 4.6M8.1 17.4l7-4.6M6 8.2v7.6" }
                },
                "arrow-right" => rsx! { path { d: "M4.5 12h15M13.5 6l6 6-6 6" } },
                "user" => rsx! {
                    circle { cx: "12", cy: "8", r: "3.6" }
                    path { d: "M4.5 20c1.2-3.6 4-5.4 7.5-5.4s6.3 1.8 7.5 5.4" }
                },
                "arrow-left" => rsx! { path { d: "M19.5 12h-15M10.5 6l-6 6 6 6" } },
                "language" => rsx! {
                    circle { cx: "12", cy: "12", r: "8.5" }
                    path { d: "M3.5 12h17" }
                    path { d: "M12 3.5c2.6 2.3 4 5.2 4 8.5s-1.4 6.2-4 8.5c-2.6-2.3-4-5.2-4-8.5s1.4-6.2 4-8.5z" }
                },
                "settings" => rsx! {
                    path { d: "M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1" }
                    circle { cx: "15", cy: "7", r: "2" }
                    circle { cx: "9", cy: "12", r: "2" }
                    circle { cx: "17", cy: "17", r: "2" }
                },
                "download" => rsx! {
                    path { d: "M12 4v10.5M7.6 10.4L12 14.8l4.4-4.4" }
                    path { d: "M5 19.2h14" }
                },
                "zen" => rsx! {
                    path { d: "M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15" }
                },
                "external" => rsx! {
                    path { d: "M13.5 5H19v5.5" }
                    path { d: "M19 5l-8 8" }
                    path { d: "M10.5 6.5H7a2 2 0 0 0-2 2V17a2 2 0 0 0 2 2h8.5a2 2 0 0 0 2-2v-3.5" }
                },
                "chevron-up" => rsx! { path { d: "M6 15l6-6 6 6" } },
                "chevron-down" => rsx! { path { d: "M6 9l6 6 6-6" } },
                "chevron-left" => rsx! { path { d: "M15 6l-6 6 6 6" } },
                "chevron-right" => rsx! { path { d: "M9 6l6 6-6 6" } },
                "chevrons-left" => rsx! { path { d: "M11.5 6l-6 6 6 6M18.5 6l-6 6 6 6" } },
                "chevrons-right" => rsx! { path { d: "M12.5 6l6 6-6 6M5.5 6l6 6 6 6" } },
                "palette" => rsx! {
                    path { d: "M12 3.2a8.8 8.8 0 1 0 0 17.6c1.4 0 2.2-.9 2.2-2 0-.7-.4-1.2-.8-1.7-.3-.4-.6-.8-.6-1.3 0-.9.8-1.6 1.8-1.6h1.6a4.6 4.6 0 0 0 4.6-4.6c0-3.6-3.9-6.4-8.8-6.4z" }
                    circle { cx: "7.6", cy: "11", r: "1" }
                    circle { cx: "10.2", cy: "7.2", r: "1" }
                    circle { cx: "14.6", cy: "7.4", r: "1" }
                    circle { cx: "17.2", cy: "11", r: "1" }
                },
                "cloud" => rsx! {
                    path { d: "M7 18.5h10.2a3.8 3.8 0 0 0 .6-7.55A5.6 5.6 0 0 0 7.2 9.4 4.6 4.6 0 0 0 7 18.5z" }
                },
                "folder" => rsx! {
                    path { d: "M3.5 7.4A1.9 1.9 0 0 1 5.4 5.5h4l2 2h7.2a1.9 1.9 0 0 1 1.9 1.9v8.2a1.9 1.9 0 0 1-1.9 1.9H5.4a1.9 1.9 0 0 1-1.9-1.9V7.4z" }
                },
                "globe" => rsx! {
                    circle { cx: "12", cy: "12", r: "8.5" }
                    path { d: "M3.6 12h16.8M12 3.5c2.4 2.3 3.6 5.2 3.6 8.5s-1.2 6.2-3.6 8.5c-2.4-2.3-3.6-5.2-3.6-8.5S9.6 5.8 12 3.5z" }
                },
                "shield" => rsx! {
                    path { d: "M12 3l7 2.7v5.5c0 4.3-2.8 7.7-7 9.6-4.2-1.9-7-5.3-7-9.6V5.7L12 3z" }
                    path { d: "M9 12.2l2.1 2.1 4-4.2" }
                },
                "image" => rsx! {
                    rect { x: "3.5", y: "4.5", width: "17", height: "15", rx: "3" }
                    circle { cx: "8.5", cy: "9.5", r: "1.5" }
                    path { d: "M4 17l4.5-4.5 3.2 3.2 2.6-2.6L20 18.5" }
                },
                "indent-increase" => rsx! {
                    path { d: "M11 6h10M11 12h10M11 18h10M3 6h5M3 18h5" }
                    path { d: "M3 9.5L6.5 12 3 14.5" }
                },
                "indent-decrease" => rsx! {
                    path { d: "M11 6h10M11 12h10M11 18h10M3 6h5M3 18h5" }
                    path { d: "M6.5 9.5L3 12l3.5 2.5" }
                },
                "edge-straight" => rsx! {
                    path { d: "M6 18L18 6" }
                    circle { cx: "5", cy: "19", r: "1.8" }
                    circle { cx: "19", cy: "5", r: "1.8" }
                },
                "edge-curved" => rsx! {
                    path { d: "M5.5 18.5C8 8 16 16 18.5 5.5" }
                    circle { cx: "5", cy: "19", r: "1.8" }
                    circle { cx: "19", cy: "5", r: "1.8" }
                },
                _ => rsx! { circle { cx: "12", cy: "12", r: "4" } },
            }}
        }
    }
}
