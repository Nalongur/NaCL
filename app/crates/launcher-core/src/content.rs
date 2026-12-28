use crate::data::{load_or_create_download_settings, AppPaths, DataError};
use crate::downloader::{self, DownloadControl, DownloadOptions, DownloadRequest};
use crate::installer::{
    self, InstallControl, InstallError, InstallInstanceRequest, InstallProgress,
};
use crate::instance::{self, GameLoader, InstanceConfig, InstanceError};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{self, Cursor, Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;
use uuid::Uuid;

const CONTENT_SCHEMA_VERSION: u32 = 1;
const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const FABRIC_NESTED_MAX_DEPTH: usize = 8;
const FABRIC_NESTED_MAX_ENTRIES: usize = 256;
const FABRIC_NESTED_MAX_JAR_SIZE: u64 = 64 * 1024 * 1024;
const FABRIC_NESTED_MAX_TOTAL_SIZE: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    Mod,
    Resourcepack,
    Shader,
    Datapack,
    Modpack,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchContentRequest {
    pub query: String,
    pub kind: ContentKind,
    pub game_version: String,
    pub loader: Option<GameLoader>,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "default_search_limit")]
    pub limit: u8,
}

fn default_search_limit() -> u8 {
    20
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentSearchPage {
    pub hits: Vec<ContentProject>,
    pub offset: u32,
    pub limit: u8,
    pub total_hits: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct ContentProject {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub date_modified: String,
    pub project_type: ContentKind,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub versions: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct ContentVersion {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub version_type: String,
    pub date_published: String,
    pub downloads: u64,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<VersionDependency>,
    pub files: Vec<VersionFile>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase", deserialize = "snake_case"))]
pub struct VersionDependency {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub file_name: Option<String>,
    pub dependency_type: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionFile {
    pub hashes: HashMap<String, String>,
    pub url: String,
    pub filename: String,
    pub primary: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallContentRequest {
    pub instance_id: String,
    pub version_id: String,
    pub kind: ContentKind,
    #[serde(default)]
    pub world_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentActionRequest {
    pub instance_id: String,
    pub item_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentBatchActionRequest {
    pub instance_id: String,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentUpdateRequest {
    pub instance_id: String,
    pub items: HashMap<String, UpdateSelection>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSelection {
    pub installed: String,
    pub target: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportLocalContentRequest {
    pub instance_id: String,
    pub source_path: PathBuf,
    pub kind: ContentKind,
    #[serde(default)]
    pub world_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentUpdate {
    pub item_id: String,
    pub version_id: String,
    pub version_number: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallModpackRequest {
    pub name: String,
    pub version_id: Option<String>,
    pub local_path: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModpackIndex {
    format_version: u32,
    game: String,
    version_id: String,
    name: String,
    summary: Option<String>,
    files: Vec<ModpackFile>,
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModpackFile {
    path: String,
    hashes: HashMap<String, String>,
    env: Option<ModpackEnvironment>,
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
}

#[derive(Debug, Deserialize, Serialize)]
struct ModpackEnvironment {
    client: String,
    server: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedContent {
    pub id: String,
    pub kind: ContentKind,
    pub source: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub name: String,
    pub file_name: String,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: u64,
    pub enabled: bool,
    pub managed: bool,
    pub installed_epoch_ms: u128,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub required_versions: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub mod_metadata: Option<ModMetadata>,
    #[serde(default)]
    pub diagnostics: Vec<String>,
    #[serde(default)]
    pub world_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInfo {
    pub name: String,
    pub datapack_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMetadata {
    pub format: String,
    pub mod_ids: Vec<String>,
    #[serde(default, skip)]
    pub provided_mod_ids: Vec<String>,
    pub name: String,
    pub version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub dependencies: Vec<ModDependency>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModDependency {
    pub id: String,
    pub requirement: String,
    pub mandatory: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ContentManifest {
    schema_version: u32,
    items: Vec<ManagedContent>,
}

impl Default for ContentManifest {
    fn default() -> Self {
        Self {
            schema_version: CONTENT_SCHEMA_VERSION,
            items: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum ContentError {
    Data(DataError),
    Instance(InstanceError),
    Installer(InstallError),
    InstanceNotFound(String),
    ItemNotFound(String),
    Network(String),
    InvalidResponse(String),
    Incompatible(String),
    UnsafePath(String),
    ChecksumMismatch(String),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidManifest {
        path: PathBuf,
        source: serde_json::Error,
    },
    Archive(String),
    Cancelled,
}

impl fmt::Display for ContentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(error) => error.fmt(formatter),
            Self::Instance(error) => error.fmt(formatter),
            Self::Installer(error) => error.fmt(formatter),
            Self::InstanceNotFound(id) => write!(formatter, "找不到实例 {id}"),
            Self::ItemNotFound(id) => write!(formatter, "找不到内容项目 {id}"),
            Self::Network(message) => write!(formatter, "社区内容请求失败：{message}"),
            Self::InvalidResponse(message) => write!(formatter, "社区内容响应无效：{message}"),
            Self::Incompatible(message) => write!(formatter, "内容不兼容：{message}"),
            Self::UnsafePath(path) => write!(formatter, "内容路径不安全：{path}"),
            Self::ChecksumMismatch(file) => write!(formatter, "内容文件校验失败：{file}"),
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
            Self::InvalidManifest { path, source } => {
                write!(formatter, "内容清单 {} 无效：{source}", path.display())
            }
            Self::Archive(message) => write!(formatter, "整合包无效：{message}"),
            Self::Cancelled => write!(formatter, "内容操作已取消"),
        }
    }
}

impl std::error::Error for ContentError {}

impl From<DataError> for ContentError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

impl From<InstanceError> for ContentError {
    fn from(error: InstanceError) -> Self {
        Self::Instance(error)
    }
}

impl From<InstallError> for ContentError {
    fn from(error: InstallError) -> Self {
        Self::Installer(error)
    }
}

pub fn search_content(request: SearchContentRequest) -> Result<ContentSearchPage, ContentError> {
    let project_type = if request.kind == ContentKind::Datapack {
        "mod"
    } else {
        kind_name(request.kind)
    };
    let mut facets = vec![vec![format!("project_type:{project_type}")]];
    if request.kind == ContentKind::Datapack {
        facets.push(vec!["categories:datapack".to_string()]);
    }
    if !request.game_version.is_empty() {
        facets.push(vec![format!("versions:{}", request.game_version)]);
    }
    if request.kind == ContentKind::Mod {
        if let Some(loader) = request
            .loader
            .filter(|loader| *loader != GameLoader::Vanilla)
        {
            facets.push(vec![format!("categories:{}", loader_name(loader))]);
        }
    }
    let limit = request.limit.clamp(1, 100);
    let response = client()?
        .get(format!("{MODRINTH_API}/search"))
        .query(&[
            ("query", request.query),
            (
                "facets",
                serde_json::to_string(&facets)
                    .map_err(|error| ContentError::InvalidResponse(error.to_string()))?,
            ),
            ("index", "relevance".to_string()),
            ("offset", request.offset.to_string()),
            ("limit", limit.to_string()),
        ])
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| ContentError::Network(error.to_string()))?;
    #[derive(Deserialize)]
    struct SearchResponse {
        hits: Vec<ContentProject>,
        offset: u32,
        limit: u8,
        total_hits: u32,
    }
    let response: SearchResponse = response
        .json()
        .map_err(|error| ContentError::InvalidResponse(error.to_string()))?;
    Ok(ContentSearchPage {
        hits: response.hits,
        offset: response.offset,
        limit: response.limit,
        total_hits: response.total_hits,
    })
}

pub fn list_project_versions(
    project_id: &str,
    game_version: &str,
    loader: Option<GameLoader>,
    kind: ContentKind,
) -> Result<Vec<ContentVersion>, ContentError> {
    let mut query = vec![("include_changelog", "false".to_string())];
    if !game_version.is_empty() {
        query.push((
            "game_versions",
            serde_json::to_string(&vec![game_version])
                .map_err(|error| ContentError::InvalidResponse(error.to_string()))?,
        ));
    }
    if kind == ContentKind::Mod {
        if let Some(loader) = loader.filter(|loader| *loader != GameLoader::Vanilla) {
            query.push((
                "loaders",
                serde_json::to_string(&vec![loader_name(loader)])
                    .map_err(|error| ContentError::InvalidResponse(error.to_string()))?,
            ));
        }
    } else if kind == ContentKind::Datapack {
        query.push((
            "loaders",
            serde_json::to_string(&vec!["datapack"])
                .map_err(|error| ContentError::InvalidResponse(error.to_string()))?,
        ));
    }
    get_json_with_query(
        &format!("{MODRINTH_API}/project/{project_id}/version"),
        &query,
    )
}

pub fn list_instance_content(instance_id: &str) -> Result<Vec<ManagedContent>, ContentError> {
    let paths = paths()?;
    let instance = instance_by_id(&paths, instance_id)?;
    let root = instance.game_path(&paths)?;
    let mut manifest = load_manifest(&root)?;
    let managed_paths = manifest
        .items
        .iter()
        .map(|item| {
            (
                item.kind,
                item.world_name
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                item.file_name.to_ascii_lowercase(),
            )
        })
        .collect::<HashSet<_>>();
    for kind in [
        ContentKind::Mod,
        ContentKind::Resourcepack,
        ContentKind::Shader,
    ] {
        let directory = content_directory(&root, kind, None)?;
        if !directory.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&directory)
            .map_err(|source| io_error("读取实例内容目录", &directory, source))?
        {
            let entry =
                entry.map_err(|source| io_error("读取实例内容目录项", &directory, source))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !managed_paths.contains(&(kind, String::new(), name.to_ascii_lowercase())) {
                let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
                manifest.items.push(ManagedContent {
                    id: format!("local:{}:{}", kind_name(kind), stable_id(&name)),
                    kind,
                    source: "local".to_string(),
                    project_id: None,
                    version_id: None,
                    version_number: None,
                    name: name.clone(),
                    file_name: name,
                    sha1: None,
                    sha512: None,
                    size,
                    enabled: true,
                    managed: false,
                    installed_epoch_ms: 0,
                    dependencies: Vec::new(),
                    required_versions: Default::default(),
                    mod_metadata: None,
                    diagnostics: Vec::new(),
                    world_name: None,
                });
            }
        }
    }
    scan_world_datapacks(&root, &mut manifest)?;
    enrich_mod_diagnostics(&root, &instance, &mut manifest.items)?;
    Ok(manifest.items)
}

pub fn list_instance_worlds(instance_id: &str) -> Result<Vec<WorldInfo>, ContentError> {
    let paths = paths()?;
    let instance = instance_by_id(&paths, instance_id)?;
    let saves = instance.game_path(&paths)?.join("saves");
    if !saves.is_dir() {
        return Ok(Vec::new());
    }
    let mut worlds = Vec::new();
    for entry in fs::read_dir(&saves).map_err(|source| io_error("读取存档目录", &saves, source))?
    {
        let entry = entry.map_err(|source| io_error("读取存档目录项", &saves, source))?;
        let path = entry.path();
        if !path.is_dir() || !path.join("level.dat").is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if safe_file_name(&name).is_err() {
            continue;
        }
        let datapack_count = fs::read_dir(path.join("datapacks"))
            .map(|entries| entries.filter_map(Result::ok).count())
            .unwrap_or(0);
        worlds.push(WorldInfo {
            name,
            datapack_count,
        });
    }
    worlds.sort_by_cached_key(|world| world.name.to_ascii_lowercase());
    Ok(worlds)
}

fn scan_world_datapacks(root: &Path, manifest: &mut ContentManifest) -> Result<(), ContentError> {
    let saves = root.join("saves");
    if !saves.is_dir() {
        return Ok(());
    }
    let managed = manifest
        .items
        .iter()
        .filter(|item| item.kind == ContentKind::Datapack)
        .map(|item| {
            (
                item.world_name
                    .as_deref()
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                item.file_name.to_ascii_lowercase(),
            )
        })
        .collect::<HashSet<_>>();
    for world_entry in
        fs::read_dir(&saves).map_err(|source| io_error("读取存档目录", &saves, source))?
    {
        let world_entry =
            world_entry.map_err(|source| io_error("读取存档目录项", &saves, source))?;
        let world_path = world_entry.path();
        if !world_path.is_dir() || !world_path.join("level.dat").is_file() {
            continue;
        }
        let world_name = world_entry.file_name().to_string_lossy().into_owned();
        if safe_file_name(&world_name).is_err() {
            continue;
        }
        let directory = world_path.join("datapacks");
        if !directory.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&directory)
            .map_err(|source| io_error("读取数据包目录", &directory, source))?
        {
            let entry = entry.map_err(|source| io_error("读取数据包目录项", &directory, source))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if managed.contains(&(world_name.to_ascii_lowercase(), name.to_ascii_lowercase())) {
                continue;
            }
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            manifest.items.push(ManagedContent {
                id: format!(
                    "local:datapack:{}",
                    stable_id(&format!("{world_name}/{name}"))
                ),
                kind: ContentKind::Datapack,
                source: "local".to_string(),
                project_id: None,
                version_id: None,
                version_number: None,
                name: name.clone(),
                file_name: name,
                sha1: None,
                sha512: None,
                size,
                enabled: true,
                managed: false,
                installed_epoch_ms: 0,
                dependencies: Vec::new(),
                required_versions: Default::default(),
                mod_metadata: None,
                diagnostics: Vec::new(),
                world_name: Some(world_name.clone()),
            });
        }
    }
    Ok(())
}

pub fn install_content(
    request: InstallContentRequest,
) -> Result<Vec<ManagedContent>, ContentError> {
    let paths = paths()?;
    let instance = instance_by_id(&paths, &request.instance_id)?;
    install_in(&paths, &instance, &request)?;
    list_instance_content(&request.instance_id)
}

fn install_in(
    paths: &AppPaths,
    instance: &InstanceConfig,
    request: &InstallContentRequest,
) -> Result<(), ContentError> {
    if request.kind == ContentKind::Modpack {
        return Err(ContentError::Incompatible(
            "整合包必须创建新实例".to_string(),
        ));
    }
    let root = instance.game_path(paths)?;
    let mut manifest = load_manifest(&root)?;
    let selected: ContentVersion =
        get_json(&format!("{MODRINTH_API}/version/{}", request.version_id))?;
    ensure_compatible(&selected, instance, request.kind)?;
    let (mut resolved, enabled) = DependencyPlan::build(
        &selected,
        &manifest,
        request.kind,
        request.world_name.as_deref(),
        |dependency| fetch_dependency(dependency, instance, request.kind),
    )?;
    resolved.push(selected);

    let downloads = ContentDownloads::new(paths)?;
    for version in resolved {
        install_resolved_version(
            paths,
            &root,
            &downloads,
            &mut manifest,
            version,
            request,
            enabled,
        )?;
    }
    Ok(())
}

pub fn import_local_content(
    request: ImportLocalContentRequest,
) -> Result<Vec<ManagedContent>, ContentError> {
    if request.kind == ContentKind::Modpack {
        return Err(ContentError::Incompatible(
            "整合包必须创建新实例".to_string(),
        ));
    }
    let paths = paths()?;
    let instance = instance_by_id(&paths, &request.instance_id)?;
    if !request.source_path.is_file() {
        return Err(ContentError::InvalidResponse(
            "请选择一个本地内容文件".to_string(),
        ));
    }
    let file_name = request
        .source_path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| ContentError::UnsafePath(request.source_path.display().to_string()))?;
    let file_name = safe_file_name(file_name)?;
    let extension = Path::new(&file_name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if (request.kind == ContentKind::Mod && extension != "jar")
        || (request.kind != ContentKind::Mod && extension != "zip")
    {
        return Err(ContentError::Incompatible(match request.kind {
            ContentKind::Mod => "Mod 必须是 .jar 文件".to_string(),
            _ => "资源包、光影包和数据包必须是 .zip 文件".to_string(),
        }));
    }
    let root = instance.game_path(&paths)?;
    let destination_directory =
        content_directory(&root, request.kind, request.world_name.as_deref())?;
    fs::create_dir_all(&destination_directory)
        .map_err(|source| io_error("创建实例内容目录", &destination_directory, source))?;
    let destination = destination_directory.join(&file_name);
    if destination.exists() {
        return Err(ContentError::Incompatible(format!(
            "实例中已存在同名文件 {file_name}"
        )));
    }
    let mut manifest = load_manifest(&root)?;
    let staged = stage_content(&request.source_path, &destination_directory)?;
    let sha512 = file_hash::<Sha512>(staged.as_ref())?;
    if let Some(existing) = manifest.items.iter().find(|item| {
        item.kind == request.kind
            && item.world_name == request.world_name
            && (item.file_name.eq_ignore_ascii_case(&file_name) || item.sha512.as_ref() == Some(&sha512))
    }) {
        let action = if existing.enabled { "请先移除原条目再导入" } else { "请启用原条目或先移除再导入" };
        return Err(ContentError::Incompatible(format!(
            "已有同名或相同内容的文件 {}，{action}", existing.file_name
        )));
    }
    let sha1 = file_hash::<Sha1>(staged.as_ref())?;
    let size = fs::metadata(&staged)
        .map_err(|source| io_error("读取本地内容文件", staged.as_ref(), source))?
        .len();
    manifest.items.push(ManagedContent {
        id: format!(
            "local:{}:{}:{}",
            kind_name(request.kind),
            request.world_name.as_deref().unwrap_or_default(),
            stable_id(&sha512)
        ),
        kind: request.kind,
        source: "local".to_string(),
        project_id: None,
        version_id: None,
        version_number: None,
        name: file_name.clone(),
        file_name,
        sha1: Some(sha1),
        sha512: Some(sha512),
        size,
        enabled: true,
        managed: true,
        installed_epoch_ms: now_epoch_ms(),
        dependencies: Vec::new(),
        required_versions: Default::default(),
        mod_metadata: None,
        diagnostics: Vec::new(),
        world_name: request.world_name.clone(),
    });
    move_and_save(&root, &manifest, staged.as_ref(), &destination)?;
    list_instance_content(&request.instance_id)
}

pub fn check_content_updates(instance_id: &str) -> Result<Vec<ContentUpdate>, ContentError> {
    let paths = paths()?;
    let instance = instance_by_id(&paths, instance_id)?;
    let root = instance.game_path(&paths)?;
    let manifest = load_manifest(&root)?;
    updates_for(&manifest, None, |project, kind| {
        list_project_versions(project, &instance.game_version, Some(instance.loader.kind), kind)
    })
}

fn updates_for(
    manifest: &ContentManifest,
    selected: Option<&HashMap<String, UpdateSelection>>,
    mut lookup: impl FnMut(&str, ContentKind) -> Result<Vec<ContentVersion>, ContentError>,
) -> Result<Vec<ContentUpdate>, ContentError> {
    let mut updates = Vec::new();
    let mut matched = 0;
    let stale = || ContentError::Incompatible("安装内容或可用版本已变化，请重新检查更新".into());
    for item in manifest.items.iter().filter(|item| item.managed) {
        let selection = selected.and_then(|entries| entries.get(&item.id));
        if selected.is_some() && selection.is_none() {
            continue;
        }
        let (Some(project_id), Some(current_version_id)) = (&item.project_id, &item.version_id)
        else {
            continue;
        };
        if selection.is_some_and(|entry| entry.installed != *current_version_id) {
            return Err(stale());
        }
        matched += 1;
        let versions = lookup(project_id, item.kind)?;
        let latest = newer_version(&versions, current_version_id);
        if let Some(target) = selection.and_then(|entry| entry.target.as_ref()) {
            if latest.map(|version| &version.id) != Some(target) {
                return Err(stale());
            }
        }
        if let Some(latest) = latest {
            updates.push(ContentUpdate {
                item_id: item.id.clone(),
                version_id: latest.id.clone(),
                version_number: latest.version_number.clone(),
            });
        }
    }
    if selected.is_some_and(|entries| entries.len() != matched) {
        return Err(stale());
    }
    Ok(updates)
}

fn newer_version<'a>(versions: &'a [ContentVersion], installed: &str) -> Option<&'a ContentVersion> {
    use time::{format_description::well_known::Rfc3339, OffsetDateTime};

    let published = |v: &ContentVersion| OffsetDateTime::parse(&v.date_published, &Rfc3339).ok();
    let current = versions.iter().find(|v| v.id == installed)?;
    let since = published(current)?;
    versions
        .iter()
        .filter(|v| v.version_type == "release" || v.version_type == current.version_type)
        .filter_map(|v| Some((v, published(v)?)))
        .filter(|(_, date)| *date > since)
        .max_by_key(|(v, date)| (v.version_type == "release", *date))
        .map(|(v, _)| v)
}

pub fn install_modpack_controlled<F, C>(
    request: InstallModpackRequest,
    progress: F,
    control: C,
) -> Result<InstanceConfig, ContentError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    let paths = paths()?;
    let downloads = ContentDownloads::new(&paths)?;
    let archive_path = match (&request.version_id, &request.local_path) {
        (Some(version_id), None) => {
            let version: ContentVersion =
                get_json(&format!("{MODRINTH_API}/version/{version_id}"))?;
            let file = version
                .files
                .iter()
                .find(|file| file.primary && file.filename.ends_with(".mrpack"))
                .or_else(|| file_with_extension(&version.files, ".mrpack"))
                .ok_or_else(|| {
                    ContentError::InvalidResponse("版本没有 .mrpack 文件".to_string())
                })?;
            let destination = paths.downloads_dir.join("modpacks").join(format!(
                "{}-{}",
                version.id,
                safe_file_name(&file.filename)?
            ));
            let report = installer::transfer_reporter(
                &progress,
                installer::InstallStage::Metadata,
                &file.filename,
                0,
                1,
                0,
            );
            download_verified(&downloads, file, &destination, &control, &report)?;
            destination
        }
        (None, Some(path)) => {
            if !path.is_file()
                || path.extension().and_then(|value| value.to_str()) != Some("mrpack")
            {
                return Err(ContentError::InvalidResponse(
                    "请选择有效的 .mrpack 文件".to_string(),
                ));
            }
            path.clone()
        }
        _ => {
            return Err(ContentError::InvalidResponse(
                "必须且只能指定一个在线版本或本地整合包".to_string(),
            ))
        }
    };
    let index = read_modpack_index(&archive_path)?;
    validate_modpack_index(&index)?;
    let (loader, loader_version) = modpack_loader(&index)?;
    let name = if request.name.trim().is_empty() {
        index.name.clone()
    } else {
        request.name.trim().to_string()
    };

    let request = InstallInstanceRequest {
        name,
        version_id: index.dependencies["minecraft"].clone(),
        loader: Some(loader),
        loader_version,
    };
    let prepared = installer::prepare_install(&paths, &request, &progress, &control)?;
    let staging = tempfile::Builder::new()
        .prefix(".modpack-")
        .tempdir_in(&paths.minecraft_root)
        .map_err(|source| io_error("创建整合包暂存目录", &paths.minecraft_root, source))?;
    let cached = stage_modpack(
        &paths,
        &downloads,
        staging.path(),
        &archive_path,
        &index,
        &progress,
        &control,
    )?;
    installer::wait_for_control(&control)?;
    let instance = installer::publish_install(&paths, request, prepared, false)?;
    if let Err(error) = apply_modpack_archive(&paths, &instance, staging.path()) {
        let _ = instance::delete_instance_in(&paths, &instance.id);
        return Err(error);
    }
    for file in &cached {
        let _ = fs::remove_file(file);
    }
    installer::report_complete(&progress, &instance.name, cached.len());
    Ok(instance)
}

pub fn set_content_enabled(
    request: ContentActionRequest,
    enabled: bool,
) -> Result<Vec<ManagedContent>, ContentError> {
    set_content_enabled_batch(
        ContentBatchActionRequest {
            instance_id: request.instance_id,
            item_ids: vec![request.item_id],
        },
        enabled,
    )
}

pub fn remove_content(request: ContentActionRequest) -> Result<Vec<ManagedContent>, ContentError> {
    remove_content_batch(ContentBatchActionRequest {
        instance_id: request.instance_id,
        item_ids: vec![request.item_id],
    })
}

pub fn set_content_enabled_batch(
    request: ContentBatchActionRequest,
    enabled: bool,
) -> Result<Vec<ManagedContent>, ContentError> {
    change_content_batch(request, |root, manifest, id| {
        set_enabled_in(root, manifest, id, enabled)
    })
}

pub fn remove_content_batch(
    request: ContentBatchActionRequest,
) -> Result<Vec<ManagedContent>, ContentError> {
    change_content_batch(request, remove_in)
}

fn change_content_batch(
    request: ContentBatchActionRequest,
    change: impl Fn(&Path, &mut ContentManifest, &str) -> Result<(), ContentError>,
) -> Result<Vec<ManagedContent>, ContentError> {
    validate_batch(&request.item_ids)?;
    let paths = paths()?;
    let instance = instance_by_id(&paths, &request.instance_id)?;
    let root = instance.game_path(&paths)?;
    let mut manifest = load_manifest(&root)?;
    // Persist each completed move, but only scan worlds and inspect mods once.
    for id in &request.item_ids {
        change(&root, &mut manifest, id)?;
    }
    list_instance_content(&request.instance_id)
}

fn set_enabled_in(
    root: &Path,
    manifest: &mut ContentManifest,
    item_id: &str,
    enabled: bool,
) -> Result<(), ContentError> {
    let index = manifest
        .items
        .iter()
        .position(|item| item.id == item_id)
        .ok_or_else(|| ContentError::ItemNotFound(item_id.to_owned()))?;
    let item = &manifest.items[index];
    if !item.managed {
        return Err(ContentError::Incompatible(
            "请先将本地文件纳入 NaCL 管理".to_string(),
        ));
    }
    if item.enabled != enabled {
        let enabled_directory = content_directory(root, item.kind, item.world_name.as_deref())?;
        let disabled_directory = disabled_content_directory(root, item)?;
        let (from, to) = if enabled {
            (disabled_directory, enabled_directory)
        } else {
            (enabled_directory, disabled_directory)
        };
        let source = managed_file(&from, item)?
            .ok_or_else(|| ContentError::ItemNotFound(item.file_name.clone()))?;
        fs::create_dir_all(&to).map_err(|e| io_error("创建实例内容目录", &to, e))?;
        let destination = to.join(&item.file_name);
        manifest.items[index].enabled = enabled;
        if let Err(error) = move_and_save(root, manifest, &source, &destination) {
            manifest.items[index].enabled = !enabled;
            return Err(error);
        }
    }
    Ok(())
}

fn remove_in(root: &Path, manifest: &mut ContentManifest, item_id: &str) -> Result<(), ContentError> {
    let index = manifest
        .items
        .iter()
        .position(|item| item.id == item_id)
        .ok_or_else(|| ContentError::ItemNotFound(item_id.to_owned()))?;
    if !manifest.items[index].managed {
        return Err(ContentError::Incompatible(
            "未托管文件只能从实例目录手动删除".to_string(),
        ));
    }
    let item = &manifest.items[index];
    let directory = if item.enabled {
        content_directory(root, item.kind, item.world_name.as_deref())?
    } else {
        disabled_content_directory(root, item)?
    };
    let source = managed_file(&directory, item)?;
    let trash_dir = root.join(".nacl").join("trash");
    if source.is_some() {
        check_private_directory(root, &trash_dir)?;
        fs::create_dir_all(&trash_dir)
            .map_err(|error| io_error("创建内容回收目录", &trash_dir, error))?;
    }
    let item = manifest.items.remove(index);
    let result = if let Some(source) = source {
        let trash = trash_dir.join(format!("{}-{}", now_epoch_ms(), item.file_name));
        move_and_save(root, manifest, &source, &trash)
    } else {
        save_manifest(root, manifest)
    };
    if result.is_err() {
        manifest.items.insert(index, item);
    }
    result
}

fn move_and_save(
    root: &Path,
    manifest: &ContentManifest,
    source: &Path,
    destination: &Path,
) -> Result<(), ContentError> {
    move_to_vacant_path(source, destination)
        .map_err(|e| io_error("移动内容文件", source, e))?;
    if let Err(error) = save_manifest(root, manifest) {
        if let Err(rollback) = move_to_vacant_path(destination, source) {
            return Err(io_error("还原内容文件", destination, io::Error::new(
                rollback.kind(), format!("{error}，回滚失败：{rollback}，请保留此文件"),
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(windows)]
fn move_to_vacant_path(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    }
    let from = wide(source)?;
    let to = wide(destination)?;
    // SAFETY: both NUL-terminated buffers live through the call. No replace flag:
    // a file created by another program during rollback must survive.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn move_to_vacant_path(source: &Path, destination: &Path) -> io::Result<()> {
    match fs::symlink_metadata(destination) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::rename(source, destination),
        Err(e) => Err(e),
    }
}

pub fn update_content_batch(
    request: ContentUpdateRequest,
) -> Result<Vec<ManagedContent>, ContentError> {
    validate_batch_size(request.items.len())?;
    let paths = paths()?;
    let instance = instance_by_id(&paths, &request.instance_id)?;
    let manifest = load_manifest(&instance.game_path(&paths)?)?;
    let updates = updates_for(&manifest, Some(&request.items), |project, kind| {
        list_project_versions(project, &instance.game_version, Some(instance.loader.kind), kind)
    })?;
    for update in updates {
        let item = manifest.items.iter()
            .find(|item| item.id == update.item_id)
            .ok_or_else(|| ContentError::ItemNotFound(update.item_id.clone()))?;
        install_in(&paths, &instance, &InstallContentRequest {
            instance_id: request.instance_id.clone(),
            version_id: update.version_id,
            kind: item.kind,
            world_name: item.world_name.clone(),
        })?;
    }
    list_instance_content(&request.instance_id)
}

fn validate_batch_size(size: usize) -> Result<(), ContentError> {
    if !(1..=200).contains(&size) {
        return Err(ContentError::Incompatible(
            "批量操作必须包含 1–200 个项目".to_string(),
        ));
    }
    Ok(())
}

fn validate_batch(item_ids: &[String]) -> Result<(), ContentError> {
    validate_batch_size(item_ids.len())?;
    let unique = item_ids.iter().collect::<HashSet<_>>();
    if unique.len() != item_ids.len() {
        return Err(ContentError::Incompatible(
            "批量操作包含重复项目".to_string(),
        ));
    }
    Ok(())
}

fn fetch_dependency(
    dependency: &VersionDependency,
    instance: &InstanceConfig,
    kind: ContentKind,
) -> Result<ContentVersion, ContentError> {
    let version = if let Some(id) = &dependency.version_id {
        get_json(&format!("{MODRINTH_API}/version/{id}"))?
    } else if let Some(project) = &dependency.project_id {
        let versions = list_project_versions(
            project,
            &instance.game_version,
            Some(instance.loader.kind),
            kind,
        )?;
        versions
            .iter()
            .find(|v| v.version_type == "release")
            .or_else(|| versions.first())
            .cloned()
            .ok_or_else(|| ContentError::Incompatible(format!("缺少必需依赖 {project}")))?
    } else {
        return Err(ContentError::Incompatible(
            dependency
                .file_name
                .clone()
                .unwrap_or_else(|| "存在无法解析的必需依赖".to_string()),
        ));
    };
    ensure_compatible(&version, instance, kind)?;
    Ok(version)
}

struct DependencyPlan<'a> {
    installed: HashMap<&'a str, &'a ManagedContent>,
    visiting: HashSet<String>,
    resolved: Vec<ContentVersion>,
    active: bool,
}

impl<'a> DependencyPlan<'a> {
    fn build(
        selected: &ContentVersion,
        manifest: &'a ContentManifest,
        kind: ContentKind,
        world: Option<&str>,
        mut fetch: impl FnMut(&VersionDependency) -> Result<ContentVersion, ContentError>,
    ) -> Result<(Vec<ContentVersion>, bool), ContentError> {
        let installed: HashMap<_, _> = manifest
            .items
            .iter()
            .filter(|item| {
                item.kind == kind
                    && (kind != ContentKind::Datapack || item.world_name.as_deref() == world)
            })
            .filter_map(|item| Some((item.project_id.as_deref()?, item)))
            .collect();
        let active = installed
            .get(selected.project_id.as_str())
            .is_none_or(|item| item.enabled);
        let mut plan = Self {
            installed,
            visiting: HashSet::new(),
            resolved: Vec::new(),
            active,
        };
        plan.visit(selected, &mut fetch)?;
        for candidate in plan.resolved.iter().chain(std::iter::once(selected)) {
            for item in plan.installed.values().filter(|item| {
                item.enabled && item.project_id.as_deref() != Some(selected.project_id.as_str())
            }) {
                if let Some(required) = item.required_versions.get(&candidate.project_id) {
                    if required != &candidate.id {
                        return Err(ContentError::Incompatible(format!(
                            "{} 需要 {} 的版本 {required}，无法替换为 {}",
                            item.name, candidate.name, candidate.id
                        )));
                    }
                }
            }
        }
        // Only missing dependencies are installed. They inherit the selected project's state.
        Ok((plan.resolved, active))
    }

    fn satisfied(&self, project: &str, pin: Option<&str>) -> Result<bool, ContentError> {
        if self.visiting.contains(project) {
            return Err(ContentError::Incompatible(format!(
                "依赖关系存在循环：{project}"
            )));
        }
        let current = if let Some(item) = self.installed.get(project) {
            if self.active && !item.enabled {
                return Err(ContentError::Incompatible(format!(
                    "必需依赖 {} 已禁用，请先启用后重试",
                    item.name
                )));
            }
            item.version_id.as_deref()
        } else if let Some(planned) = self.resolved.iter().find(|v| v.project_id == project) {
            Some(planned.id.as_str())
        } else {
            return Ok(false);
        };
        if let Some(required) = pin {
            if current != Some(required) {
                return Err(ContentError::Incompatible(format!(
                    "依赖 {project} 需要版本 {required}，当前版本为 {}，请先解决版本冲突",
                    current.unwrap_or("未知")
                )));
            }
        }
        Ok(true)
    }

    fn visit(
        &mut self,
        version: &ContentVersion,
        fetch: &mut impl FnMut(&VersionDependency) -> Result<ContentVersion, ContentError>,
    ) -> Result<(), ContentError> {
        if self.visiting.len() >= 64 {
            return Err(ContentError::Incompatible("依赖嵌套超过 64 层".into()));
        }
        self.visiting.insert(version.project_id.clone());
        for dependency in version
            .dependencies
            .iter()
            .filter(|d| d.dependency_type == "required")
        {
            let pin = dependency.version_id.as_deref();
            let project = dependency.project_id.as_deref();
            if let Some(id) = project {
                if self.satisfied(id, pin)? {
                    continue;
                }
            }
            let next = fetch(dependency)?;
            if project.is_some_and(|id| id != next.project_id)
                || pin.is_some_and(|id| id != next.id)
            {
                return Err(ContentError::InvalidResponse(
                    "依赖项目或版本与请求不符".into(),
                ));
            }
            if project.is_none() && self.satisfied(&next.project_id, pin)? {
                continue;
            }
            self.visit(&next, fetch)?;
            self.resolved.push(next);
        }
        self.visiting.remove(&version.project_id);
        Ok(())
    }
}

fn install_resolved_version(
    paths: &AppPaths,
    root: &Path,
    downloads: &ContentDownloads,
    manifest: &mut ContentManifest,
    version: ContentVersion,
    request: &InstallContentRequest,
    enabled: bool,
) -> Result<(), ContentError> {
    let kind = request.kind;
    let world_name = request.world_name.as_deref();
    let file = version
        .files
        .iter()
        .find(|file| file.primary)
        .or_else(|| version.files.first())
        .ok_or_else(|| ContentError::InvalidResponse("版本没有可下载文件".to_string()))?
        .clone();
    let file_name = safe_file_name(&file.filename)?;
    if kind == ContentKind::Datapack
        && Path::new(&file_name)
            .extension()
            .and_then(|value| value.to_str())
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("zip"))
    {
        return Err(ContentError::Incompatible(
            "数据包版本的主文件必须是 .zip".to_string(),
        ));
    }
    let destination_directory = content_directory(root, kind, world_name)?;
    let cache_file = paths
        .downloads_dir
        .join("content")
        .join(format!("{}-{file_name}", version.id));
    download_verified(
        downloads,
        &file,
        &cache_file,
        &|| DownloadControl::Running,
        &|_| {},
    )?;

    let existing_index = manifest.items.iter().position(|item| {
        item.project_id.as_ref() == Some(&version.project_id)
            && item.kind == kind
            && item.world_name.as_deref() == world_name
    });
    let dependency_projects = version
        .dependencies
        .iter()
        .filter(|dependency| dependency.dependency_type == "required")
        .filter_map(|dependency| dependency.project_id.clone())
        .collect();
    let item = ManagedContent {
        id: format!(
            "modrinth:{}:{}",
            world_name.unwrap_or_default(),
            version.project_id
        ),
        kind,
        source: "modrinth".to_string(),
        project_id: Some(version.project_id),
        version_id: Some(version.id),
        version_number: Some(version.version_number),
        name: version.name,
        file_name,
        sha1: file.hashes.get("sha1").cloned(),
        sha512: file.hashes.get("sha512").cloned(),
        size: file.size,
        enabled,
        managed: true,
        installed_epoch_ms: now_epoch_ms(),
        dependencies: dependency_projects,
        required_versions: version
            .dependencies
            .iter()
            .filter(|d| d.dependency_type == "required")
            .filter_map(|d| Some((d.project_id.clone()?, d.version_id.clone()?)))
            .collect(),
        mod_metadata: None,
        diagnostics: Vec::new(),
        world_name: world_name.map(str::to_string),
    };
    let directory = if enabled {
        destination_directory
    } else {
        disabled_content_directory(root, &item)?
    };
    fs::create_dir_all(&directory)
        .map_err(|e| io_error("创建实例内容目录", &directory, e))?;
    let destination = directory.join(&item.file_name);
    manifest.items.push(item);
    let old = existing_index.map(|index| manifest.items.remove(index));
    // Commit dependencies individually so a later failed download leaves a usable manifest.
    if let Err(error) = replace_content(root, manifest, &cache_file, &destination, old.as_ref()) {
        manifest.items.pop();
        if let (Some(index), Some(item)) = (existing_index, old) {
            manifest.items.insert(index, item);
        }
        return Err(error);
    }
    Ok(())
}

fn stage_content(source: &Path, directory: &Path) -> Result<tempfile::TempPath, ContentError> {
    let mut staged = NamedTempFile::new_in(directory)
        .map_err(|e| io_error("创建内容临时文件", directory, e))?;
    let mut input = fs::File::open(source).map_err(|e| io_error("读取内容文件", source, e))?;
    io::copy(&mut input, staged.as_file_mut())
        .and_then(|_| staged.as_file().sync_all())
        .map_err(|e| io_error("暂存内容文件", staged.path(), e))?;
    Ok(staged.into_temp_path())
}

fn replace_content(
    root: &Path,
    manifest: &ContentManifest,
    cache: &Path,
    destination: &Path,
    previous: Option<&ManagedContent>,
) -> Result<(), ContentError> {
    let directory = destination.parent().ok_or_else(|| {
        ContentError::UnsafePath(destination.display().to_string())
    })?;
    let staged = stage_content(cache, directory)?;
    let previous = match previous {
        Some(item) => managed_file(directory, item)?,
        None => None,
    };
    let Some(old) = previous.as_deref() else {
        return move_and_save(root, manifest, staged.as_ref(), destination);
    };
    if old != destination && destination.try_exists().map_err(|e| io_error("检查目标", destination, e))? {
        return Err(ContentError::Incompatible(format!("实例中已存在同名文件 {}", destination.display())));
    }
    let backups = root.join(".nacl").join("backups");
    check_private_directory(root, &backups)?;
    fs::create_dir_all(&backups).map_err(|e| io_error("创建内容备份目录", &backups, e))?;
    let backup = backups.join(format!("{}-{}", Uuid::new_v4(), old.file_name().unwrap_or_default().to_string_lossy()));
    move_to_vacant_path(old, &backup).map_err(|e| io_error("备份旧内容文件", old, e))?;
    if let Err(error) = move_and_save(root, manifest, staged.as_ref(), destination) {
        if let Err(e) = move_to_vacant_path(&backup, old) {
            return Err(io_error("还原旧内容文件", &backup, io::Error::new(
                e.kind(), format!("{error}，回滚失败：{e}，请保留此备份"),
            )));
        }
        return Err(error);
    }
    Ok(())
}

struct ContentDownloads {
    client: reqwest::blocking::Client,
    options: DownloadOptions,
}

impl ContentDownloads {
    fn new(paths: &AppPaths) -> Result<Self, ContentError> {
        let settings = load_or_create_download_settings(paths)?;
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(u64::from(settings.connection_timeout_seconds)))
            .user_agent(crate::USER_AGENT)
            .build()
            .map_err(|error| ContentError::Network(error.to_string()))?;
        let options = DownloadOptions {
            segment_connections: settings.connections_per_download,
            segment_threshold_bytes: u64::from(settings.segmented_download_threshold_mib)
                * 1024
                * 1024,
            retry_count: settings.retry_count,
            speed_limit_kib_per_second: settings.speed_limit_kib_per_second,
        };
        Ok(Self { client, options })
    }
}

fn download_verified<C>(
    downloads: &ContentDownloads,
    file: &VersionFile,
    destination: &Path,
    control: &C,
    report: &(impl Fn(downloader::TransferUpdate) + Sync),
) -> Result<u64, ContentError>
where
    C: Fn() -> DownloadControl + Sync,
{
    if !file.url.starts_with("https://") {
        return Err(ContentError::InvalidResponse(
            "下载地址必须使用 HTTPS".to_string(),
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|source| io_error("创建内容缓存目录", parent, source))?;
    }
    if destination.is_file() && verify_file(destination, file)? {
        report(installer::EMPTY_TRANSFER);
        return Ok(0);
    }
    let temporary = destination.with_extension("part");
    report(installer::STARTING_TRANSFER);
    let outcome = downloader::download(
        &downloads.client,
        DownloadRequest {
            label: &file.filename,
            url: &file.url,
            expected_size: file.size,
            identity: file
                .hashes
                .get("sha512")
                .or_else(|| file.hashes.get("sha1"))
                .map_or("", String::as_str),
            temporary_path: &temporary,
        },
        downloads.options,
        control,
        report,
    )
    .map_err(|error| match error {
        downloader::DownloadError::Cancelled => {
            downloader::cleanup_partial_state(&temporary);
            ContentError::Cancelled
        }
        error => {
            downloader::cleanup_unresumable(&temporary);
            ContentError::Network(error.to_string())
        }
    })?;
    if !verify_file(&temporary, file)? {
        downloader::cleanup_partial_state(&temporary);
        return Err(ContentError::ChecksumMismatch(file.filename.clone()));
    }
    fs::rename(&temporary, destination)
        .map_err(|source| io_error("完成内容下载", destination, source))?;
    Ok(outcome.downloaded_bytes)
}

// A player or another launcher may have replaced a managed file in place.
// Missing files can still be removed from the manifest or downloaded again.
fn managed_file(directory: &Path, item: &ManagedContent) -> Result<Option<PathBuf>, ContentError> {
    let path = directory.join(safe_file_name(&item.file_name)?);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !crate::data::is_reparse(&meta) => {}
        Ok(_) => return Err(ContentError::UnsafePath(path.display().to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error("检查内容文件", &path, e)),
    }
    if (item.sha512.is_some() || item.sha1.is_some())
        && !matches_hash(&path, item.sha512.as_deref(), item.sha1.as_deref())?
    {
        return Err(ContentError::Incompatible(format!(
            "文件 {} 已被修改，请先将它移到其他目录，再移除原条目或重新安装", item.file_name
        )));
    }
    Ok(Some(path))
}

fn verify_file(path: &Path, file: &VersionFile) -> Result<bool, ContentError> {
    let metadata = fs::metadata(path).map_err(|source| io_error("读取内容文件", path, source))?;
    if file.size > 0 && metadata.len() != file.size {
        return Ok(false);
    }
    matches_hash(path, file.hashes.get("sha512").map(String::as_str), file.hashes.get("sha1").map(String::as_str))
}

fn matches_hash(path: &Path, sha512: Option<&str>, sha1: Option<&str>) -> Result<bool, ContentError> {
    if let Some(expected) = sha512 {
        return Ok(file_hash::<Sha512>(path)?.eq_ignore_ascii_case(expected));
    }
    if let Some(expected) = sha1 {
        return Ok(file_hash::<Sha1>(path)?.eq_ignore_ascii_case(expected));
    }
    Err(ContentError::InvalidResponse(format!(
        "文件 {} 没有可用哈希",
        path.display()
    )))
}

fn file_hash<D: Digest + Default>(path: &Path) -> Result<String, ContentError> {
    let mut file = fs::File::open(path).map_err(|source| io_error("打开内容文件", path, source))?;
    let mut digest = D::default();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|source| io_error("读取内容文件", path, source))?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn ensure_compatible(
    version: &ContentVersion,
    instance: &InstanceConfig,
    kind: ContentKind,
) -> Result<(), ContentError> {
    if !version
        .game_versions
        .iter()
        .any(|game_version| game_version == &instance.game_version)
    {
        return Err(ContentError::Incompatible(format!(
            "{} 不支持 Minecraft {}",
            version.name, instance.game_version
        )));
    }
    if kind == ContentKind::Mod {
        if instance.loader.kind == GameLoader::Vanilla {
            return Err(ContentError::Incompatible(
                "原版实例不能安装 Mod".to_string(),
            ));
        }
        let loader = loader_name(instance.loader.kind);
        if !version.loaders.iter().any(|candidate| candidate == loader) {
            return Err(ContentError::Incompatible(format!(
                "{} 不支持 {}",
                version.name, loader
            )));
        }
    } else if kind == ContentKind::Datapack
        && !version
            .loaders
            .iter()
            .any(|candidate| candidate == "datapack")
    {
        return Err(ContentError::Incompatible(format!(
            "{} 没有适用于数据包加载方式的版本",
            version.name
        )));
    }
    Ok(())
}

fn file_with_extension<'a>(files: &'a [VersionFile], extension: &str) -> Option<&'a VersionFile> {
    files.iter().find(|file| file.filename.ends_with(extension))
}

fn read_modpack_index(path: &Path) -> Result<ModpackIndex, ContentError> {
    let file = fs::File::open(path).map_err(|source| io_error("打开整合包", path, source))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| ContentError::Archive(error.to_string()))?;
    let mut entry = archive
        .by_name("modrinth.index.json")
        .map_err(|_| ContentError::Archive("缺少 modrinth.index.json".to_string()))?;
    if entry.size() > 8 * 1024 * 1024 {
        return Err(ContentError::Archive("索引文件超过 8 MiB".to_string()));
    }
    serde_json::from_reader(&mut entry)
        .map_err(|error| ContentError::Archive(format!("索引 JSON 无效：{error}")))
}

fn validate_modpack_index(index: &ModpackIndex) -> Result<(), ContentError> {
    if index.format_version != 1 || index.game != "minecraft" {
        return Err(ContentError::Archive(
            "仅支持 Modrinth formatVersion 1 的 Minecraft 整合包".to_string(),
        ));
    }
    if index.version_id.trim().is_empty() || index.name.trim().is_empty() {
        return Err(ContentError::Archive("整合包名称或版本为空".to_string()));
    }
    let game_version = index
        .dependencies
        .get("minecraft")
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ContentError::Archive("缺少 Minecraft 版本依赖".to_string()))?;
    if game_version.len() > 64
        || !game_version
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_+".contains(character))
    {
        return Err(ContentError::Archive("Minecraft 版本值无效".to_string()));
    }
    for file in &index.files {
        safe_relative_path(&file.path)?;
        if !file.downloads.iter().any(|url| url.starts_with("https://")) {
            return Err(ContentError::Archive(format!(
                "文件 {} 没有 HTTPS 下载地址",
                file.path
            )));
        }
        if !file.hashes.contains_key("sha512") && !file.hashes.contains_key("sha1") {
            return Err(ContentError::Archive(format!(
                "文件 {} 缺少 SHA-512/SHA-1",
                file.path
            )));
        }
    }
    Ok(())
}

fn modpack_loader(index: &ModpackIndex) -> Result<(GameLoader, Option<String>), ContentError> {
    let candidates = [
        ("fabric-loader", GameLoader::Fabric),
        ("quilt-loader", GameLoader::Quilt),
        ("forge", GameLoader::Forge),
        ("neoforge", GameLoader::NeoForge),
    ]
    .into_iter()
    .filter_map(|(key, loader)| {
        index
            .dependencies
            .get(key)
            .map(|version| (loader, version.clone()))
    })
    .collect::<Vec<_>>();
    if candidates.len() > 1 {
        return Err(ContentError::Archive(
            "整合包声明了多个互斥的 Mod 加载器".to_string(),
        ));
    }
    let Some((loader, mut version)) = candidates.into_iter().next() else {
        return Ok((GameLoader::Vanilla, None));
    };
    if loader == GameLoader::Forge
        && !version.starts_with(&format!("{}-", index.dependencies["minecraft"]))
    {
        version = format!("{}-{version}", index.dependencies["minecraft"]);
    }
    Ok((loader, Some(version)))
}

fn stage_modpack<F, C>(
    paths: &AppPaths,
    downloads: &ContentDownloads,
    staging: &Path,
    archive_path: &Path,
    index: &ModpackIndex,
    progress: &F,
    control: &C,
) -> Result<Vec<PathBuf>, ContentError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    let eligible_files = index
        .files
        .iter()
        .filter(|file| {
            file.env
                .as_ref()
                .is_none_or(|environment| environment.client != "unsupported")
        })
        .collect::<Vec<_>>();
    let total_files = eligible_files.len();
    let mut downloaded_bytes = 0;
    let mut cached = Vec::with_capacity(total_files);
    let mut manifest = ContentManifest::default();
    for (position, file) in eligible_files.into_iter().enumerate() {
        installer::wait_for_control(control)?;
        let relative = safe_relative_path(&file.path)?;
        let destination = staging.join(&relative);
        let url = file
            .downloads
            .iter()
            .find(|url| url.starts_with("https://"))
            .expect("validated HTTPS URL")
            .clone();
        let file_name = relative
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| ContentError::UnsafePath(file.path.clone()))?
            .to_string();
        let report = installer::transfer_reporter(
            progress,
            installer::InstallStage::Finalizing,
            &file.path,
            position,
            total_files,
            downloaded_bytes,
        );
        let checksum = file
            .hashes
            .get("sha512")
            .or_else(|| file.hashes.get("sha1"))
            .ok_or_else(|| ContentError::ChecksumMismatch(file.path.clone()))?;
        let cache = paths
            .downloads_dir
            .join("modpacks")
            .join(stable_id(checksum))
            .with_extension("tmp");
        downloaded_bytes += download_verified(
            downloads,
            &VersionFile {
                hashes: file.hashes.clone(),
                url,
                filename: file_name.clone(),
                primary: true,
                size: file.file_size,
            },
            &cache,
            control,
            &report,
        )?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|source| io_error("创建整合包暂存目录", parent, source))?;
        }
        fs::copy(&cache, &destination)
            .map_err(|source| io_error("暂存整合包文件", &destination, source))?;
        cached.push(cache);

        let mut components = relative.components();
        let Some(Component::Normal(directory)) = components.next() else {
            continue;
        };
        if components.clone().count() != 1 {
            continue;
        }
        let kind = match directory.to_string_lossy().as_ref() {
            "mods" => ContentKind::Mod,
            "resourcepacks" => ContentKind::Resourcepack,
            "shaderpacks" => ContentKind::Shader,
            _ => continue,
        };
        manifest.items.push(ManagedContent {
            id: format!("mrpack:{}", stable_id(&file.path)),
            kind,
            source: "modrinth".to_string(),
            project_id: None,
            version_id: None,
            version_number: None,
            name: file_name.clone(),
            file_name,
            sha1: file.hashes.get("sha1").cloned(),
            sha512: file.hashes.get("sha512").cloned(),
            size: file.file_size,
            enabled: true,
            managed: true,
            installed_epoch_ms: now_epoch_ms(),
            dependencies: Vec::new(),
            required_versions: Default::default(),
            mod_metadata: None,
            diagnostics: Vec::new(),
            world_name: None,
        });
    }
    extract_modpack_overrides(archive_path, staging, control)?;
    save_manifest(staging, &manifest)?;
    let metadata = staging.join(".nacl/modpack.json");
    let contents = serde_json::to_vec_pretty(index)
        .map_err(|error| ContentError::Archive(error.to_string()))?;
    fs::write(&metadata, contents)
        .map_err(|source| io_error("保存整合包元数据", &metadata, source))?;
    Ok(cached)
}

fn apply_modpack_archive(
    paths: &AppPaths,
    instance: &InstanceConfig,
    staging: &Path,
) -> Result<(), ContentError> {
    let root = instance.game_path(paths)?;
    check_private_directory(&root, &root.join(".nacl"))?;
    move_staged_tree(staging, &root)?;
    let language = crate::data::load_or_create_settings(paths)?.default_game_language;
    let asset_index = instance.version_name().ok().and_then(|name| {
        crate::language::read_language_asset_index(
            &paths.assets_dir,
            &root.join(format!("{name}.json")),
        )
    });
    crate::language::initialize_default_language_for_version(
        &root,
        &language,
        &instance.game_version,
        asset_index.as_deref(),
    )
    .map_err(|source| io_error("初始化整合包游戏语言", &root, source))
}

fn extract_modpack_overrides(
    archive_path: &Path,
    staging: &Path,
    control: &(impl Fn() -> DownloadControl + Sync),
) -> Result<(), ContentError> {
    let file = fs::File::open(archive_path)
        .map_err(|source| io_error("打开整合包覆盖文件", archive_path, source))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| ContentError::Archive(error.to_string()))?;
    for index in 0..archive.len() {
        installer::wait_for_control(control)?;
        let mut entry = archive
            .by_index(index)
            .map_err(|error| ContentError::Archive(error.to_string()))?;
        let name = entry.name().replace('\\', "/");
        let relative = ["overrides/", "client-overrides/"]
            .into_iter()
            .find_map(|prefix| name.strip_prefix(prefix));
        let Some(relative) = relative else { continue };
        if relative.is_empty() {
            continue;
        }
        if relative.eq_ignore_ascii_case("PCL/Setup.ini") {
            continue;
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(ContentError::Archive(format!(
                "覆盖文件不允许符号链接：{name}"
            )));
        }
        let destination = staging.join(safe_relative_path(relative)?);
        if entry.is_dir() {
            fs::create_dir_all(&destination)
                .map_err(|source| io_error("创建整合包覆盖目录", &destination, source))?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|source| io_error("创建整合包覆盖目录", parent, source))?;
        }
        if destination.exists() {
            return Err(ContentError::Archive(format!(
                "覆盖文件与索引文件冲突：{relative}"
            )));
        }
        let mut output = fs::File::create(&destination)
            .map_err(|source| io_error("创建整合包覆盖文件", &destination, source))?;
        io::copy(&mut entry, &mut output)
            .map_err(|source| io_error("解压整合包覆盖文件", &destination, source))?;
    }
    Ok(())
}

fn move_staged_tree(staging: &Path, game_root: &Path) -> Result<(), ContentError> {
    for entry in walkdir::WalkDir::new(staging).min_depth(1) {
        let entry = entry.map_err(|error| {
            io_error(
                "读取整合包暂存目录",
                error.path().unwrap_or(staging),
                io::Error::other(error.to_string()),
            )
        })?;
        let relative = entry
            .path()
            .strip_prefix(staging)
            .map_err(|error| ContentError::UnsafePath(error.to_string()))?;
        let destination = game_root.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&destination)
                .map_err(|source| io_error("创建整合包实例目录", &destination, source))?;
        } else {
            if destination.exists() {
                return Err(ContentError::Archive(format!(
                    "实例目标文件已存在：{}",
                    relative.display()
                )));
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .map_err(|source| io_error("创建整合包实例目录", parent, source))?;
            }
            fs::rename(entry.path(), &destination)
                .map_err(|source| io_error("写入整合包实例文件", &destination, source))?;
        }
    }
    Ok(())
}

fn safe_relative_path(value: &str) -> Result<PathBuf, ContentError> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 512
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
        || value.chars().any(char::is_control)
    {
        return Err(ContentError::UnsafePath(value.to_string()));
    }
    Ok(path.to_path_buf())
}

// Validate each existing component under the instance's private directory.
// Do not follow links or treat permission failures as missing directories.
fn check_private_directory(root: &Path, directory: &Path) -> Result<(), ContentError> {
    let mut current = root.join(".nacl");
    let relative = directory.strip_prefix(&current)
        .map_err(|_| ContentError::UnsafePath(directory.display().to_string()))?;
    let mut components = relative.components();
    loop {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() && !crate::data::is_reparse(&meta) => {}
            Ok(_) => return Err(ContentError::UnsafePath(current.display().to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error("检查内容目录", &current, e)),
        }
        match components.next() {
            Some(Component::Normal(name)) => current.push(name),
            Some(_) => return Err(ContentError::UnsafePath(directory.display().to_string())),
            None => return Ok(()),
        }
    }
}

fn check_manifest(root: &Path, path: &Path) -> Result<bool, ContentError> {
    check_private_directory(root, &root.join(".nacl"))?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !crate::data::is_reparse(&meta) => Ok(true),
        Ok(_) => Err(ContentError::UnsafePath(path.display().to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error("检查内容清单", path, e)),
    }
}

fn load_manifest(root: &Path) -> Result<ContentManifest, ContentError> {
    let path = manifest_path(root);
    if !check_manifest(root, &path)? {
        return Ok(ContentManifest::default());
    }
    let contents =
        fs::read_to_string(&path).map_err(|source| io_error("读取内容清单", &path, source))?;
    let mut manifest: ContentManifest =
        serde_json::from_str(&contents).map_err(|source| ContentError::InvalidManifest {
            path: path.clone(),
            source,
        })?;
    if manifest.schema_version != CONTENT_SCHEMA_VERSION {
        return Err(ContentError::InvalidResponse(format!(
            "不支持的内容清单版本 {}",
            manifest.schema_version
        )));
    }
    // Older imports of a renamed or disabled file could share a hash-based ID.
    // Keep reads side-effect free and persist the disambiguated IDs on the next edit.
    let mut seen = HashSet::new();
    for (index, item) in manifest.items.iter_mut().enumerate() {
        if item.source == "local" && !seen.insert(item.id.clone()) {
            item.id.push_str(&format!(":{index}"));
        }
    }
    Ok(manifest)
}

fn save_manifest(root: &Path, manifest: &ContentManifest) -> Result<(), ContentError> {
    let path = manifest_path(root);
    check_manifest(root, &path)?;
    let parent = path.parent().expect("manifest has a parent");
    fs::create_dir_all(parent).map_err(|source| io_error("创建内容清单目录", parent, source))?;
    let mut temporary = NamedTempFile::new_in(parent)
        .map_err(|source| io_error("创建内容清单临时文件", parent, source))?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), manifest).map_err(|source| {
        ContentError::InvalidManifest {
            path: path.clone(),
            source,
        }
    })?;
    temporary
        .as_file_mut()
        .sync_all()
        .map_err(|source| io_error("同步内容清单", temporary.path(), source))?;
    temporary
        .persist(&path)
        .map_err(|error| io_error("替换内容清单", &path, error.error))?;
    Ok(())
}

