use tauri::WindowEvent;

/// All main-window close entry points use the currently persisted preference.
pub fn handle_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        let settings = launcher_core::data::AppPaths::resolve()
            .and_then(|paths| launcher_core::data::load_or_create_settings(&paths));
        match settings {
            Ok(settings) if settings.close_behavior == launcher_core::data::CloseBehavior::Minimize => {
                api.prevent_close();
                if window.minimize().is_err() {
                    let _ = launcher_core::logs::append_launcher_log("warn", "无法最小化主窗口");
                }
            }
            Err(_) => {
                let _ = launcher_core::logs::append_launcher_log("warn", "无法读取关闭偏好，按退出处理");
            }
            _ => {}
        }
    }
}
