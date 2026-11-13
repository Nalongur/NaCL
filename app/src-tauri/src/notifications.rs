//! System notification delivery. Failures must not change the task's result.
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// Deliver only when the current saved setting permits it.
/// Callers should log or ignore an error without replacing the task's own result.
pub fn notify(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    let paths = launcher_core::data::AppPaths::resolve().map_err(|e| e.to_string())?;
    let settings =
        launcher_core::data::load_or_create_settings(&paths).map_err(|e| e.to_string())?;
    notify_if_enabled(settings.notifications, || {
        app.notification()
            .builder()
            .title(title)
            .body(body)
            .show()
            .map_err(|e| e.to_string())
    })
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