fn client() -> Result<reqwest::blocking::Client, ContentError> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(crate::USER_AGENT)
        .build()
        .map_err(|error| ContentError::Network(error.to_string()))
}

fn get_json<T: for<'de> Deserialize<'de>>(url: &str) -> Result<T, ContentError> {
    get_json_with_query(url, &[])
}

fn get_json_with_query<T: for<'de> Deserialize<'de>>(
    url: &str,
    query: &[(&str, String)],
) -> Result<T, ContentError> {
    let pairs = query
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect::<Vec<_>>();
    client()?
        .get(url)
        .query(&pairs)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| ContentError::Network(error.to_string()))?
        .json()
        .map_err(|error| ContentError::InvalidResponse(error.to_string()))
}

fn paths() -> Result<AppPaths, ContentError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    Ok(paths)
}

fn instance_by_id(paths: &AppPaths, instance_id: &str) -> Result<InstanceConfig, ContentError> {
    instance::list_instances_in(paths)?
        .into_iter()
        .find(|instance| instance.id == instance_id)
        .ok_or_else(|| ContentError::InstanceNotFound(instance_id.to_owned()))
}

fn enrich_mod_diagnostics(
    root: &Path,
    instance: &InstanceConfig,
    items: &mut [ManagedContent],
) -> Result<(), ContentError> {
    for item in items.iter_mut() {
        // Older imports stored the pack release on every file.
        if item.id.starts_with("mrpack:") {
            item.version_number = None;
        }
        if item.kind != ContentKind::Mod {
            continue;
        }
        item.diagnostics.clear();
        safe_file_name(&item.file_name)?;
        let path = if item.enabled {
            content_directory(root, ContentKind::Mod, None)?.join(&item.file_name)
        } else {
            disabled_content_directory(root, item)?.join(&item.file_name)
        };
        match inspect_mod_file(&path) {
            Ok(metadata) => {
                let compatible = match metadata.format.as_str() {
                    "fabric" => {
                        matches!(instance.loader.kind, GameLoader::Fabric | GameLoader::Quilt)
                    }
                    "quilt" => instance.loader.kind == GameLoader::Quilt,
                    "forge" => instance.loader.kind == GameLoader::Forge,
                    "neoforge" => instance.loader.kind == GameLoader::NeoForge,
                    _ => true,
                };
                if !compatible {
                    item.diagnostics.push(format!(
                        "该文件是 {} Mod，但实例加载器为 {}",
                        metadata.format,
                        loader_name(instance.loader.kind)
                    ));
                }
                if item.version_id.is_none() {
                    item.name = metadata.name.clone();
                    item.version_number = Some(metadata.version.clone());
                }
                item.mod_metadata = Some(metadata);
            }
            Err(message) => {
                item.mod_metadata = None;
                item.diagnostics.push(message);
            }
        }
    }

    let mut owners = HashMap::<String, Vec<usize>>::new();
    for (index, item) in items.iter().enumerate() {
        if item.kind != ContentKind::Mod || !item.enabled {
            continue;
        }
        if let Some(metadata) = &item.mod_metadata {
            for id in &metadata.mod_ids {
                owners
                    .entry(id.to_ascii_lowercase())
                    .or_default()
                    .push(index);
            }
        }
    }
    let mut builtin = HashSet::from(["minecraft", "java"]);
    builtin.insert(loader_name(instance.loader.kind));
    match instance.loader.kind {
        GameLoader::Fabric => {
            builtin.insert("fabricloader");
            builtin.insert("fabric-loader");
        }
        GameLoader::Quilt => {
            builtin.insert("quilt_loader");
            builtin.insert("fabricloader");
        }
        GameLoader::Forge => {
            builtin.insert("forge");
        }
        GameLoader::NeoForge => {
            builtin.insert("neoforge");
        }
        GameLoader::Vanilla => {}
    }

    for (id, indexes) in &owners {
        if indexes.len() > 1 {
            for index in indexes {
                items[*index].diagnostics.push(format!("重复 Mod ID：{id}"));
            }
        }
    }
    let mut present = owners.keys().cloned().collect::<HashSet<_>>();
    let mut versions = HashMap::new();
    for item in items
        .iter()
        .filter(|item| item.kind == ContentKind::Mod && item.enabled)
    {
        if let (Some(project), Some(version)) = (&item.project_id, &item.version_id) {
            versions.insert(project.clone(), (version.clone(), item.name.clone()));
        }
        if let Some(metadata) = &item.mod_metadata {
            present.extend(
                metadata
                    .provided_mod_ids
                    .iter()
                    .map(|id| id.to_ascii_lowercase()),
            );
        }
    }
    for item in items
        .iter_mut()
        .filter(|item| item.kind == ContentKind::Mod && item.enabled)
    {
        for (project, required) in &item.required_versions {
            if let Some((current, name)) = versions.get(project) {
                if current != required {
                    item.diagnostics.push(format!(
                        "前置版本不匹配：当前为 {name}，需要 Modrinth 版本 {required}"
                    ));
                }
            }
        }
        let Some(metadata) = &item.mod_metadata else {
            continue;
        };
        for dependency in metadata
            .dependencies
            .iter()
            .filter(|dependency| dependency.mandatory)
        {
            let id = dependency.id.to_ascii_lowercase();
            if !present.contains(&id) && !builtin.contains(id.as_str()) {
                item.diagnostics.push(if dependency.requirement.is_empty() {
                    format!("缺少前置：{}", dependency.id)
                } else {
                    format!("缺少前置：{} {}", dependency.id, dependency.requirement)
                });
            }
        }
        item.diagnostics.sort();
        item.diagnostics.dedup();
    }
    Ok(())
}

