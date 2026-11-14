//! System notification delivery. Failures must not change the task's result.
use tauri::AppHandle;
#[cfg(not(windows))]
use tauri_plugin_notification::NotificationExt;

/// Deliver only when the current saved setting permits it.
/// Callers should log or ignore an error without replacing the task's own result.
pub fn notify(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    let paths = launcher_core::data::AppPaths::resolve().map_err(|e| e.to_string())?;
    let settings =
        launcher_core::data::load_or_create_settings(&paths).map_err(|e| e.to_string())?;
    notify_if_enabled(settings.notifications, || {
        send_platform_notification(app, title, body)
    })
}

#[cfg(windows)]
fn windows_app_id<'a>(executable: &std::path::Path, identifier: &'a str) -> &'a str {
    let directory = executable.parent().unwrap_or_else(|| std::path::Path::new(""));
    if directory.ends_with(std::path::Path::new("target").join("debug"))
        || directory.ends_with(std::path::Path::new("target").join("release"))
    {
        tauri_winrt_notification::Toast::POWERSHELL_APP_ID
    } else {
        identifier
    }
}

#[cfg(windows)]
fn send_platform_notification(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    let executable = tauri::utils::platform::current_exe().map_err(|e| e.to_string())?;
    let identifier = windows_app_id(&executable, &app.config().identifier);
    tauri_winrt_notification::Toast::new(identifier)
        .title(title)
        .text1("")
        .text2(body)
        .sound(None)
        .duration(tauri_winrt_notification::Duration::Short)
        .show()
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn send_platform_notification(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    app.notification().builder().title(title).body(body).show().map_err(|e| e.to_string())
}

/// The callback is the platform adapter; a disabled notification never calls it.
pub fn notify_if_enabled<F>(enabled: bool, deliver: F) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String>,
{
    if enabled {
        deliver()
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn windows_identity_matches_plugin_development_and_portable_paths() {
        use std::path::Path;
        use tauri_winrt_notification::Toast;
        assert_eq!(windows_app_id(Path::new(r"C:\work\app\target\debug\nacl.exe"), "com.nacraft.launcher"), Toast::POWERSHELL_APP_ID);
        assert_eq!(windows_app_id(Path::new(r"C:\work\app\target\release\nacl.exe"), "com.nacraft.launcher"), Toast::POWERSHELL_APP_ID);
        assert_eq!(windows_app_id(Path::new(r"C:\portable\nacl.exe"), "com.nacraft.launcher"), "com.nacraft.launcher");
    }
    #[test]
    fn disabled_does_not_deliver() {
        assert!(notify_if_enabled(false, || panic!("notification must not be sent")).is_ok());
    }
    #[test]
    fn delivery_failure_is_reported() {
        assert_eq!(
            notify_if_enabled(true, || Err("denied".into())).unwrap_err(),
            "denied"
        );
    }
}
