use std::path::Path;
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    pub release_url: String,
}
pub fn check_with_source<F>(
    enabled: bool,
    current_version: &str,
    state_dir: &Path,
    source: F,
) -> Result<Option<AvailableUpdate>, String>
where
    F: FnOnce() -> Result<String, String>,
{
    if !enabled {
        return Ok(None);
    }
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        draft: bool,
        prerelease: bool,
    }
    let current = semver::Version::parse(current_version.trim_start_matches('v'))
        .map_err(|e| format!("invalid current version: {e}"))?;
    let release: Release =
        serde_json::from_str(&source()?).map_err(|e| format!("invalid release response: {e}"))?;
    let latest = semver::Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name),
    )
    .map_err(|e| format!("invalid release version: {e}"))?;
    if release.draft || release.prerelease || !latest.pre.is_empty() || latest <= current {
        return Ok(None);
    }
    match std::fs::read_to_string(state_dir.join("update-notice.json")) {
        Ok(content) => {
            let shown: String = serde_json::from_str(&content)
                .map_err(|e| format!("invalid update notice state: {e}"))?;
            if shown == latest.to_string() {
                return Ok(None);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read update notice state: {e}")),
    }
    Ok(Some(AvailableUpdate {
        version: latest.to_string(),
        release_url: "https://github.com/Nalongur/NaCL/releases/latest".into(),
    }))
}
/// Call only after the user-facing update notice is displayed.
pub fn mark_update_shown(state_dir: &Path, version: &str) -> Result<(), String> {
    use std::io::Write;
    let parsed = semver::Version::parse(version).map_err(|e| format!("invalid version: {e}"))?;
    std::fs::create_dir_all(state_dir)
        .map_err(|e| format!("cannot create update state directory: {e}"))?;
    let mut temp = tempfile::NamedTempFile::new_in(state_dir)
        .map_err(|e| format!("cannot create update state: {e}"))?;
    serde_json::to_writer(&mut temp, &parsed.to_string())
        .map_err(|e| format!("cannot serialize update state: {e}"))?;
    temp.flush()
        .map_err(|e| format!("cannot flush update state: {e}"))?;
    temp.persist(state_dir.join("update-notice.json"))
        .map_err(|e| format!("cannot save update state: {}", e.error))?;
    Ok(())
}

/// Blocking network request; run off the UI thread, at most once per startup.
pub fn check_for_updates(
    enabled: bool,
    current_version: &str,
    state_dir: &Path,
) -> Result<Option<AvailableUpdate>, String> {
    check_with_source(enabled, current_version, state_dir, || {
        use std::io::Read;
        let client = reqwest::blocking::Client::builder()
            .user_agent(format!("NaCL/{}", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("cannot create update client: {e}"))?;
        let response = client
            .get("https://api.github.com/repos/Nalongur/NaCL/releases/latest")
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("update request failed: {e}"))?;
        let mut body = String::new();
        response
            .take(1_048_577)
            .read_to_string(&mut body)
            .map_err(|e| format!("cannot read update response: {e}"))?;
        if body.len() > 1_048_576 {
            return Err("update response is too large".into());
        }
        Ok(body)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_stable_release_uses_semver_and_trusted_link() {
        let dir = tempfile::tempdir().unwrap();
        let release = r#"{"tag_name":"v0.10.0","draft":false,"prerelease":false,"html_url":"https://evil.invalid"}"#;
        let update = check_with_source(true, "0.9.0", dir.path(), || Ok(release.into()))
            .unwrap()
            .unwrap();
        assert_eq!(update.version, "0.10.0");
        assert_eq!(
            update.release_url,
            "https://github.com/Nalongur/NaCL/releases/latest"
        );
    }
    #[test]
    fn only_acknowledged_release_is_suppressed_across_checks() {
        let dir = tempfile::tempdir().unwrap();
        let release = || Ok(r#"{"tag_name":"v1.0.0","draft":false,"prerelease":false}"#.into());
        assert!(check_with_source(true, "0.5.0", dir.path(), release)
            .unwrap()
            .is_some());
        assert!(check_with_source(true, "0.5.0", dir.path(), release)
            .unwrap()
            .is_some());
        mark_update_shown(dir.path(), "1.0.0").unwrap();
        assert!(check_with_source(true, "0.5.0", dir.path(), release)
            .unwrap()
            .is_none());
    }
    #[test]
    fn ignores_prereleases_and_versions_not_newer() {
        let dir = tempfile::tempdir().unwrap();
        for release in [
            r#"{"tag_name":"v1.0.0-rc.1","draft":false,"prerelease":true}"#,
            r#"{"tag_name":"v0.5.0","draft":false,"prerelease":false}"#,
            r#"{"tag_name":"v0.4.9","draft":false,"prerelease":false}"#,
        ] {
            assert!(
                check_with_source(true, "0.5.0", dir.path(), || Ok(release.into()))
                    .unwrap()
                    .is_none()
            );
        }
    }
    #[test]
    fn source_failure_is_reported_without_writing_state() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_with_source(true, "0.5.0", dir.path(), || Err("offline".into())).is_err());
        assert!(!dir.path().join("update-notice.json").exists());
    }
    #[test]
    fn disabled_check_does_not_contact_source() {
        let dir = tempfile::tempdir().unwrap();
        let result = check_with_source(false, "0.5.0", dir.path(), || -> Result<String, String> {
            panic!("network must not be used")
        });
        assert!(result.unwrap().is_none());
    }
}