fn inspect_mod_file(path: &Path) -> Result<ModMetadata, String> {
    let file = fs::File::open(path).map_err(|error| format!("无法读取 Mod 文件：{error}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| format!("不是有效的 Mod JAR：{error}"))?;
    if let Some(contents) = read_archive_text(&mut archive, "fabric.mod.json")? {
        let (mut metadata, value) = parse_fabric_metadata(&contents)?;
        let mut limits = FabricNestedLimits::default();
        collect_fabric_nested_mod_ids(
            &mut archive,
            &value,
            0,
            &mut limits,
            &mut metadata.provided_mod_ids,
        )?;
        let mut seen = HashSet::new();
        metadata
            .provided_mod_ids
            .retain(|id| seen.insert(id.to_ascii_lowercase()));
        return Ok(metadata);
    }
    if let Some(contents) = read_archive_text(&mut archive, "quilt.mod.json")? {
        return parse_quilt_metadata(&contents);
    }
    if let Some(contents) = read_archive_text(&mut archive, "META-INF/neoforge.mods.toml")? {
        return parse_forge_metadata(&contents, "neoforge");
    }
    if let Some(contents) = read_archive_text(&mut archive, "META-INF/mods.toml")? {
        return parse_forge_metadata(&contents, "forge");
    }
    Err("未找到 Fabric、Quilt、Forge 或 NeoForge 元数据".to_string())
}

fn read_archive_text<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
) -> Result<Option<String>, String> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(format!("无法读取 {name}：{error}")),
    };
    if entry.size() > 2 * 1024 * 1024 {
        return Err(format!("{name} 超过 2 MiB 限制"));
    }
    let mut contents = String::new();
    entry
        .read_to_string(&mut contents)
        .map_err(|error| format!("{name} 不是有效 UTF-8 文本：{error}"))?;
    Ok(Some(contents))
}

