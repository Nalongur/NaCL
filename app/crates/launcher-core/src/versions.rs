use crate::data::{AppPaths, DataError};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Debug, Clone, Deserialize)]
struct MojangManifest {
    latest: LatestVersions,
    versions: Vec<MinecraftVersion>,
}

#[derive(Debug, Clone, Deserialize)]
struct LatestVersions {
    release: String,
    snapshot: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MinecraftVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub version_type: String,
    pub url: String,
    pub release_time: String,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub compliance_level: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionCatalog {
    pub latest_release: String,
    pub latest_snapshot: String,
    pub versions: Vec<MinecraftVersion>,
    pub source: CatalogSource,
    pub refreshed_epoch_ms: u128,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogSource {
    Network,
    Cache,
}

#[derive(Debug)]
pub enum VersionError {
    Data(DataError),
    Network(reqwest::Error),
    HttpStatus(reqwest::StatusCode),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidManifest {
        path: Option<PathBuf>,
        source: serde_json::Error,
    },
}

impl fmt::Display for VersionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(error) => error.fmt(formatter),
            Self::Network(error) => write!(formatter, "连接 Mojang 版本服务失败：{error}"),
            Self::HttpStatus(status) => write!(formatter, "Mojang 版本服务返回 HTTP {status}"),
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
            Self::InvalidManifest { path, source } => {
                if let Some(path) = path {
                    write!(formatter, "版本清单 {} 无效：{source}", path.display())
                } else {
                    write!(formatter, "Mojang 返回的版本清单无效：{source}")
                }
            }
        }
    }
}

impl std::error::Error for VersionError {}

impl From<DataError> for VersionError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

pub fn load_version_catalog(force_refresh: bool) -> Result<VersionCatalog, VersionError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    load_version_catalog_in(&paths, force_refresh)
}

pub(crate) fn load_version_catalog_in(
    paths: &AppPaths,
    force_refresh: bool,
) -> Result<VersionCatalog, VersionError> {
    let cache_path = paths.manifests_dir.join("version_manifest_v2.json");

    load_cached_catalog(&cache_path, force_refresh, fetch_manifest)
}

fn load_cached_catalog(
    cache_path: &Path,
    force_refresh: bool,
    fetch: impl FnOnce() -> Result<String, VersionError>,
) -> Result<VersionCatalog, VersionError> {
    if !force_refresh && cache_is_fresh(cache_path, Duration::from_secs(30 * 60)) {
        if let Ok(catalog) = read_catalog(cache_path, CatalogSource::Cache) {
            return Ok(catalog);
        }
    }

    let response = fetch().and_then(|contents| {
        parse_manifest(&contents, None, CatalogSource::Network).map(|parsed| (contents, parsed))
    });
    let (contents, parsed) = match response {
        Ok(valid) => valid,
        Err(error) => return read_catalog(cache_path, CatalogSource::Cache).map_err(|_| error),
    };
    // Preserve the previous catalog until the complete validated response is on disk.
    let save = || -> io::Result<()> {
        let parent = cache_path.parent().expect("catalog path has a parent");
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        pending.write_all(contents.as_bytes())?;
        pending.as_file().sync_all()?;
        pending.persist(cache_path).map_err(|e| e.error)?;
        Ok(())
    };
    save().map_err(|e| io_error("写入版本清单缓存", cache_path, e))?;
    Ok(parsed)
}

fn fetch_manifest() -> Result<String, VersionError> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(crate::USER_AGENT)
        .build()
        .map_err(VersionError::Network)?;
    let response = client
        .get(VERSION_MANIFEST_URL)
        .send()
        .map_err(VersionError::Network)?;
    if !response.status().is_success() {
        return Err(VersionError::HttpStatus(response.status()));
    }
    response.text().map_err(VersionError::Network)
}

fn read_catalog(path: &Path, source: CatalogSource) -> Result<VersionCatalog, VersionError> {
    let contents =
        fs::read_to_string(path).map_err(|error| io_error("读取版本清单缓存", path, error))?;
    parse_manifest(&contents, Some(path.to_path_buf()), source)
}

