use std::time::Duration;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const MAIN_WINDOW: &str = "main";
const TRAY_ID: &str = "main-tray";

/// Adds the system tray icon with its show/quit menu and watches the main
/// window so minimizing it moves it to the tray instead of the taskbar.
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(
        app,
        "tray-show",
        super_todo_core::tr("显示主窗口", "Show Super Todo"),
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        "tray-quit",
        super_todo_core::tr("退出 Super Todo", "Quit Super Todo"),
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?)
        .tooltip("Super Todo")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_main(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // Linux trays open the menu on click instead of sending this event.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    watch_minimize(app);
    Ok(())
}

/// Moves the main window out of the taskbar and Dock into the tray. The
/// window is hidden rather than closed so the tray can bring it back.
pub fn hide_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if window.hide().is_ok() {
        // Keep only the tray icon while hidden, like a menu bar app.
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

/// Brings the main window back from the tray.
pub fn show_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Minimizing is not reported as a window event on every desktop platform
/// (macOS emits none), so the window state is checked a few times a second.
fn watch_minimize(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut in_tray = false;
        loop {
            tick.tick().await;
            let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
                continue;
            };
            let minimized = window.is_minimized().unwrap_or(false);
            if minimized && !in_tray {
                hide_main(&app);
                in_tray = true;
            } else if !minimized {
                in_tray = false;
            }
        }
    });
}