fn parse_fabric_metadata(contents: &str) -> Result<(ModMetadata, serde_json::Value), String> {
    let value = serde_json::from_str(contents)
        .or_else(|error| {
            // Some Fabric jars ship descriptions with literal line breaks.
            let mut normalized = String::with_capacity(contents.len());
            let (mut quoted, mut escaped) = (false, false);
            for ch in contents.chars() {
                if ch == '"' && !escaped {
                    quoted = !quoted;
                }
                match ch {
                    '\n' if quoted => normalized.push_str("\\n"),
                    '\r' if quoted => normalized.push_str("\\r"),
                    _ => normalized.push(ch),
                }
                escaped = ch == '\\' && !escaped;
            }
            serde_json::from_str(&normalized).map_err(|_| error)
        })
        .map_err(|error| format!("fabric.mod.json 无效：{error}"))?;
    Ok((parse_fabric_metadata_value(&value)?, value))
}

fn parse_fabric_metadata_value(value: &serde_json::Value) -> Result<ModMetadata, String> {
    let id = json_string(value.get("id")).ok_or_else(|| "Fabric Mod 缺少 id".to_string())?;
    let name = json_string(value.get("name")).unwrap_or_else(|| id.clone());
    let version = json_string(value.get("version")).unwrap_or_else(|| "未知版本".to_string());
    let description = json_string(value.get("description")).unwrap_or_default();
    let authors = json_people(value.get("authors"));
    let mut dependencies = Vec::new();
    for (field, mandatory) in [
        ("depends", true),
        ("recommends", false),
        ("suggests", false),
    ] {
        if let Some(entries) = value.get(field).and_then(serde_json::Value::as_object) {
            dependencies.extend(entries.iter().map(|(id, requirement)| ModDependency {
                id: id.clone(),
                requirement: json_requirement(requirement),
                mandatory,
            }));
        }
    }
    Ok(ModMetadata {
        format: "fabric".to_string(),
        mod_ids: vec![id],
        provided_mod_ids: Vec::new(),
        name,
        version,
        description,
        authors,
        dependencies,
    })
}