fn parse_manifest(
    contents: &str,
    path: Option<PathBuf>,
    source: CatalogSource,
) -> Result<VersionCatalog, VersionError> {
    let manifest: MojangManifest = serde_json::from_str(contents)
        .and_then(|manifest: MojangManifest| {
            if manifest.latest.release.trim().is_empty()
                || !manifest
                    .versions
                    .iter()
                    .any(|entry| entry.id == manifest.latest.release)
            {
                return Err(<serde_json::Error as serde::de::Error>::custom(
                    "版本列表缺少最新正式版",
                ));
            }
            Ok(manifest)
        })
        .map_err(|source| VersionError::InvalidManifest { path, source })?;
    Ok(VersionCatalog {
        latest_release: manifest.latest.release,
        latest_snapshot: manifest.latest.snapshot,
        versions: manifest.versions,
        source,
        refreshed_epoch_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis()),
    })
}

fn cache_is_fresh(path: &Path, maximum_age: Duration) -> bool {
    path.metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age <= maximum_age)
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> VersionError {
    VersionError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::{load_cached_catalog, parse_manifest, CatalogSource, VersionError};
    use std::fs;

    const VALID: &str = r#"{"latest":{"release":"1.21.1","snapshot":"1.21.1"},
        "versions":[{"id":"1.21.1","type":"release","url":"https://example.invalid/v",
        "releaseTime":"2024-08-08"}]}"#;

    #[test]
    fn repairs_truncated_fresh_cache_and_reuses_valid_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("versions.json");
        fs::write(&path, "{").unwrap();
        let loaded = load_cached_catalog(&path, false, || Ok(VALID.to_owned())).unwrap();
        assert!(matches!(loaded.source, CatalogSource::Network));
        assert_eq!(fs::read_to_string(&path).unwrap(), VALID);
        let cached = load_cached_catalog(&path, false, || panic!("unexpected fetch")).unwrap();
        assert!(matches!(cached.source, CatalogSource::Cache));
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn invalid_refresh_preserves_last_valid_catalog_and_reports_missing_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("versions.json");
        fs::write(&path, VALID).unwrap();
        for bad in [
            "<html>",
            r#"{"latest":{"release":"x","snapshot":"x"},"versions":[]}"#,
        ] {
            let cached = load_cached_catalog(&path, true, || Ok(bad.to_owned())).unwrap();
            assert!(matches!(cached.source, CatalogSource::Cache));
            assert_eq!(fs::read_to_string(&path).unwrap(), VALID);
        }
        let offline = || Err(VersionError::HttpStatus(reqwest::StatusCode::BAD_GATEWAY));
        assert!(load_cached_catalog(&path, true, offline).is_ok());
        fs::write(&path, "{").unwrap();
        assert!(matches!(
            load_cached_catalog(&path, false, offline),
            Err(VersionError::HttpStatus(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    }

    #[test]
    fn failed_catalog_persist_cleans_only_its_own_temporary_file() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("versions.json");
        fs::create_dir(&path).unwrap();
        assert!(matches!(
            load_cached_catalog(&path, true, || Ok(VALID.to_owned())),
            Err(VersionError::Io { .. })
        ));
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn parses_official_manifest_shape() {
        let catalog = parse_manifest(
            r#"{
              "latest": {"release": "1.21.1", "snapshot": "24w33a"},
              "versions": [{
                "id": "1.21.1",
                "type": "release",
                "url": "https://example.invalid/1.21.1.json",
                "releaseTime": "2024-08-08T12:00:00+00:00",
                "sha1": "abc",
                "complianceLevel": 1
              }]
            }"#,
            None,
            CatalogSource::Network,
        )
        .expect("manifest should parse");
        assert_eq!(catalog.latest_release, "1.21.1");
        assert_eq!(catalog.versions[0].version_type, "release");
    }
}