#[derive(Default)]
struct FabricNestedLimits {
    entries: usize,
    total_size: u64,
}

fn collect_fabric_nested_mod_ids<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    metadata: &serde_json::Value,
    depth: usize,
    limits: &mut FabricNestedLimits,
    mod_ids: &mut Vec<String>,
) -> Result<(), String> {
    let Some(jars) = metadata.get("jars") else {
        return Ok(());
    };
    let jars = jars
        .as_array()
        .ok_or_else(|| "Fabric Mod 的 jars 必须是数组".to_string())?;
    if depth >= FABRIC_NESTED_MAX_DEPTH && !jars.is_empty() {
        return Err(format!(
            "Fabric 内嵌 Mod 超过 {FABRIC_NESTED_MAX_DEPTH} 层限制"
        ));
    }

    for nested in jars {
        limits.entries += 1;
        if limits.entries > FABRIC_NESTED_MAX_ENTRIES {
            return Err(format!(
                "Fabric 内嵌 Mod 超过 {FABRIC_NESTED_MAX_ENTRIES} 个限制"
            ));
        }
        let path = nested
            .get("file")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "Fabric 内嵌 Mod 缺少 file".to_string())?;
        validate_fabric_nested_path(path)?;

        let bytes = read_archive_bytes(archive, path, FABRIC_NESTED_MAX_JAR_SIZE)?
            .ok_or_else(|| format!("Fabric 内嵌 Mod 不存在：{path}"))?;
        limits.total_size = limits
            .total_size
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| "Fabric 内嵌 Mod 总大小溢出".to_string())?;
        if limits.total_size > FABRIC_NESTED_MAX_TOTAL_SIZE {
            return Err(format!(
                "Fabric 内嵌 Mod 解压后总大小超过 {} MiB 限制",
                FABRIC_NESTED_MAX_TOTAL_SIZE / 1024 / 1024
            ));
        }

        let mut nested_archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|error| format!("Fabric 内嵌 Mod {path} 不是有效 JAR：{error}"))?;
        let Some(contents) = read_archive_text(&mut nested_archive, "fabric.mod.json")? else {
            continue;
        };
        let (nested_metadata, value) = parse_fabric_metadata(&contents)
            .map_err(|error| format!("{path} 中的 {error}"))?;
        mod_ids.extend(nested_metadata.mod_ids);
        collect_fabric_nested_mod_ids(&mut nested_archive, &value, depth + 1, limits, mod_ids)?;
    }
    Ok(())
}

fn read_archive_bytes<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    max_size: u64,
) -> Result<Option<Vec<u8>>, String> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(format!("无法读取 {name}：{error}")),
    };
    if entry.size() > max_size {
        return Err(format!(
            "{name} 解压后超过 {} MiB 限制",
            max_size / 1024 / 1024
        ));
    }
    let mut contents = Vec::with_capacity(entry.size() as usize);
    entry
        .by_ref()
        .take(max_size + 1)
        .read_to_end(&mut contents)
        .map_err(|error| format!("无法读取 {name}：{error}"))?;
    if contents.len() as u64 > max_size {
        return Err(format!(
            "{name} 解压后超过 {} MiB 限制",
            max_size / 1024 / 1024
        ));
    }
    Ok(Some(contents))
}

fn validate_fabric_nested_path(value: &str) -> Result<(), String> {
    let path = Path::new(value);
    let safe = !value.is_empty()
        && value.len() <= 512
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("jar"));
    if safe {
        Ok(())
    } else {
        Err(format!("Fabric 内嵌 Mod 路径不安全：{value}"))
    }
}

fn parse_quilt_metadata(contents: &str) -> Result<ModMetadata, String> {
    let value: serde_json::Value =
        serde_json::from_str(contents).map_err(|error| format!("quilt.mod.json 无效：{error}"))?;
    let loader = value
        .get("quilt_loader")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "Quilt Mod 缺少 quilt_loader".to_string())?;
    let id = json_string(loader.get("id")).ok_or_else(|| "Quilt Mod 缺少 id".to_string())?;
    let version = json_string(loader.get("version")).unwrap_or_else(|| "未知版本".to_string());
    let metadata = loader
        .get("metadata")
        .and_then(serde_json::Value::as_object);
    let name = metadata
        .and_then(|metadata| json_string(metadata.get("name")))
        .unwrap_or_else(|| id.clone());
    let description = metadata
        .and_then(|metadata| json_string(metadata.get("description")))
        .unwrap_or_default();
    let authors = metadata
        .map(|metadata| json_people(metadata.get("contributors")))
        .unwrap_or_default();
    let mut dependencies = Vec::new();
    if let Some(depends) = loader.get("depends").and_then(serde_json::Value::as_array) {
        for dependency in depends {
            if let Some(id) = dependency.as_str() {
                dependencies.push(ModDependency {
                    id: id.to_string(),
                    requirement: String::new(),
                    mandatory: true,
                });
            } else if let Some(object) = dependency.as_object() {
                if let Some(id) = json_string(object.get("id")) {
                    dependencies.push(ModDependency {
                        id,
                        requirement: object
                            .get("versions")
                            .map(json_requirement)
                            .unwrap_or_default(),
                        mandatory: !object
                            .get("optional")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                    });
                }
            }
        }
    }
    Ok(ModMetadata {
        format: "quilt".to_string(),
        mod_ids: vec![id],
        provided_mod_ids: Vec::new(),
        name,
        version,
        description,
        authors,
        dependencies,
    })
}

fn parse_forge_metadata(contents: &str, format: &str) -> Result<ModMetadata, String> {
    let value: toml::Value = contents
        .parse()
        .map_err(|error| format!("{format} Mod 元数据无效：{error}"))?;
    let mods = value
        .get("mods")
        .and_then(toml::Value::as_array)
        .ok_or_else(|| format!("{format} Mod 缺少 [[mods]]"))?;
    let mod_ids = mods
        .iter()
        .filter_map(|item| item.get("modId").and_then(toml::Value::as_str))
        .map(str::to_string)
        .collect::<Vec<_>>();
    let first = mods
        .first()
        .ok_or_else(|| format!("{format} Mod 的 [[mods]] 为空"))?;
    let first_id = mod_ids
        .first()
        .cloned()
        .ok_or_else(|| format!("{format} Mod 缺少 modId"))?;
    let name = first
        .get("displayName")
        .and_then(toml::Value::as_str)
        .unwrap_or(&first_id)
        .to_string();
    let version = first
        .get("version")
        .and_then(toml::Value::as_str)
        .unwrap_or("未知版本")
        .to_string();
    let description = first
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let authors = first
        .get("authors")
        .and_then(toml::Value::as_str)
        .map(|authors| {
            authors
                .split(',')
                .map(str::trim)
                .filter(|author| !author.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut dependencies = Vec::new();
    if let Some(tables) = value.get("dependencies").and_then(toml::Value::as_table) {
        for values in tables.values().filter_map(toml::Value::as_array) {
            for dependency in values {
                let Some(id) = dependency.get("modId").and_then(toml::Value::as_str) else {
                    continue;
                };
                let mandatory = dependency
                    .get("mandatory")
                    .and_then(toml::Value::as_bool)
                    .or_else(|| {
                        dependency
                            .get("type")
                            .and_then(toml::Value::as_str)
                            .map(|kind| kind == "required")
                    })
                    .unwrap_or(true);
                dependencies.push(ModDependency {
                    id: id.to_string(),
                    requirement: dependency
                        .get("versionRange")
                        .and_then(toml::Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    mandatory,
                });
            }
        }
    }
    Ok(ModMetadata {
        format: format.to_string(),
        mod_ids,
        provided_mod_ids: Vec::new(),
        name,
        version,
        description,
        authors,
        dependencies,
    })
}

fn json_string(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::String(value) => Some(value.clone()),
        serde_json::Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn json_people(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let values = value
        .as_array()
        .map_or_else(|| vec![value], |values| values.iter().collect());
    values
        .into_iter()
        .filter_map(|value| {
            value.as_str().map(str::to_string).or_else(|| {
                value
                    .as_object()
                    .and_then(|person| json_string(person.get("name")))
            })
        })
        .collect()
}

fn json_requirement(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Array(values) => values
            .iter()
            .filter_map(|value| value.as_str())
            .collect::<Vec<_>>()
            .join(" 或 "),
        value => value.to_string(),
    }
}

fn manifest_path(root: &Path) -> PathBuf {
    root.join(".nacl").join("content.json")
}

fn content_directory(
    root: &Path,
    kind: ContentKind,
    world_name: Option<&str>,
) -> Result<PathBuf, ContentError> {
    if kind == ContentKind::Datapack {
        let world_name = world_name.ok_or_else(|| {
            ContentError::Incompatible("安装数据包前必须选择一个存档".to_string())
        })?;
        let world_name = safe_file_name(world_name)?;
        let world = root.join("saves").join(&world_name);
        if !world.is_dir() || !world.join("level.dat").is_file() {
            return Err(ContentError::Incompatible(format!(
                "找不到有效存档 {world_name}"
            )));
        }
        return Ok(world.join("datapacks"));
    }
    if world_name.is_some() {
        return Err(ContentError::Incompatible(
            "只有数据包可以指定目标存档".to_string(),
        ));
    }
    let name = match kind {
        ContentKind::Mod => "mods",
        ContentKind::Resourcepack => "resourcepacks",
        ContentKind::Shader => "shaderpacks",
        ContentKind::Modpack => "modpacks",
        ContentKind::Datapack => unreachable!(),
    };
    Ok(root.join(name))
}

fn disabled_content_directory(root: &Path, item: &ManagedContent) -> Result<PathBuf, ContentError> {
    let mut directory = root
        .join(".nacl")
        .join("disabled")
        .join(kind_name(item.kind));
    if item.kind == ContentKind::Datapack {
        let world_name = item
            .world_name
            .as_deref()
            .ok_or_else(|| ContentError::InvalidResponse("数据包清单缺少目标存档".to_string()))?;
        directory = directory.join(safe_file_name(world_name)?);
    }
    check_private_directory(root, &directory)?;
    Ok(directory)
}

fn safe_file_name(value: &str) -> Result<String, ContentError> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 240
        || value.contains(['/', '\\', ':'])
        || value.ends_with(['.', ' '])
        || !matches!(path.components().next(), Some(Component::Normal(_)))
        || value.chars().any(char::is_control)
    {
        return Err(ContentError::UnsafePath(value.to_owned()));
    }
    Ok(value.to_owned())
}

fn kind_name(kind: ContentKind) -> &'static str {
    match kind {
        ContentKind::Mod => "mod",
        ContentKind::Resourcepack => "resourcepack",
        ContentKind::Shader => "shader",
        ContentKind::Datapack => "datapack",
        ContentKind::Modpack => "modpack",
    }
}

fn loader_name(loader: GameLoader) -> &'static str {
    match loader {
        GameLoader::Vanilla => "minecraft",
        GameLoader::Fabric => "fabric",
        GameLoader::Quilt => "quilt",
        GameLoader::Forge => "forge",
        GameLoader::NeoForge => "neoforge",
    }
}

fn stable_id(value: &str) -> String {
    let mut digest = Sha1::new();
    digest.update(value.as_bytes());
    format!("{:x}", digest.finalize())
}

fn now_epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> ContentError {
    ContentError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_modpack_archive,
        inspect_mod_file, modpack_loader, parse_fabric_metadata, parse_forge_metadata,
        safe_file_name, safe_relative_path, validate_modpack_index, ContentKind, ContentManifest,
        ModpackFile, ModpackIndex, CONTENT_SCHEMA_VERSION,
    };
    use crate::instance::GameLoader;
    use std::collections::HashMap;
    use std::io::{Cursor, Write};
    use tempfile::NamedTempFile;
    use zip::write::SimpleFileOptions;

    #[test]
    fn manifest_only_defaults_when_absent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(super::load_manifest(root).unwrap().items.is_empty());
        let path = super::manifest_path(root);
        std::fs::create_dir_all(&path).unwrap();
        assert!(super::load_manifest(root).is_err());
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"bad json").unwrap();
        assert!(super::load_manifest(root).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"bad json");
    }

    #[cfg(windows)]
    #[test]
    fn private_content_junctions_do_not_redirect_player_files() {
        use std::fs;
        for name in [".nacl", ".nacl/trash", ".nacl/backups", ".nacl/disabled/mod"] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("instance");
            let outside = dir.path().join("outside");
            fs::create_dir_all(&outside).unwrap();
            let mut link = root.clone();
            link.extend(name.split('/'));
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            let output = std::process::Command::new("cmd.exe")
                .args(["/C", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            let mut manifest = ContentManifest::default();
            manifest.items.push(serde_json::from_value(serde_json::json!({
                "id":"demo", "kind":"mod", "source":"local", "name":"demo",
                "fileName":"demo.jar", "size":3, "enabled":true,
                "managed":true, "installedEpochMs":0
            })).unwrap());
            let original = root.join("mods/demo.jar");
            fs::create_dir_all(original.parent().unwrap()).unwrap();
            fs::write(&original, b"old").unwrap();
            let cache = root.join("cache");
            fs::write(&cache, b"new").unwrap();
            match name {
                ".nacl" => {
                    assert!(super::load_manifest(&root).is_err());
                    assert!(super::save_manifest(&root, &manifest).is_err());
                }
                ".nacl/trash" => assert!(super::remove_in(&root, &mut manifest, "demo").is_err()),
                ".nacl/backups" => assert!(super::replace_content(
                    &root, &manifest, &cache, &original, manifest.items.first()
                ).is_err()),
                _ => assert!(super::set_enabled_in(&root, &mut manifest, "demo", false).is_err()),
            }
            assert_eq!(fs::read(&original).unwrap(), b"old");
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
            assert!(manifest.items[0].enabled);
        }
    }

    #[cfg(windows)]
    #[test]
    fn modpack_ignores_asset_index_junction_outside_assets_root() {
        use crate::data::AppPaths;
        use crate::instance::{create_instance_with_language_in, CreateInstanceRequest};
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(temp.path().join("roaming"), temp.path().join("local"));
        let instance = create_instance_with_language_in(&paths, CreateInstanceRequest { name: "pack".into(), game_version: "16w20a".into() }, false).unwrap();
        let game = instance.game_path(&paths).unwrap();
        std::fs::write(game.join("pack.json"), r#"{"assetIndex":{"id":"fixture"}}"#).unwrap();
        let external = temp.path().join("external");
        std::fs::create_dir_all(&external).unwrap();
        let external_index = external.join("fixture.json");
        let contents = r#"{"objects":{"minecraft/lang/zh_CN.lang":{}}}"#;
        std::fs::write(&external_index, contents).unwrap();
        let output = std::process::Command::new("cmd.exe").args(["/C", "mklink", "/J"]).arg(paths.assets_dir.join("indexes")).arg(&external).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let archive_path = temp.path().join("pack.mrpack");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        archive.start_file("overrides/options.txt", SimpleFileOptions::default()).unwrap();
        archive.write_all(b"gamma:0.5\n").unwrap();
        archive.finish().unwrap();
        let index = ModpackIndex { format_version: 1, game: "minecraft".into(), version_id: "1".into(), name: "Pack".into(), summary: None, files: vec![], dependencies: HashMap::new() };
        let staging = tempfile::tempdir_in(&paths.minecraft_root).unwrap();
        super::stage_modpack(&paths, &super::ContentDownloads::new(&paths).unwrap(),
            staging.path(), &archive_path, &index, &|_| {},
            &|| crate::downloader::DownloadControl::Running).unwrap();
        apply_modpack_archive(&paths, &instance, staging.path()).unwrap();
        assert_eq!(std::fs::read_to_string(game.join("options.txt")).unwrap(), "gamma:0.5\nlang:zh_cn\n");
        assert_eq!(std::fs::read_to_string(external_index).unwrap(), contents);
    }

    #[test]
    fn modpack_options_preserve_language_or_receive_default() {
        use crate::data::AppPaths;
        use crate::instance::{create_instance_with_language_in, CreateInstanceRequest};
        for (input, expected, version, old_index) in [
            ("lang:ja_jp\ngamma:0.5\n", "lang:ja_jp\ngamma:0.5\n", "1.21.1", false),
            ("gamma:0.5\n", "gamma:0.5\nlang:zh_cn\n", "1.21.1", false),
            ("gamma:0.5\n", "gamma:0.5\nlang:zh_CN\n", "16w20a", true),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_roots(temp.path().join("roaming"), temp.path().join("local"));
            let instance = create_instance_with_language_in(&paths, CreateInstanceRequest {
                name: "pack".into(), game_version: version.into(),
            }, false).unwrap();
            if old_index {
                let game = instance.game_path(&paths).unwrap();
                std::fs::write(game.join("pack.json"), r#"{"assetIndex":{"id":"fixture"}}"#).unwrap();
                let indexes = paths.assets_dir.join("indexes");
                std::fs::create_dir_all(&indexes).unwrap();
                std::fs::write(indexes.join("fixture.json"), r#"{"objects":{"minecraft/lang/zh_CN.lang":{}}}"#).unwrap();
            }
            let archive_path = temp.path().join("pack.mrpack");
            let file = std::fs::File::create(&archive_path).unwrap();
            let mut archive = zip::ZipWriter::new(file);
            archive.start_file("overrides/options.txt", SimpleFileOptions::default()).unwrap();
            archive.write_all(input.as_bytes()).unwrap();
            archive.finish().unwrap();
            let index = ModpackIndex {
                format_version: 1, game: "minecraft".into(), version_id: "1".into(),
                name: "Pack".into(), summary: None, files: vec![], dependencies: HashMap::new(),
            };
            let staging = tempfile::tempdir_in(&paths.minecraft_root).unwrap();
            super::stage_modpack(&paths, &super::ContentDownloads::new(&paths).unwrap(),
                staging.path(), &archive_path, &index, &|_| {},
                &|| crate::downloader::DownloadControl::Running).unwrap();
            apply_modpack_archive(&paths, &instance, staging.path()).unwrap();
            assert_eq!(std::fs::read_to_string(instance.game_path(&paths).unwrap().join("options.txt")).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_unsafe_content_file_names() {
        assert!(safe_file_name("../escape.jar").is_err());
        assert!(safe_file_name("folder/mod.jar").is_err());
        for invalid in [".", ".. ", "mod.jar/", "mod.jar\\", "mod.jar:extra", "mod.jar."] {
            assert!(safe_file_name(invalid).is_err(), "{invalid}");
        }
        assert!(safe_file_name("C:\\mod.jar").is_err());
        assert_eq!(
            safe_file_name("sodium+1.21.jar").unwrap(),
            "sodium+1.21.jar"
        );
    }

    #[test]
    #[ignore = "downloads pinned Iris and Sodium releases from Modrinth into a temporary instance"]
    fn live_fabric_dependencies_install_and_preserve_disabled_files() {
        use crate::instance::{create_instance_with_language_in, CreateInstanceRequest};
        let temp = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(temp.path().join("roaming"), temp.path().join("local"));
        let mut instance = create_instance_with_language_in(
            &paths,
            CreateInstanceRequest {
                name: "isolated".into(),
                game_version: "1.21.1".into(),
            },
            false,
        )
        .unwrap();
        instance.loader.kind = GameLoader::Fabric;
        let root = instance.game_path(&paths).unwrap();
        let install = |id: &str| {
            super::install_in(
                &paths,
                &instance,
                &super::InstallContentRequest {
                    instance_id: instance.id.clone(),
                    kind: ContentKind::Mod,
                    version_id: id.into(),
                    world_name: None,
                },
            )
        };
        // Iris 1.8.7 pins a specific Sodium version. No downloaded code is executed.
        install("A99vfwJc").unwrap();
        let mut manifest = super::load_manifest(&root).unwrap();
        assert_eq!(manifest.items.len(), 2);
        for (item, expected) in manifest.items.iter().zip(["26nVNc41", "A99vfwJc"]) {
            assert_eq!(item.version_id.as_deref(), Some(expected));
            let file = root.join("mods").join(&item.file_name);
            assert_eq!(
                super::file_hash::<super::Sha512>(&file).unwrap(),
                *item.sha512.as_ref().unwrap()
            );
        }
        let original = std::fs::read(super::manifest_path(&root)).unwrap();
        assert!(
            matches!(install("SMxNOGZ6"), Err(super::ContentError::Incompatible(e))
            if e.contains("26nVNc41") && e.contains("SMxNOGZ6"))
        );
        assert_eq!(
            std::fs::read(super::manifest_path(&root)).unwrap(),
            original
        );
        let sodium = manifest.items[0].id.clone();
        let iris = manifest.items[1].id.clone();
        super::set_enabled_in(&root, &mut manifest, &sodium, false).unwrap();
        let disabled = super::disabled_content_directory(&root, &manifest.items[0])
            .unwrap()
            .join(&manifest.items[0].file_name);
        let before = std::fs::read(super::manifest_path(&root)).unwrap();
        // Iris 1.8.8 declares the project without a version pin.
        assert!(
            matches!(install("zsoi0dso"), Err(super::ContentError::Incompatible(e)) if e.contains("已禁用"))
        );
        assert_eq!(std::fs::read(super::manifest_path(&root)).unwrap(), before);
        assert!(disabled.is_file());
        super::set_enabled_in(&root, &mut manifest, &iris, false).unwrap();
        install("zsoi0dso").unwrap();
        let mut saved = super::load_manifest(&root).unwrap();
        assert_eq!(saved.items.len(), 2);
        assert!(saved.items.iter().all(|item| !item.enabled));
        assert!(saved
            .items
            .iter()
            .any(|item| item.version_id.as_deref() == Some("zsoi0dso")));
        assert_eq!(std::fs::read_dir(root.join("mods")).unwrap().count(), 0);

        // Reinstalling disabled Iris must not activate a newly fetched dependency.
        super::remove_in(&root, &mut saved, &sodium).unwrap();
        install("A99vfwJc").unwrap();
        let restored = super::load_manifest(&root).unwrap();
        assert_eq!(restored.items.len(), 2);
        assert!(restored.items.iter().all(|item| !item.enabled));
        assert!(disabled.is_file());
        assert_eq!(std::fs::read_dir(root.join("mods")).unwrap().count(), 0);
    }

    fn fixture_version(
        project: &str,
        id: &str,
        required: &[(&str, Option<&str>)],
    ) -> super::ContentVersion {
        let dependencies: Vec<_> = required
            .iter()
            .map(|(project, version)| {
                serde_json::json!({
                    "project_id":project, "version_id":version, "dependency_type":"required"
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({
            "id":id, "project_id":project, "name":project, "version_number":id,
            "version_type":"release", "date_published":"", "downloads":0,
            "game_versions":["1.21.1"], "loaders":["fabric"], "dependencies":dependencies, "files":[]
        })).unwrap()
    }

    #[test]
    fn required_project_must_be_enabled_and_match_the_pin() {
        let mut manifest = ContentManifest::default();
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id":"lib", "projectId":"lib", "versionId":"v1", "kind":"mod",
                "source":"modrinth", "name":"Library", "fileName":"lib.jar",
                "size":1, "enabled":false, "managed":true, "installedEpochMs":0
            }))
            .unwrap(),
        );
        let selected = fixture_version("game", "g", &[("lib", Some("v1"))]);
        let check = |manifest: &ContentManifest| {
            super::DependencyPlan::build(&selected, manifest, ContentKind::Mod, None, |_| {
                panic!("already installed")
            })
        };
        assert!(check(&manifest).is_err(), "disabled dependency");
        manifest.items[0].enabled = true;
        manifest.items[0].version_id = Some("v2".into());
        assert!(check(&manifest).is_err(), "wrong pinned version");
        manifest.items[0].version_id = Some("v1".into());
        assert!(check(&manifest).is_ok());
    }

    #[test]
    fn active_dependents_protect_pinned_versions_in_their_own_world() {
        let mut manifest = ContentManifest::default();
        manifest.items.push(
            serde_json::from_value(serde_json::json!({
                "id":"map", "projectId":"map", "versionId":"m1", "kind":"datapack",
                "source":"modrinth", "name":"Map", "fileName":"map.zip", "worldName":"A",
                "size":1, "enabled":true, "managed":true, "installedEpochMs":0,
                "requiredVersions":{"lib":"v1"}
            }))
            .unwrap(),
        );
        let check = |manifest: &ContentManifest, world: &str, id: &str| {
            super::DependencyPlan::build(
                &fixture_version("lib", id, &[]),
                manifest,
                ContentKind::Datapack,
                Some(world),
                |_| unreachable!(),
            )
        };
        assert!(check(&manifest, "A", "v2").is_err());
        assert!(check(&manifest, "A", "v1").is_ok());
        assert!(check(&manifest, "B", "v2").is_ok());
        manifest.items[0].enabled = false;
        assert!(check(&manifest, "A", "v2").is_ok());
    }

    #[test]
    fn dependency_graph_orders_shared_libraries_once_and_rejects_conflicts() {
        let game = fixture_version("game", "g", &[("a", None), ("b", None)]);
        let manifest = ContentManifest::default();
        let resolve = |b_pin: &str| {
            let mut calls = 0;
            let result =
                super::DependencyPlan::build(&game, &manifest, ContentKind::Mod, None, |d| {
                    calls += 1;
                    Ok(match d.project_id.as_deref().unwrap() {
                        "a" => fixture_version("a", "a1", &[("shared", Some("s1"))]),
                        "b" => fixture_version("b", "b1", &[("shared", Some(b_pin))]),
                        "shared" => fixture_version("shared", "s1", &[]),
                        _ => unreachable!(),
                    })
                });
            assert_eq!(calls, 3);
            result
        };
        let (plan, _) = resolve("s1").unwrap();
        assert_eq!(
            plan.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            ["s1", "a1", "b1"]
        );
        assert!(resolve("s2").is_err());
        for invalid in [
            fixture_version("a", "a1", &[("game", None)]),
            fixture_version("other", "a1", &[]),
        ] {
            assert!(super::DependencyPlan::build(
                &game,
                &manifest,
                ContentKind::Mod,
                None,
                |_| Ok(invalid.clone())
            )
            .is_err());
        }
    }

    #[test]
    fn batch_updates_only_selected_projects_with_newer_releases() {
        let mut manifest = ContentManifest::default();
        for index in 0..200 {
            manifest.items.push(serde_json::from_value(serde_json::json!({
                "id":index.to_string(), "projectId":format!("p{index}"), "versionId":"old",
                "kind":"mod", "source":"modrinth", "name":"demo", "fileName":"demo.jar",
                "size":11, "enabled":true, "managed":index != 5, "installedEpochMs":0
            })).unwrap());
        }
        let mut selected: HashMap<_, _> = ["3", "91"].into_iter().map(|id| {
            (id.to_owned(), super::UpdateSelection { installed: "old".into(), target: None })
        }).collect();
        let mut calls = Vec::new();
        let mut lookup = |project: &str, _| {
            calls.push(project.to_owned());
            let mut installed = fixture_version(project, "old", &[]);
            installed.version_type = "beta".into();
            installed.date_published = "2026-01-02T00:00:00Z".into();
            let mut release = fixture_version(project, "stable", &[]);
            release.date_published = "2026-01-01T12:00:00Z".into();
            let mut newer = fixture_version(project, "new", &[]);
            newer.date_published = "2026-01-02T00:00:01Z".into();
            Ok(match project {
                "p3" => vec![release, installed],
                "p91" => vec![release, installed, newer],
                _ => vec![],
            })
        };
        let updates = super::updates_for(&manifest, Some(&selected), &mut lookup).unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].item_id, "91");
        assert_eq!(updates[0].version_id, "new");
        selected.insert("removed".into(), super::UpdateSelection { installed: "old".into(), target: None });
        assert!(super::updates_for(&manifest, Some(&selected), &mut lookup).is_err());
        super::updates_for(&manifest, None, &mut lookup).unwrap();
        assert_eq!(&calls[..2], ["p3", "p91"]);
        assert_eq!(calls.len(), 4 + 199);
    }

    #[test]
    fn cached_update_keeps_disabled_mod_inactive_and_persists_each_step() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let paths = super::AppPaths::from_roots(root.join("roaming"), root.join("local"));
        let cache = paths.downloads_dir.join("content");
        fs::create_dir_all(&cache).unwrap();
        let mut manifest = ContentManifest::default();
        for (id, file) in [("first", "old.jar"), ("second", "new.jar")] {
            let cached = cache.join(format!("{id}-{file}"));
            fs::write(&cached, id).unwrap();
            let version = serde_json::from_value(serde_json::json!({
                "id": id, "project_id":"demo", "name":"demo", "version_number":id,
                "version_type":"release", "date_published":"", "downloads":0,
                "game_versions":[], "loaders":[], "dependencies":[],
                "files":[{"filename":file, "primary":true, "size":id.len(),
                    "url":"https://fixture.invalid/example.jar",
                    "hashes":{"sha1":super::file_hash::<super::Sha1>(&cached).unwrap()}}]
            })).unwrap();
            let (_, enabled) = super::DependencyPlan::build(
                &version, &manifest, ContentKind::Mod, None, |_| unreachable!(),
            ).unwrap();
            super::install_resolved_version(
                &paths, root, &super::ContentDownloads::new(&paths).unwrap(), &mut manifest,
                version, &super::InstallContentRequest {
                    instance_id: "demo".into(), version_id: id.into(),
                    kind: ContentKind::Mod, world_name: None,
                }, enabled,
            ).unwrap();
            let saved = super::load_manifest(root).unwrap();
            assert_eq!(saved.items.len(), 1);
            assert_eq!(saved.items[0].version_id.as_deref(), Some(id));
            if id == "first" {
                super::set_enabled_in(root, &mut manifest, &saved.items[0].id, false).unwrap();
            } else {
                assert!(!saved.items[0].enabled);
                let disabled = super::disabled_content_directory(root, &saved.items[0]).unwrap();
                assert_eq!(fs::read(disabled.join(file)).unwrap(), id.as_bytes());
                assert!(!disabled.join("old.jar").exists());
                fs::remove_dir(root.join("mods")).unwrap();
                super::set_enabled_in(root, &mut manifest, &saved.items[0].id, true).unwrap();
                assert_eq!(fs::read(root.join("mods").join(file)).unwrap(), id.as_bytes());
            }
        }
    }

    #[test]
    fn update_preserves_old_content_on_conflict_and_manifest_failure() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mods = root.join("mods");
        fs::create_dir(&mods).unwrap();
        let old = mods.join("old.jar");
        let new = mods.join("new.jar");
        let cache = root.join("cache");
        fs::write(&cache, b"update").unwrap();
        fs::write(&old, b"original").unwrap();
        fs::write(&new, b"unrelated").unwrap();
        let manifest = ContentManifest::default();
        let item = serde_json::from_value(serde_json::json!({
            "id":"demo", "kind":"mod", "source":"modrinth", "name":"demo",
            "fileName":"old.jar", "size":8, "enabled":true, "managed":true,
            "installedEpochMs":0, "sha512":super::file_hash::<super::Sha512>(&old).unwrap()
        })).unwrap();
        let replace = |dest: &std::path::Path, prior| {
            super::replace_content(root, &manifest, &cache, dest, prior)
        };
        assert!(replace(&new, Some(&item)).is_err());
        assert_eq!(fs::read(&new).unwrap(), b"unrelated");
        assert_eq!(fs::read(&old).unwrap(), b"original");
        assert!(!root.join(".nacl/backups").exists());
        fs::remove_file(&new).unwrap();
        fs::write(&old, b"modified").unwrap();
        assert!(replace(&new, Some(&item)).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"modified");
        assert!(!new.exists());
        fs::write(&old, b"original").unwrap();
        let path = super::manifest_path(root);
        fs::create_dir_all(&path).unwrap();
        for (dest, prior) in [(&new, None), (&new, Some(&item)), (&old, Some(&item))] {
            assert!(replace(dest, prior).is_err());
            assert_eq!(fs::read(&old).unwrap(), b"original");
            assert_eq!(fs::read_dir(&mods).unwrap().count(), 1);
        }
        fs::remove_dir(path).unwrap();
        replace(&new, Some(&item)).unwrap();
        assert_eq!(fs::read(new).unwrap(), b"update");
        assert!(!old.exists());
        let backup = fs::read_dir(root.join(".nacl/backups")).unwrap().next().unwrap().unwrap();
        assert_eq!(fs::read(backup.path()).unwrap(), b"original");
    }

    #[test]
    fn rollback_does_not_overwrite_a_new_file_at_the_original_path() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("old.jar");
        let new = temp.path().join("new.jar");
        std::fs::write(&old, b"original").unwrap();
        std::fs::write(&new, b"new").unwrap();
        assert!(super::move_to_vacant_path(&old, &new).is_err());
        assert_eq!(std::fs::read(old).unwrap(), b"original");
        assert_eq!(std::fs::read(new).unwrap(), b"new");
    }

    #[test]
    fn manifest_write_failure_restores_enabled_disabled_and_removed_files() {
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("mods")).unwrap();
        let original = root.join("mods/demo.jar");
        fs::write(&original, b"player-data").unwrap();
        let mut manifest = ContentManifest::default();
        manifest.items.push(serde_json::from_value(serde_json::json!({
            "id":"demo", "kind":"mod", "source":"local", "name":"demo",
            "fileName":"demo.jar", "size":11, "enabled":true,
            "managed":true, "installedEpochMs":0
        })).unwrap());
        let disabled = super::disabled_content_directory(root, &manifest.items[0])
            .unwrap().join("demo.jar");
        let path = super::manifest_path(root);
        // A directory at the manifest path forces persist() to fail after the move.
        fs::create_dir_all(&path).unwrap();
        assert!(super::set_enabled_in(root, &mut manifest, "demo", false).is_err());
        assert_eq!(fs::read(&original).unwrap(), b"player-data");
        assert!(manifest.items[0].enabled);
        assert!(!disabled.exists());
        assert!(super::remove_in(root, &mut manifest, "demo").is_err());
        assert_eq!(fs::read(&original).unwrap(), b"player-data");
        assert_eq!(manifest.items.len(), 1);
        fs::rename(&original, &disabled).unwrap();
        manifest.items[0].enabled = false;
        assert!(super::set_enabled_in(root, &mut manifest, "demo", true).is_err());
        assert!(!manifest.items[0].enabled);
        assert!(super::remove_in(root, &mut manifest, "demo").is_err());
        assert_eq!(fs::read(&disabled).unwrap(), b"player-data");
        assert!(!original.exists());
        assert_eq!(manifest.items.len(), 1);
        assert_eq!(fs::read_dir(root.join(".nacl/trash")).unwrap().count(), 0);
    }

    #[test]
    fn content_changes_preserve_completed_moves_on_later_failure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("mods")).unwrap();
        let mut manifest = ContentManifest::default();
        for id in ["first", "second"] {
            manifest.items.push(serde_json::from_value(serde_json::json!({
                "id":id, "kind":"mod", "source":"local", "name":id,
                "fileName":format!("{id}.jar"), "size":1, "enabled":true,
                "managed":true, "installedEpochMs":0
            })).unwrap());
        }
        std::fs::write(root.join("mods/first.jar"), b"x").unwrap();
        super::set_enabled_in(root, &mut manifest, "first", false).unwrap();
        assert!(super::set_enabled_in(root, &mut manifest, "second", false).is_err());
        let mut saved = super::load_manifest(root).unwrap();
        assert!(!saved.items[0].enabled);
        assert!(saved.items[1].enabled);
        super::set_enabled_in(root, &mut saved, "first", true).unwrap();
        assert_eq!(std::fs::read(root.join("mods/first.jar")).unwrap(), b"x");
        super::remove_in(root, &mut saved, "first").unwrap();
        assert_eq!(super::load_manifest(root).unwrap().items.len(), 1);
        assert!(!root.join("mods/first.jar").exists());
        assert_eq!(std::fs::read_dir(root.join(".nacl/trash")).unwrap().count(), 1);
    }

    #[test]
    fn empty_manifest_uses_current_schema() {
        let manifest = ContentManifest::default();
        assert_eq!(manifest.schema_version, CONTENT_SCHEMA_VERSION);
        assert!(manifest.items.is_empty());
        let _ = ContentKind::Mod;
    }

    #[test]
    fn rejects_modpack_path_traversal_and_missing_hashes() {
        assert!(safe_relative_path("../mods/escape.jar").is_err());
        assert!(safe_relative_path("C:\\mods\\escape.jar").is_err());
        let index = ModpackIndex {
            format_version: 1,
            game: "minecraft".to_string(),
            version_id: "1.0.0".to_string(),
            name: "Test Pack".to_string(),
            summary: None,
            files: vec![ModpackFile {
                path: "mods/example.jar".to_string(),
                hashes: HashMap::new(),
                env: None,
                downloads: vec!["https://cdn.modrinth.com/example.jar".to_string()],
                file_size: 1,
            }],
            dependencies: HashMap::from([("minecraft".to_string(), "1.20.1".to_string())]),
        };
        assert!(validate_modpack_index(&index).is_err());
    }

    #[test]
    fn maps_modpack_forge_version_to_official_maven_coordinate() {
        let index = ModpackIndex {
            format_version: 1,
            game: "minecraft".to_string(),
            version_id: "1".to_string(),
            name: "Pack".to_string(),
            summary: None,
            files: Vec::new(),
            dependencies: HashMap::from([
                ("minecraft".to_string(), "1.20.1".to_string()),
                ("forge".to_string(), "47.4.0".to_string()),
            ]),
        };
        assert_eq!(
            modpack_loader(&index).unwrap(),
            (GameLoader::Forge, Some("1.20.1-47.4.0".to_string()))
        );
    }

    #[test]
    fn reads_modrinth_camel_case_file_size() {
        let index: ModpackIndex = serde_json::from_value(serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "1",
            "name": "Pack",
            "files": [{
                "path": "mods/example.jar",
                "hashes": { "sha1": "0000000000000000000000000000000000000000" },
                "downloads": ["https://cdn.modrinth.com/example.jar"],
                "fileSize": 42
            }],
            "dependencies": { "minecraft": "1.20.1" }
        }))
        .expect("Modrinth index should deserialize");
        assert_eq!(index.files[0].file_size, 42);
    }

    #[test]
    fn reads_fabric_mod_metadata_and_dependencies() {
        let (metadata, _) = parse_fabric_metadata(
            r#"{
                "id":"example", "name":"Example Mod", "version":"1.2.3",
                "description":"A local mod
with two lines", "authors":["NaCL"],
                "depends":{"fabricloader":">=0.16", "minecraft":["1.21.x"]},
                "suggests":{"modmenu":"*"}
            }"#,
        )
        .expect("Fabric metadata should parse");
        assert_eq!(metadata.mod_ids, vec!["example"]);
        assert_eq!(metadata.name, "Example Mod");
        assert_eq!(metadata.description, "A local mod\nwith two lines");
        assert_eq!(metadata.dependencies.len(), 3);
        assert!(metadata
            .dependencies
            .iter()
            .any(|dependency| { dependency.id == "fabricloader" && dependency.mandatory }));
        assert!(metadata
            .dependencies
            .iter()
            .any(|dependency| { dependency.id == "modmenu" && !dependency.mandatory }));
    }

    #[test]
    fn discovers_fabric_nested_mod_ids() {
        let nested = fabric_test_jar(
            r#"{"schemaVersion":1,"id":"fabric-resource-loader-v0","version":"1.0.0"}"#,
            None,
        );
        let outer = fabric_test_jar(
            r#"{
                "schemaVersion":1,
                "id":"fabric-api",
                "version":"1.0.0",
                "jars":[{"file":"META-INF/jars/resource-loader.jar"}]
            }"#,
            Some(("META-INF/jars/resource-loader.jar", nested)),
        );
        let mut file = NamedTempFile::new().expect("temporary mod should be created");
        file.write_all(&outer)
            .expect("temporary mod should be written");

        let metadata = inspect_mod_file(file.path()).expect("nested Fabric metadata should parse");
        assert_eq!(metadata.mod_ids, vec!["fabric-api"]);
        assert_eq!(metadata.provided_mod_ids, vec!["fabric-resource-loader-v0"]);
    }

    #[test]
    fn rejects_unsafe_fabric_nested_mod_paths() {
        let outer = fabric_test_jar(
            r#"{
                "schemaVersion":1,
                "id":"unsafe-example",
                "version":"1.0.0",
                "jars":[{"file":"../escape.jar"}]
            }"#,
            None,
        );
        let mut file = NamedTempFile::new().expect("temporary mod should be created");
        file.write_all(&outer)
            .expect("temporary mod should be written");

        let error = inspect_mod_file(file.path()).expect_err("unsafe nested path must be rejected");
        assert!(error.contains("路径不安全"));
    }

    fn fabric_test_jar(metadata: &str, nested: Option<(&str, Vec<u8>)>) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("fabric.mod.json", SimpleFileOptions::default())
            .expect("metadata entry should start");
        writer
            .write_all(metadata.as_bytes())
            .expect("metadata should be written");
        if let Some((path, contents)) = nested {
            writer
                .start_file(path, SimpleFileOptions::default())
                .expect("nested entry should start");
            writer
                .write_all(&contents)
                .expect("nested jar should be written");
        }
        writer
            .finish()
            .expect("test jar should finish")
            .into_inner()
    }

    #[test]
    fn reads_forge_toml_mod_metadata() {
        let metadata = parse_forge_metadata(
            r#"
                modLoader="javafml"
                loaderVersion="[52,)"
                license="MIT"
                [[mods]]
                modId="example"
                version="2.0.0"
                displayName="Forge Example"
                authors="NaCL Team"
                description='''Example description'''
                [[dependencies.example]]
                modId="forge"
                mandatory=true
                versionRange="[52,)"
            "#,
            "forge",
        )
        .expect("Forge metadata should parse");
        assert_eq!(metadata.mod_ids, vec!["example"]);
        assert_eq!(metadata.name, "Forge Example");
        assert_eq!(metadata.dependencies[0].id, "forge");
        assert!(metadata.dependencies[0].mandatory);
    }
}
