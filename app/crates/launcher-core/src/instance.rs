use crate::data::{is_reparse as is_link, load_or_create_settings, AppPaths, DataError, LauncherSettings, SettingsEdit};
use crate::game_directory::GameDirectoryChoice;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub const INSTANCE_SCHEMA_VERSION: u32 = 2;
const SHARED_INSTANCE_SCHEMA_VERSION: u32 = 3;

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceConfig {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub game_version: String,
    pub loader: LoaderConfig,
    pub game_directory: PathBuf,
    #[serde(default)]
    pub source: InstanceSource,
    #[serde(default)]
    pub game_directory_mode: GameDirectoryChoice,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_directory: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub can_rollback: bool,
    pub java: JavaSelection,
    pub memory: MemorySettings,
    #[serde(default)]
    pub display: DisplaySettings,
    #[serde(default)]
    pub advanced: AdvancedSettings,
    #[serde(default)]
    pub installation: InstallationInfo,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstanceSource {
    #[default]
    Managed,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GameLoader {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderConfig {
    pub kind: GameLoader,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
}

impl LoaderConfig {
    pub fn vanilla() -> Self {
        Self {
            kind: GameLoader::Vanilla,
            version: None,
            profile_id: None,
        }
    }

    pub fn modded(kind: GameLoader, version: String, profile_id: String) -> Self {
        Self {
            kind,
            version: Some(version),
            profile_id: Some(profile_id),
        }
    }

    pub fn is_vanilla(&self) -> bool {
        self.kind == GameLoader::Vanilla
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LoaderConfigWire {
    Legacy(GameLoader),
    Current {
        kind: GameLoader,
        version: Option<String>,
        #[serde(rename = "profileId")]
        profile_id: Option<String>,
    },
}

impl<'de> Deserialize<'de> for LoaderConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        match LoaderConfigWire::deserialize(deserializer)? {
            LoaderConfigWire::Legacy(kind) => Ok(Self {
                kind,
                version: None,
                profile_id: None,
            }),
            LoaderConfigWire::Current {
                kind,
                version,
                profile_id,
            } => Ok(Self {
                kind,
                version,
                profile_id,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum JavaSelection {
    Auto,
    Custom { path: PathBuf },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySettings {
    pub minimum_mb: u32,
    pub maximum_mb: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplaySettings {
    pub mode: WindowMode,
    pub width: u32,
    pub height: u32,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            mode: WindowMode::Windowed,
            width: 1280,
            height: 720,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvancedSettings {
    pub jvm_arguments: String,
    pub game_arguments: String,
    pub debug_logging: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallationState {
    #[default]
    Incomplete,
    Ready,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationInfo {
    pub state: InstallationState,
    pub installed_epoch_ms: Option<u128>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceRequest {
    pub name: String,
    pub game_version: String,
}

#[derive(Debug)]
pub enum InstanceError {
    Data(DataError),
    InvalidName,
    InvalidGameVersion,
    InvertedMemoryRange(MemorySettings),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidConfig {
        path: PathBuf,
        source: serde_json::Error,
    },
    InvalidConfigStructure(PathBuf),
    InstanceNotFound(String),
    InvalidInstanceValue(&'static str),
    External(String),
    SerializeConfig(serde_json::Error),
}

impl fmt::Display for InstanceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(error) => error.fmt(formatter),
            Self::InvalidName => write!(formatter, "实例名称不能为空、过长或包含控制字符"),
            Self::InvalidGameVersion => {
                write!(formatter, "游戏版本标识为空或包含不支持的字符")
            }
            Self::InvertedMemoryRange(memory) => write!(
                formatter,
                "最小内存（{} MB）不能超过最大内存（{} MB），请调整后再保存",
                memory.minimum_mb, memory.maximum_mb
            ),
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
            Self::InvalidConfig { path, source } => {
                write!(formatter, "实例配置 {} 无效：{source}", path.display())
            }
            Self::InvalidConfigStructure(path) => {
                write!(formatter, "实例配置 {} 的目录结构无效", path.display())
            }
            Self::InstanceNotFound(id) => write!(formatter, "找不到实例 {id}"),
            Self::InvalidInstanceValue(message) => write!(formatter, "实例设置无效：{message}"),
            Self::External(message) => write!(formatter, "无法添加外部版本：{message}"),
            Self::SerializeConfig(source) => write!(formatter, "无法序列化实例配置：{source}"),
        }
    }
}

impl std::error::Error for InstanceError {}

impl From<DataError> for InstanceError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

pub type InstanceResult<T> = Result<T, InstanceError>;

pub fn list_instances() -> InstanceResult<Vec<InstanceConfig>> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    list_instances_in(&paths)
}

pub fn create_instance(request: CreateInstanceRequest) -> InstanceResult<InstanceConfig> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    create_instance_in(&paths, request)
}

pub fn select_instance(instance_id: String) -> InstanceResult<LauncherSettings> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    select_instance_in(&paths, &instance_id)
}

pub fn import_game_version(version_directory: String, choice: GameDirectoryChoice) -> InstanceResult<InstanceConfig> {
    let paths = AppPaths::resolve()?;
    import_game_version_in(&paths, version_directory, choice)
}

// Import scans active and recycled records separately. Keep moves between those
// lists and publication of a version with its record outside that scan.
fn exclude_import(paths: &AppPaths) -> InstanceResult<fs::File> {
    let lock = crate::data::open_lock_file(&paths.instances_dir.join(".import.lock"))?;
    lock.try_lock_shared().map_err(|error| InstanceError::External(format!("导入正在进行或无法锁定记录目录：{error}")))?;
    Ok(lock)
}

pub fn import_game_version_in(paths: &AppPaths, version_directory: String, choice: GameDirectoryChoice) -> InstanceResult<InstanceConfig> {
    if !safe_version_component(&version_directory) || version_directory.chars().count() > 64 {
        return Err(InstanceError::InvalidInstanceValue("版本目录名称无效"));
    }
    let metadata = fs::symlink_metadata(&paths.instances_dir)
        .map_err(|source| io_error("读取实例记录目录", &paths.instances_dir, source))?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(InstanceError::InvalidInstanceValue("实例记录目录必须为普通目录"));
    }
    let lock = crate::data::open_lock_file(&paths.instances_dir.join(".import.lock"))?;
    lock.try_lock().map_err(|error| InstanceError::External(format!("导入正在进行或无法锁定记录目录：{error}")))?;
    let report = crate::game_directory::discover(&paths.minecraft_root).map_err(InstanceError::External)?;
    let found = report.versions.into_iter().find(|item| item.version_directory == version_directory)
        .ok_or(InstanceError::InvalidInstanceValue("找不到有效的版本目录"))?;
    crate::game_directory::resolve_profile(&paths.minecraft_root, &version_directory, choice)
        .map_err(InstanceError::External)?;
    let game_version = found.game_version.ok_or(InstanceError::InvalidInstanceValue("无法确定游戏基础版本"))?;
    let kind = match found.loader.as_str() {
        "vanilla" => GameLoader::Vanilla, "fabric" => GameLoader::Fabric,
        "quilt" => GameLoader::Quilt, "forge" => GameLoader::Forge,
        "neoforge" => GameLoader::NeoForge,
        _ => return Err(InstanceError::InvalidInstanceValue("无法确定加载器")),
    };
    for existing in list_instances_in(paths)? {
        if existing.version_directory.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(&version_directory)) {
            if existing.source == InstanceSource::External && existing.game_directory_mode == choice {
                return Ok(existing);
            }
            return Err(InstanceError::InvalidInstanceValue("版本目录已注册，不能更改已有实例目录模式"));
        }
    }
    if list_deleted_instances_in(paths)?.iter().any(|item|
        item.version_directory.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(&version_directory))) {
        return Err(InstanceError::InvalidInstanceValue("版本已在回收区，请先恢复"));
    }
    let settings = load_or_create_settings(paths)?;
    let id = Uuid::new_v4().simple().to_string();
    let instance = InstanceConfig {
        schema_version: SHARED_INSTANCE_SCHEMA_VERSION,
        id: id.clone(), name: version_directory.clone(), game_version,
        loader: LoaderConfig { kind, version: found.loader_version, profile_id: None },
        game_directory: PathBuf::from("game"), source: InstanceSource::External,
        game_directory_mode: choice, version_directory: Some(version_directory),
        can_rollback: false, java: JavaSelection::Auto,
        memory: MemorySettings { minimum_mb: 1024, maximum_mb: settings.default_memory_mb },
        display: DisplaySettings { width: settings.default_window_width, height: settings.default_window_height, ..DisplaySettings::default() },
        advanced: AdvancedSettings::default(),
        installation: InstallationInfo { state: InstallationState::Ready, installed_epoch_ms: None },
    };
    validate_instance(&instance)?;
    let staging = tempfile::Builder::new().prefix(".import-").tempdir_in(&paths.instances_dir)
        .map_err(|source| io_error("创建导入记录暂存目录", &paths.instances_dir, source))?;
    let config = staging.path().join("instance.json");
    fs::write(&config, serde_json::to_vec_pretty(&instance).map_err(InstanceError::SerializeConfig)?)
        .map_err(|source| io_error("写入导入记录", &config, source))?;
    move_directory(staging.path(), &paths.instances_dir.join(&id), "完成导入记录")?;
    Ok(instance)
}

pub fn update_instance(instance: InstanceConfig) -> InstanceResult<InstanceConfig> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    update_instance_in(&paths, instance)
}

pub fn duplicate_instance(instance_id: String) -> InstanceResult<InstanceConfig> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    duplicate_instance_in(&paths, &instance_id)
}

pub fn delete_instance(instance_id: String) -> InstanceResult<LauncherSettings> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    delete_instance_in(&paths, &instance_id)
}

pub fn list_deleted_instances() -> InstanceResult<Vec<RecycledInstance>> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    recycle_entries_in(&paths)
}

pub fn restore_instance(instance_id: String) -> InstanceResult<InstanceConfig> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    restore_instance_in(&paths, &instance_id)
}

pub fn permanently_delete_instance(instance_id: String, recycle_id: String) -> InstanceResult<()> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    let _record = crate::data::lock_instance_record(&paths, &instance_id)?;
    permanently_delete_instance_in(&paths, &instance_id, &recycle_id)
}

fn deleted_instances_dir(paths: &AppPaths) -> PathBuf {
    paths.instances_dir.join(".deleted")
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycledInstance {
    #[serde(flatten)]
    pub instance: InstanceConfig,
    pub recycle_id: String,
}

const RECYCLE_MARKER: &str = ".recycle-id";

fn recycle_id(directory: &Path) -> InstanceResult<String> {
    let path = directory.join(RECYCLE_MARKER);
    match fs::symlink_metadata(&path) {
        // Records parked by older versions have no marker until recycled again.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok("legacy".into()),
        Err(e) => Err(io_error("读取回收标识", &path, e)),
        Ok(m) if m.is_file() && !is_link(&m) && m.len() == 32 =>
            fs::read_to_string(&path).map_err(|e| io_error("读取回收标识", &path, e)),
        _ => Err(InstanceError::InvalidInstanceValue("回收标识无效")),
    }
}

pub fn recycle_entries_in(paths: &AppPaths) -> InstanceResult<Vec<RecycledInstance>> {
    let deleted = deleted_instances_dir(paths);
    list_deleted_instances_in(paths)?.into_iter().map(|instance| {
        let recycle_id = recycle_id(&deleted.join(&instance.id))?;
        Ok(RecycledInstance { instance, recycle_id })
    }).collect()
}

fn verify_deleted_instances_dir(paths: &AppPaths, deleted_dir: &Path) -> InstanceResult<()> {
    let metadata = fs::symlink_metadata(deleted_dir)
        .map_err(|source| io_error("读取已删除实例目录", deleted_dir, source))?;
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err(InstanceError::InvalidInstanceValue("回收区必须是真实目录"));
    }
    let root = fs::canonicalize(&paths.instances_dir)
        .map_err(|source| io_error("读取实例目录", &paths.instances_dir, source))?;
    let deleted = fs::canonicalize(deleted_dir)
        .map_err(|source| io_error("读取已删除实例目录", deleted_dir, source))?;
    if deleted.parent() != Some(root.as_path()) {
        return Err(InstanceError::InvalidInstanceValue(
            "回收区必须位于当前实例目录内",
        ));
    }
    Ok(())
}

pub fn list_deleted_instances_in(paths: &AppPaths) -> InstanceResult<Vec<InstanceConfig>> {
    let deleted_dir = deleted_instances_dir(paths);
    if !deleted_dir.exists() {
        return Ok(Vec::new());
    }
    verify_deleted_instances_dir(paths, &deleted_dir)?;
    let mut deleted_paths = paths.clone();
    deleted_paths.instances_dir = deleted_dir;
    list_instances_in(&deleted_paths)
}

pub fn list_instances_in(paths: &AppPaths) -> InstanceResult<Vec<InstanceConfig>> {
    let mut instances = Vec::new();
    let entries = fs::read_dir(&paths.instances_dir)
        .map_err(|source| io_error("读取实例目录", &paths.instances_dir, source))?;

    for entry in entries {
        let entry =
            entry.map_err(|source| io_error("读取实例目录项", &paths.instances_dir, source))?;
        if !entry
            .file_type()
            .map_err(|source| io_error("读取实例目录项类型", &entry.path(), source))?
            .is_dir()
        {
            continue;
        }

        let folder_name = entry.file_name();
        if folder_name.to_string_lossy().starts_with('.') {
            continue;
        }

        let config_path = entry.path().join("instance.json");
        if !config_path.is_file() {
            continue;
        }

        let contents = fs::read_to_string(&config_path)
            .map_err(|source| io_error("读取实例配置", &config_path, source))?;
        let mut instance: InstanceConfig =
            serde_json::from_str(&contents).map_err(|source| InstanceError::InvalidConfig {
                path: config_path.clone(),
                source,
            })?;
        let needs_migration = instance.schema_version == 1 && instance.loader.is_vanilla();
        if needs_migration {
            instance.schema_version = INSTANCE_SCHEMA_VERSION;
        }
        if !valid_layout_schema(&instance)
            || instance.id != folder_name.to_string_lossy()
            || !valid_version_directory(&instance)
            || !valid_loader_for_instance(&instance)
            || instance.game_directory != Path::new("game")
        {
            return Err(InstanceError::InvalidConfigStructure(config_path));
        }
        if needs_migration {
            persist_instance_config(&entry.path(), &config_path, &instance)?;
        }
        instances.push(instance);
    }

    instances.sort_by(|left: &InstanceConfig, right: &InstanceConfig| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(instances)
}

pub(crate) fn find_instance_in(paths: &AppPaths, id: &str) -> InstanceResult<InstanceConfig> {
    list_instances_in(paths)?
        .into_iter()
        .find(|candidate| candidate.id == id)
        .ok_or_else(|| InstanceError::InstanceNotFound(id.to_owned()))
}

fn safe_version_component(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || "<>:\\/\"|?*!;".contains(c))
        && !matches!(
            name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase().as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5"
            | "COM6" | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4"
            | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9" | "COM¹" | "COM²" | "COM³"
            | "LPT¹" | "LPT²" | "LPT³" | "CONIN$" | "CONOUT$"
        )
}

fn valid_version_directory(instance: &InstanceConfig) -> bool {
    instance.version_directory.as_deref().is_none_or(safe_version_component)
        && instance.id.len() == 32
        && instance.id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_layout_schema(instance: &InstanceConfig) -> bool {
    if instance.source == InstanceSource::External && (instance.version_directory.is_none() || instance.can_rollback) {
        return false;
    }
    if instance.source == InstanceSource::Managed && instance.game_directory_mode != GameDirectoryChoice::Version {
        return false;
    }
    if instance.version_directory.is_some() {
        instance.schema_version == SHARED_INSTANCE_SCHEMA_VERSION
    } else {
        instance.schema_version == INSTANCE_SCHEMA_VERSION
    }
}

fn version_directory_name(paths: &AppPaths, name: &str) -> InstanceResult<String> {
    let cleaned: String = name.chars().take(64).map(|c| {
        if c.is_control() || "<>:\\/\"|?*!;".contains(c) { '_' } else { c }
    }).collect();
    let cleaned = cleaned.trim_matches(['.', ' ']);
    let base = if safe_version_component(cleaned) { cleaned.to_owned() } else { format!("实例 {cleaned}").trim_end().to_owned() };
    // A recycled game is parked outside versions/ but still needs its original path on restore.
    let reserved: HashSet<_> = list_instances_in(paths)?
        .into_iter()
        .chain(list_deleted_instances_in(paths)?)
        .filter_map(|instance| instance.version_directory)
        .map(|name| name.to_lowercase())
        .collect();
    for suffix in 1..=999 {
        let candidate = if suffix == 1 { base.clone() } else { format!("{base} ({suffix})") };
        if reserved.contains(&candidate.to_lowercase()) {
            continue;
        }
        let path = paths.minecraft_root.join("versions").join(&candidate);
        if matches!(fs::symlink_metadata(&path), Err(error) if error.kind() == io::ErrorKind::NotFound) {
            return Ok(candidate);
        }
    }
    Err(InstanceError::InvalidInstanceValue("无法分配版本目录名"))
}

impl InstanceConfig {
    pub(crate) fn version_name(&self) -> InstanceResult<&str> {
        self.version_directory.as_deref().filter(|name| safe_version_component(name))
            .ok_or(InstanceError::InvalidInstanceValue("请先迁移旧实例"))
    }

    pub(crate) fn version_path(&self, paths: &AppPaths) -> InstanceResult<PathBuf> {
        let versions = paths.minecraft_root.join("versions");
        let path = versions.join(self.version_name()?);
        if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_dir()) {
        return Err(InstanceError::InvalidInstanceValue("共享游戏目录缺失或为链接"));
    }
    let canonical = fs::canonicalize(&path)
            .map_err(|source| io_error("读取共享游戏目录", &path, source))?;
        let root = fs::canonicalize(&versions)
            .map_err(|source| io_error("读取共享版本根目录", &versions, source))?;
        if canonical.parent() != Some(root.as_path()) || canonical.file_name() != path.file_name() || !canonical.is_dir() {
            return Err(InstanceError::InvalidInstanceValue("共享游戏目录路径不安全"));
        }
        Ok(path)
    }

    pub fn game_path(&self, paths: &AppPaths) -> InstanceResult<PathBuf> {
        let version = self.version_path(paths)?;
        if self.source == InstanceSource::External && self.game_directory_mode == GameDirectoryChoice::Root {
            Ok(paths.minecraft_root.clone())
        } else {
            Ok(version)
        }
    }

    pub(crate) fn cached_profile(&self) -> &str {
        self.loader.profile_id.as_deref().unwrap_or(&self.game_version)
    }
}

pub(crate) struct AssetIndexRevision {
    pub original_id: String,
    pub local_id: String,
    pub sha1: String,
}

enum VersionSource<'a> {
    Cache(Option<&'a AssetIndexRevision>),
    Installed,
}

pub(crate) fn write_version_files(
    paths: &AppPaths,
    instance: &InstanceConfig,
    target: &Path,
    revision: Option<&AssetIndexRevision>,
) -> InstanceResult<()> {
    let profile = instance.cached_profile();
    let metadata = paths.versions_dir.join(format!("{profile}.json"));
    let client = paths.versions_dir.join(format!("{profile}.jar"));
    let client = if client.is_file() {
        client
    } else {
        paths
            .versions_dir
            .join(format!("{}.jar", instance.game_version))
    };
    publish_version_files(
        instance,
        target,
        metadata,
        &client,
        VersionSource::Cache(revision),
    )
}

fn publish_version_files(
    instance: &InstanceConfig,
    target: &Path,
    metadata: PathBuf,
    client: &Path,
    source: VersionSource<'_>,
) -> InstanceResult<()> {
    let name = instance.version_name()?;
    for path in [metadata.as_path(), client] {
        let info = fs::symlink_metadata(path).map_err(|e| io_error("检查版本文件", path, e))?;
        if !info.is_file() || is_link(&info) {
            return Err(InstanceError::InvalidInstanceValue(
                "版本配置和客户端必须是普通文件",
            ));
        }
    }
    let mut json: serde_json::Value = if matches!(source, VersionSource::Cache(_)) {
        let raw =
            fs::read(&metadata).map_err(|source| io_error("读取启动配置", &metadata, source))?;
        serde_json::from_slice(&raw).map_err(|source| InstanceError::InvalidConfig {
            path: metadata.clone(),
            source,
        })?
    } else {
        crate::game_directory::read_profile_file(&metadata).map_err(InstanceError::External)?
    };
    let object = json
        .as_object_mut()
        .ok_or(InstanceError::InvalidConfigStructure(metadata))?;
    if let VersionSource::Cache(revision) = source {
        if let Some(revision) = revision {
            let index = object
                .get_mut("assetIndex")
                .and_then(serde_json::Value::as_object_mut)
                .ok_or(InstanceError::InvalidInstanceValue("启动配置缺少资源索引"))?;
            if index.get("id").and_then(|v| v.as_str()) != Some(&revision.original_id)
                || !index
                    .get("sha1")
                    .and_then(|v| v.as_str())
                    .is_some_and(|hash| hash.eq_ignore_ascii_case(&revision.sha1))
            {
                return Err(InstanceError::InvalidInstanceValue(
                    "启动配置与已下载的资源索引不一致",
                ));
            }
            index.insert("id".into(), revision.local_id.clone().into());
            if object.get("assets").and_then(|v| v.as_str()) == Some(&revision.original_id) {
                object.insert("assets".into(), revision.local_id.clone().into());
            }
        }
        // Cached loader profiles already contain the base game's arguments and libraries.
        object.remove("inheritsFrom");
        object.remove("jar");
    }
    object.insert("id".into(), serde_json::Value::String(name.to_owned()));
    let jar = target.join(format!("{name}.jar"));
    copy_file_atomically(client, &jar)?;
    let ini = target.join("PCL").join("Setup.ini");
    if !ini.exists() {
        let pcl = target.join("PCL");
        fs::create_dir_all(&pcl).map_err(|source| io_error("创建 PCL 配置目录", &pcl, source))?;
        fs::write(
            &ini,
            "VersionArgumentIndie:1\r\nVersionArgumentIndieV2:True\r\n",
        )
        .map_err(|source| io_error("设置 PCL 版本隔离", &ini, source))?;
    }
    let metadata = target.join(format!("{name}.json"));
    let contents = serde_json::to_vec_pretty(&json).map_err(InstanceError::SerializeConfig)?;
    write_atomically(&metadata, &contents)
}

fn copy_file_atomically(source: &Path, destination: &Path) -> InstanceResult<()> {
    let mut input = fs::File::open(source).map_err(|error| io_error("读取源文件", source, error))?;
    let mut output = NamedTempFile::new_in(destination.parent().expect("file has parent"))
        .map_err(|error| io_error("创建暂存文件", destination, error))?;
    io::copy(&mut input, &mut output).map_err(|error| io_error("复制文件", destination, error))?;
    output.persist(destination).map_err(|error| io_error("提交文件", destination, error.error))?;
    Ok(())
}

fn write_atomically(destination: &Path, contents: &[u8]) -> InstanceResult<()> {
    let mut output = NamedTempFile::new_in(destination.parent().expect("file has parent"))
        .map_err(|error| io_error("创建暂存文件", destination, error))?;
    output.write_all(contents).map_err(|error| io_error("写入文件", destination, error))?;
    output.as_file().sync_all().map_err(|error| io_error("同步文件", destination, error))?;
    output.persist(destination).map_err(|error| io_error("提交文件", destination, error.error))?;
    Ok(())
}

fn copy_tree(source: &Path, target: &Path, excluded: &[PathBuf], reuse: bool) -> InstanceResult<()> {
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| io_error("读取复制来源", source, error))?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(InstanceError::InvalidInstanceValue("复制来源必须是普通目录"));
    }
    // Each world adds a session lock. Avoid scanning every world for each file.
    let excluded: HashSet<&Path> = excluded.iter().map(PathBuf::as_path).collect();
    for entry in walkdir::WalkDir::new(source).min_depth(1).follow_links(false).follow_root_links(false).into_iter()
        .filter_entry(|entry| !excluded.contains(entry.path()))
    {
        let entry = entry.map_err(|error| io_error("读取复制来源", source, io::Error::other(error)))?;
        let metadata = fs::symlink_metadata(entry.path())
            .map_err(|error| io_error("读取复制来源", entry.path(), error))?;
        if is_link(&metadata) {
            return Err(InstanceError::InvalidInstanceValue("迁移和复制暂不支持链接或特殊文件"));
        }
        let relative = entry.path().strip_prefix(source).expect("entry belongs to source");
        let destination = target.join(relative);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&destination).map_err(|error| io_error("创建目录", &destination, error))?;
        } else if entry.file_type().is_file() {
            if !reuse || !destination.is_file() {
                copy_file_atomically(entry.path(), &destination)?;
            }
        } else {
            return Err(InstanceError::InvalidInstanceValue("迁移和复制暂不支持链接或特殊文件"));
        }
    }
    Ok(())
}

fn runtime_files(state: &Path) -> [PathBuf; 2] {
    [state.join("natives"), state.join(".content-task.lock")]
}

/// Existing world sessions belong to the source. Keep their locks while reading
/// save data, but do not publish session files in a copy.
pub(crate) fn lock_world_sessions(game: &Path, excluded: &mut Vec<PathBuf>) -> InstanceResult<Vec<fs::File>> {
    let mut locks = Vec::new();
    let saves = game.join("saves");
    for directory in [game, saves.as_path()] {
        match fs::symlink_metadata(directory) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
            Ok(_) => {
                return Err(InstanceError::InvalidInstanceValue(
                    "游戏和存档目录必须是普通目录",
                ))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(locks),
            Err(error) => return Err(io_error("检查存档目录", directory, error)),
        }
    }
    for entry in fs::read_dir(&saves).map_err(|error| io_error("读取存档目录", &saves, error))?
    {
        let world = entry
            .map_err(|error| io_error("读取存档目录", &saves, error))?
            .path();
        let meta =
            fs::symlink_metadata(&world).map_err(|error| io_error("检查存档", &world, error))?;
        if is_link(&meta) {
            return Err(InstanceError::InvalidInstanceValue(
                "存档目录包含链接，无法安全操作",
            ));
        }
        if !meta.is_dir() {
            continue;
        }
        let path = world.join("session.lock");
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && !is_link(&meta) => {}
            Ok(_) => return Err(InstanceError::InvalidInstanceValue("存档锁必须是普通文件")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error("检查存档锁", &path, error)),
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|error| io_error("打开存档锁", &path, error))?;
        file.try_lock()
            .map_err(|error| io_error("锁定存档，请退出游戏后重试", &path, error.into()))?;
        locks.push(file);
        excluded.push(path);
    }
    Ok(locks)
}

pub fn migrate_instance_in(paths: &AppPaths, id: &str) -> InstanceResult<InstanceConfig> {
    let mut instance = find_instance_in(paths, id)?;
    if instance.version_directory.is_some() {
        return Ok(instance);
    }
    let record = paths.instances_dir.join(id);
    let legacy_game = record.join("game");
    let versions = paths.minecraft_root.join("versions");
    instance.version_directory = Some(version_directory_name(paths, &instance.name)?);
    instance.schema_version = SHARED_INSTANCE_SCHEMA_VERSION;
    instance.can_rollback = true;
    let target = versions.join(instance.version_name()?);
    let staging = tempfile::Builder::new().prefix(".nacl-").tempdir_in(&versions)
        .map_err(|error| io_error("创建迁移暂存目录", &versions, error))?;
    let mut excluded = runtime_files(&legacy_game.join(".nacl")).to_vec();
    let _sessions = lock_world_sessions(&legacy_game, &mut excluded)?;
    copy_tree(&legacy_game, staging.path(), &excluded, false)?;
    let legacy_state = record.join(".nacl");
    if legacy_state.is_dir() {
        let state = staging.path().join(".nacl");
        fs::create_dir_all(&state).map_err(|error| io_error("创建实例状态目录", &state, error))?;
        copy_tree(&legacy_state, &state, &runtime_files(&legacy_state), false)?;
    }
    if instance.installation.state == InstallationState::Ready {
        for (source, target) in [
            (paths.cache_dir.join("assets"), &paths.assets_dir),
            (paths.cache_dir.join("libraries"), &paths.libraries_dir),
        ] {
            if source.is_dir() {
                copy_tree(&source, target, &[], true)?;
            }
        }
        write_version_files(paths, &instance, staging.path(), None)?;
        crate::maintenance::verify_migrated_files(paths, &instance, staging.path())?;
    }
    let _publication = exclude_import(paths)?;
    move_directory(staging.path(), &target, "发布共享版本目录")?;
    if let Err(error) = persist_instance_config(&record, &record.join("instance.json"), &instance) {
        fs::rename(&target, staging.path())
            .map_err(|error| io_error("撤回共享版本目录", &target, error))?;
        return Err(error);
    }
    Ok(instance)
}

pub fn rollback_instance_in(paths: &AppPaths, id: &str) -> InstanceResult<InstanceConfig> {
    let mut instance = find_instance_in(paths, id)?;
    if instance.source == InstanceSource::External {
        return Err(InstanceError::InvalidInstanceValue("外部版本不能回退"));
    }
    let record = paths.instances_dir.join(id);
    let game = record.join("game");
    if !instance.can_rollback || instance.version_directory.is_none() {
        return Err(InstanceError::InvalidInstanceValue("只有从旧布局迁移的实例可以回退"));
    }
    let shared = instance.game_path(paths)?;
    let _directory = crate::data::lock_game_directory(&shared)?;
    let name = instance.version_name()?;
    let mut excluded = vec![
        shared.join(format!("{name}.json")),
        shared.join(format!("{name}.jar")),
        shared.join("PCL"),
        shared.join(".nacl"),
    ];
    let _sessions = lock_world_sessions(&shared, &mut excluded)?;
    let staging = tempfile::tempdir_in(&record)
        .map_err(|error| io_error("创建回退暂存目录", &record, error))?;
    copy_tree(&shared, staging.path(), &excluded, false)?;
    let state = record.join(".nacl");
    let shared_state = shared.join(".nacl");
    let staged_state = tempfile::tempdir_in(&record)
        .map_err(|error| io_error("创建内容状态暂存目录", &record, error))?;
    if shared_state.is_dir() {
        copy_tree(&shared_state, staged_state.path(), &runtime_files(&shared_state), false)?;
    }
    let state_backup = record.join(format!(".state-backup-{}", Uuid::new_v4().simple()));
    let backup = record.join(format!(".legacy-backup-{}", Uuid::new_v4().simple()));
    let backed_up = game.is_dir();
    if backed_up {
        move_directory(&game, &backup, "备份旧游戏目录")?;
    }
    let mut published = false;
    let mut state_backed_up = false;
    let mut state_published = false;
    let result = (|| {
        fs::rename(staging.path(), &game)
            .map_err(|error| io_error("恢复旧布局的游戏目录", &game, error))?;
        published = true;
        if state.is_dir() {
            move_directory(&state, &state_backup, "备份旧内容状态")?;
            state_backed_up = true;
        }
        move_directory(staged_state.path(), &state, "恢复内容状态")?;
        state_published = true;
        instance.version_directory = None;
        instance.schema_version = INSTANCE_SCHEMA_VERSION;
        instance.can_rollback = false;
        persist_instance_config(&record, &record.join("instance.json"), &instance)?;
        Ok(instance)
    })();
    if result.is_err() {
        if state_published {
            move_directory(&state, staged_state.path(), "撤回内容状态")?;
        }
        if state_backed_up {
            move_directory(&state_backup, &state, "恢复旧内容状态")?;
        }
        if published {
            fs::rename(&game, staging.path())
                .map_err(|error| io_error("撤回回退目录", &game, error))?;
        }
        if backed_up {
            move_directory(&backup, &game, "恢复迁移前备份")?;
        }
    }
    result
}

pub fn create_instance_in(
    paths: &AppPaths,
    request: CreateInstanceRequest,
) -> InstanceResult<InstanceConfig> {
    create_instance_with_language_in(paths, request, true)
}

pub(crate) fn create_instance_with_language_in(
    paths: &AppPaths,
    request: CreateInstanceRequest,
    initialize_language: bool,
) -> InstanceResult<InstanceConfig> {
    create_reserved_instance_in(paths, request, initialize_language, SelectionPolicy::Always)
        .map(|(instance, _)| instance)
}

pub(crate) enum SelectionPolicy {
    Always,
    IfUnchanged(Option<String>),
}

// Reserve the new ID before its record becomes visible to other windows.
pub(crate) fn create_reserved_instance_in(
    paths: &AppPaths,
    request: CreateInstanceRequest,
    initialize_language: bool,
    selection: SelectionPolicy,
) -> InstanceResult<(InstanceConfig, fs::File)> {
    paths.initialize()?;
    let launcher_settings = load_or_create_settings(paths)?;

    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(InstanceError::InvalidName);
    }

    let game_version = request.game_version.trim();
    if game_version.is_empty()
        || game_version.len() > 40
        || !game_version
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character))
    {
        return Err(InstanceError::InvalidGameVersion);
    }

    let id = Uuid::new_v4().simple().to_string();
    let record = crate::data::lock_instance_record(paths, &id)?;
    let version_directory = version_directory_name(paths, name)?;
    let staging_dir = paths.instances_dir.join(format!(".create-{id}"));
    let final_dir = paths.instances_dir.join(&id);
    let game_dir = paths.minecraft_root.join("versions").join(&version_directory);
    let config_path = staging_dir.join("instance.json");

    fs::create_dir(&staging_dir)
        .map_err(|source| io_error("创建实例暂存目录", &staging_dir, source))?;

    let mut created_game_dir = false;
    let mut initialized_options = false;
    let result = (|| {
        fs::create_dir(&game_dir).map_err(|source| io_error("创建游戏目录", &game_dir, source))?;
        created_game_dir = true;
        if initialize_language {
            crate::language::initialize_default_language_for_version(&game_dir, &launcher_settings.default_game_language, game_version, None)
                .map_err(|source| io_error("初始化游戏语言", &game_dir, source))?;
            initialized_options = true;
        }

        let instance = InstanceConfig {
            schema_version: SHARED_INSTANCE_SCHEMA_VERSION,
            id: id.clone(),
            name: name.to_owned(),
            game_version: game_version.to_owned(),
            loader: LoaderConfig::vanilla(),
            game_directory: PathBuf::from("game"),
            source: InstanceSource::Managed,
            game_directory_mode: GameDirectoryChoice::Version,
            version_directory: Some(version_directory),
            can_rollback: false,
            java: JavaSelection::Auto,
            memory: MemorySettings {
                minimum_mb: 1024,
                maximum_mb: launcher_settings.default_memory_mb,
            },
            display: DisplaySettings {
                width: launcher_settings.default_window_width,
                height: launcher_settings.default_window_height,
                ..DisplaySettings::default()
            },
            advanced: AdvancedSettings::default(),
            installation: InstallationInfo::default(),
        };
        let mut contents =
            serde_json::to_vec_pretty(&instance).map_err(InstanceError::SerializeConfig)?;
        contents.push(b'\n');
        fs::write(&config_path, contents)
            .map_err(|source| io_error("写入实例配置", &config_path, source))?;
        fs::rename(&staging_dir, &final_dir)
            .map_err(|source| io_error("完成实例创建", &final_dir, source))?;

        remember_instance(paths, id, selection)?;
        Ok(instance)
    })();

    if result.is_err() {
        if created_game_dir {
            if initialized_options { let _ = fs::remove_file(game_dir.join("options.txt")); }
            let _ = fs::remove_dir(&game_dir);
        }
        let rollback_path = if final_dir.is_dir() {
            &final_dir
        } else {
            &staging_dir
        };
        let _ = fs::remove_dir_all(rollback_path);
    }

    result.map(|instance| (instance, record))
}

pub fn update_instance_in(
    paths: &AppPaths,
    instance: InstanceConfig,
) -> InstanceResult<InstanceConfig> {
    let current = current_for_update(paths, &instance)?;
    write_update(paths, instance, current)
}

fn current_for_update(paths: &AppPaths, instance: &InstanceConfig) -> InstanceResult<InstanceConfig> {
    let current = find_instance_in(paths, &instance.id)?;
    if instance.version_directory != current.version_directory
        || instance.can_rollback != current.can_rollback
        || instance.source != current.source
        || instance.game_directory_mode != current.game_directory_mode
    {
        return Err(InstanceError::InvalidInstanceValue("实例路径已变化，请重新加载实例"));
    }
    Ok(current)
}

/// The desktop caller holds the instance lease until the merged record is persisted.
pub fn save_instance_settings_in(
    paths: &AppPaths,
    original: &InstanceConfig,
    draft: InstanceConfig,
) -> InstanceResult<InstanceConfig> {
    if original.id != draft.id {
        return Err(InstanceError::InvalidInstanceValue("当前实例已变化，请重新打开设置"));
    }
    let current = current_for_update(paths, original)?;
    let mut merged = current.clone();
    // Only fields owned by the editor may be replayed. Java mode and path form one choice.
    macro_rules! apply_edits {
        ($($field:ident $(.$part:ident)?),+) => {
            $(if draft.$field$(.$part)? != original.$field$(.$part)? {
                merged.$field$(.$part)? = draft.$field$(.$part)?;
            })+
        };
    }
    apply_edits!(
        name, java, memory.minimum_mb, memory.maximum_mb,
        display.mode, display.width, display.height,
        advanced.jvm_arguments, advanced.game_arguments, advanced.debug_logging
    );
    write_update(paths, merged, current)
}

fn write_update(
    paths: &AppPaths,
    instance: InstanceConfig,
    current: InstanceConfig,
) -> InstanceResult<InstanceConfig> {
    validate_instance(&instance)?;
    if instance != current {
        let dir = paths.instances_dir.join(&instance.id);
        persist_instance_config(&dir, &dir.join("instance.json"), &instance)?;
    }
    Ok(instance)
}

pub fn duplicate_instance_in(
    paths: &AppPaths,
    instance_id: &str,
) -> InstanceResult<InstanceConfig> {
    let source = find_instance_in(paths, instance_id)?;
    if source.source == InstanceSource::External {
        return Err(InstanceError::InvalidInstanceValue("请在原启动器中复制外部版本后再添加"));
    }

    let id = Uuid::new_v4().simple().to_string();
    let _record = crate::data::lock_instance_record(paths, &id)?;
    let _publication = exclude_import(paths)?;
    let staging_dir = paths.instances_dir.join(format!(".create-{id}"));
    let final_dir = paths.instances_dir.join(&id);
    fs::create_dir(&staging_dir)
        .map_err(|source| io_error("创建实例副本暂存目录", &staging_dir, source))?;

    let mut published_game: Option<PathBuf> = None;
    let result = (|| {
        let source_game = if source.version_directory.is_some() {
            source.game_path(paths)?
        } else {
            paths.instances_dir.join(&source.id).join("game")
        };
        let mut excluded = source.version_directory.as_ref().map(|name| vec![
            source_game.join(format!("{name}.json")),
            source_game.join(format!("{name}.jar")),
        ]).unwrap_or_default();
        let _sessions = lock_world_sessions(&source_game, &mut excluded)?;
        excluded.extend(runtime_files(&source_game.join(".nacl")));
        let legacy_state = paths.instances_dir.join(&source.id).join(".nacl");
        let is_legacy = source.version_directory.is_none();
        let metadata = source.version_directory.as_ref()
            .map(|name| source_game.join(format!("{name}.json")))
            .unwrap_or_else(|| paths.versions_dir.join(format!("{}.json", source.cached_profile())));
        let asset_index = crate::language::read_language_asset_index(&paths.assets_dir, &metadata);
        let mut duplicate = source;
        duplicate.id.clone_from(&id);
        duplicate.schema_version = SHARED_INSTANCE_SCHEMA_VERSION;
        duplicate.can_rollback = false;
        duplicate.name = unique_copy_name(paths, &duplicate.name)?;
        duplicate.version_directory = Some(version_directory_name(paths, &duplicate.name)?);
        let versions = paths.minecraft_root.join("versions");
        let game_staging = tempfile::Builder::new().prefix(".nacl-").tempdir_in(&versions)
            .map_err(|error| io_error("创建副本暂存目录", &versions, error))?;
        copy_tree(&source_game, game_staging.path(), &excluded, false)?;
        let language = load_or_create_settings(paths)?.default_game_language;
        crate::language::initialize_default_language_for_version(game_staging.path(), &language, &duplicate.game_version, asset_index.as_deref())
            .map_err(|source| io_error("初始化副本游戏语言", game_staging.path(), source))?;
        if is_legacy && legacy_state.is_dir() {
            let state = game_staging.path().join(".nacl");
            fs::create_dir_all(&state).map_err(|error| io_error("创建实例状态目录", &state, error))?;
            copy_tree(&legacy_state, &state, &runtime_files(&legacy_state), false)?;
        }
        if duplicate.installation.state == InstallationState::Ready {
            if is_legacy {
                write_version_files(paths, &duplicate, game_staging.path(), None)?;
            } else {
                let client = metadata.with_extension("jar");
                publish_version_files(
                    &duplicate, game_staging.path(), metadata, &client, VersionSource::Installed,
                )?;
            }
        }
        let game_destination = versions.join(duplicate.version_name()?);
        let config_path = staging_dir.join("instance.json");
        let mut contents =
            serde_json::to_vec_pretty(&duplicate).map_err(InstanceError::SerializeConfig)?;
        contents.push(b'\n');
        fs::write(&config_path, contents)
            .map_err(|source| io_error("写入实例副本配置", &config_path, source))?;
        move_directory(game_staging.path(), &game_destination, "完成游戏目录复制")?;
        published_game = Some(game_destination);
        fs::rename(&staging_dir, &final_dir)
            .map_err(|source| io_error("完成实例复制", &final_dir, source))?;

        remember_instance(paths, id, SelectionPolicy::Always)?;
        Ok(duplicate)
    })();

    if result.is_err() {
        if let Some(game) = published_game {
            let _ = fs::remove_dir_all(game);
        }
        let rollback_path = if final_dir.is_dir() {
            &final_dir
        } else {
            &staging_dir
        };
        let _ = fs::remove_dir_all(rollback_path);
    }
    result
}

pub fn delete_instance_in(paths: &AppPaths, instance_id: &str) -> InstanceResult<LauncherSettings> {
    let mut edit = SettingsEdit::begin(paths)?;
    let instances = list_instances_in(paths)?;
    let instance = instances.iter().find(|candidate| candidate.id == instance_id)
        .ok_or_else(|| InstanceError::InstanceNotFound(instance_id.to_owned()))?;

    let settings = &mut edit.settings;
    if !settings.remember_last_instance {
        settings.selected_instance_id = None;
    } else if settings.selected_instance_id.as_deref() == Some(instance_id) {
        settings.selected_instance_id = instances
            .iter()
            .find(|candidate| candidate.id != instance_id)
            .map(|candidate| candidate.id.clone());
    }
    let instance_dir = paths.instances_dir.join(instance_id);
    let deleted_dir = deleted_instances_dir(paths);
    fs::create_dir_all(&deleted_dir)
        .map_err(|source| io_error("创建已删除实例目录", &deleted_dir, source))?;
    verify_deleted_instances_dir(paths, &deleted_dir)?;
    let deleted_instance_dir = deleted_dir.join(instance_id);
    if deleted_instance_dir.exists() {
        return Err(InstanceError::InvalidInstanceValue(
            "回收区已有相同标识的实例",
        ));
    }
    let shared_game = if instance.source == InstanceSource::Managed {
        instance.version_directory.as_ref().map(|_| instance.game_path(paths)).transpose()?
    } else { None };
    // A failed settings commit moves an external record back to the active list.
    let _publication = (instance.source == InstanceSource::External)
        .then(|| exclude_import(paths)).transpose()?;
    let _sessions = if instance.source == InstanceSource::Managed {
        let legacy = instance_dir.join("game");
        lock_world_sessions(shared_game.as_deref().unwrap_or(&legacy), &mut Vec::new())?
    } else {
        Vec::new()
    };
    // Windows refuses to rename the parent while our session handles are open.
    // The launcher's separate record lock remains held across the entire move.
    #[cfg(windows)]
    drop(_sessions);
    // The instance ID survives a restore. A previous confirmation must not erase a later save.
    write_atomically(&instance_dir.join(RECYCLE_MARKER), Uuid::new_v4().simple().to_string().as_bytes())?;
    let parked = instance_dir.join(".shared-game");
    if let Some(game) = &shared_game {
        move_directory(game, &parked, "移出共享游戏目录")?;
    }
    let result: InstanceResult<LauncherSettings> = (|| {
        move_directory(&instance_dir, &deleted_instance_dir, "移动实例到回收区")?;
        match edit.commit() {
            Ok(saved) => Ok(saved),
            Err(error) => {
                move_directory(&deleted_instance_dir, &instance_dir, "撤回实例删除")?;
                Err(error.into())
            }
        }
    })();
    if result.is_err() {
        if let Some(game) = &shared_game {
            if parked.is_dir() {
                move_directory(&parked, game, "恢复共享游戏目录")?;
            }
        }
    }
    result
}

pub fn restore_instance_in(paths: &AppPaths, instance_id: &str) -> InstanceResult<InstanceConfig> {
    let instance = list_deleted_instances_in(paths)?
        .into_iter()
        .find(|instance| instance.id == instance_id)
        .ok_or_else(|| InstanceError::InstanceNotFound(instance_id.to_owned()))?;
    let source = deleted_instances_dir(paths).join(instance_id);
    let destination = paths.instances_dir.join(instance_id);
    if destination.exists() {
        return Err(InstanceError::InvalidInstanceValue(
            "实例目录已存在，无法恢复",
        ));
    }
    let shared_game = if instance.source == InstanceSource::Managed {
        instance.version_directory.as_ref().map(|name| paths.minecraft_root.join("versions").join(name))
    } else { None };
    let _publication = exclude_import(paths)?;
    let parked = source.join(".shared-game");
    if let Some(game) = &shared_game {
        move_directory(&parked, game, "恢复共享游戏目录")?;
    }
    if let Err(error) = move_directory(&source, &destination, "恢复实例") {
        if let Some(game) = &shared_game {
            move_directory(game, &parked, "撤回共享目录恢复")?;
        }
        return Err(error);
    }
    Ok(instance)
}

pub fn permanently_delete_instance_in(paths: &AppPaths, instance_id: &str, expected_recycle_id: &str) -> InstanceResult<()> {
    if !list_deleted_instances_in(paths)?
        .iter()
        .any(|instance| instance.id == instance_id)
    {
        return Err(InstanceError::InstanceNotFound(instance_id.to_owned()));
    }
    let source = deleted_instances_dir(paths).join(instance_id);
    if recycle_id(&source)? != expected_recycle_id {
        return Err(InstanceError::InvalidInstanceValue("该实例已重新移入回收区，请核对后重新确认删除"));
    }
    fs::remove_dir_all(&source)
        .map_err(|source_error| io_error("彻底删除实例", &source, source_error))
}

fn move_directory(source: &Path, destination: &Path, action: &'static str) -> InstanceResult<()> {
    if !matches!(fs::symlink_metadata(destination), Err(error) if error.kind() == io::ErrorKind::NotFound) {
        return Err(InstanceError::InvalidInstanceValue("目标目录已经存在或无法访问"));
    }
    fs::rename(source, destination).map_err(|error| io_error(action, destination, error))
}

fn unique_copy_name(paths: &AppPaths, source_name: &str) -> InstanceResult<String> {
    let names = list_instances_in(paths)?
        .into_iter()
        .map(|instance| instance.name)
        .collect::<Vec<_>>();
    let base = format!("{source_name} 副本");
    if !names.iter().any(|name| name == &base) {
        return Ok(base);
    }
    for suffix in 2..=999 {
        let candidate = format!("{base} {suffix}");
        if !names.iter().any(|name| name == &candidate) {
            return Ok(candidate);
        }
    }
    Err(InstanceError::InvalidInstanceValue(
        "无法生成唯一的实例副本名称",
    ))
}

pub fn select_instance_in(paths: &AppPaths, instance_id: &str) -> InstanceResult<LauncherSettings> {
    let mut edit = SettingsEdit::begin(paths)?;
    let exists = list_instances_in(paths)?
        .iter()
        .any(|instance| instance.id == instance_id);
    if !exists {
        return Err(InstanceError::InstanceNotFound(instance_id.to_owned()));
    }

    edit.settings.selected_instance_id = Some(instance_id.to_owned());
    Ok(edit.commit()?)
}

fn remember_instance(paths: &AppPaths, id: String, selection: SelectionPolicy) -> InstanceResult<()> {
    let mut edit = SettingsEdit::begin(paths)?;
    if let SelectionPolicy::IfUnchanged(previous) = selection {
        if edit.settings.selected_instance_id != previous {
            return Ok(());
        }
    }
    edit.settings.selected_instance_id = Some(id);
    edit.commit()?;
    Ok(())
}

fn io_error(action: &'static str, path: &std::path::Path, source: io::Error) -> InstanceError {
    InstanceError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

fn validate_instance(instance: &InstanceConfig) -> InstanceResult<()> {
    if !valid_layout_schema(instance)
        || !valid_loader_for_instance(instance)
        || instance.game_directory != Path::new("game")
        || !valid_version_directory(instance)
        || instance.id.len() != 32
        || !instance
            .id
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return Err(InstanceError::InvalidInstanceValue(
            "实例标识或目录结构不正确",
        ));
    }
    let name = instance.name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(InstanceError::InvalidName);
    }
    let version = instance.game_version.trim();
    if version.is_empty()
        || version.len() > 40
        || !version
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_".contains(character))
    {
        return Err(InstanceError::InvalidGameVersion);
    }
    if instance.memory.minimum_mb > instance.memory.maximum_mb {
        return Err(InstanceError::InvertedMemoryRange(instance.memory));
    }
    if instance.memory.minimum_mb < 512 || instance.memory.maximum_mb > 32768 {
        return Err(InstanceError::InvalidInstanceValue(
            "内存范围必须在 512–32768 MB 之间",
        ));
    }
    if !(854..=7680).contains(&instance.display.width)
        || !(480..=4320).contains(&instance.display.height)
    {
        return Err(InstanceError::InvalidInstanceValue(
            "游戏窗口尺寸超出支持范围",
        ));
    }
    if instance.advanced.jvm_arguments.len() > 4096
        || instance.advanced.game_arguments.len() > 4096
        || instance
            .advanced
            .jvm_arguments
            .chars()
            .any(char::is_control)
        || instance
            .advanced
            .game_arguments
            .chars()
            .any(char::is_control)
    {
        return Err(InstanceError::InvalidInstanceValue(
            "高级参数过长或包含控制字符",
        ));
    }
    if let JavaSelection::Custom { path } = &instance.java {
        if path.as_os_str().is_empty() {
            return Err(InstanceError::InvalidInstanceValue(
                "自定义 Java 路径不能为空",
            ));
        }
    }
    Ok(())
}

fn persist_instance_config(
    instance_dir: &Path,
    config_path: &Path,
    instance: &InstanceConfig,
) -> InstanceResult<()> {
    let mut contents =
        serde_json::to_vec_pretty(instance).map_err(InstanceError::SerializeConfig)?;
    contents.push(b'\n');
    let mut temporary = NamedTempFile::new_in(instance_dir)
        .map_err(|source| io_error("创建实例配置临时文件", instance_dir, source))?;
    temporary
        .write_all(&contents)
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|source| io_error("写入实例配置临时文件", temporary.path(), source))?;
    temporary
        .persist(config_path)
        .map_err(|error| io_error("替换实例配置", config_path, error.error))?;
    Ok(())
}

fn valid_loader_config(loader: &LoaderConfig) -> bool {
    match loader.kind {
        GameLoader::Vanilla => loader.version.is_none() && loader.profile_id.is_none(),
        GameLoader::Fabric | GameLoader::Quilt | GameLoader::Forge | GameLoader::NeoForge => {
            loader.version.as_deref().is_some_and(valid_loader_value)
                && loader.profile_id.as_deref().is_some_and(valid_loader_value)
        }
    }
}

fn valid_loader_for_instance(instance: &InstanceConfig) -> bool {
    if instance.source == InstanceSource::Managed {
        return valid_loader_config(&instance.loader);
    }
    instance.loader.profile_id.is_none()
        && instance.loader.version.as_deref().is_none_or(valid_loader_value)
        && (instance.loader.kind != GameLoader::Vanilla || instance.loader.version.is_none())
}

fn valid_loader_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_+".contains(character))
}

#[cfg(test)]
mod tests {
    #[test]
    fn duplicate_snapshot_without_language_uses_source_asset_index_format() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let source = super::create_instance_in(&paths, super::CreateInstanceRequest { name: "snapshot".into(), game_version: "16w20a".into() }).unwrap();
        let source_game = source.game_path(&paths).unwrap();
        fs::write(source_game.join("options.txt"), "gamma:0.5\n").unwrap();
        fs::write(source_game.join(format!("{}.json", source.version_name().unwrap())), r#"{"assetIndex":{"id":"snapshot-index"}}"#).unwrap();
        fs::create_dir_all(paths.assets_dir.join("indexes")).unwrap();
        fs::write(paths.assets_dir.join("indexes/snapshot-index.json"), r#"{"objects":{"minecraft/lang/zh_CN.lang":{}}}"#).unwrap();
        let copy = super::duplicate_instance_in(&paths, &source.id).unwrap();
        assert_eq!(fs::read_to_string(copy.game_path(&paths).unwrap().join("options.txt")).unwrap(), "gamma:0.5\nlang:zh_CN\n");
        assert_eq!(fs::read_to_string(source_game.join("options.txt")).unwrap(), "gamma:0.5\n");
    }
    use super::{
        create_instance_in, delete_instance_in, duplicate_instance_in, list_deleted_instances_in,
        list_instances_in, permanently_delete_instance_in, restore_instance_in, select_instance_in,
        update_instance_in, AdvancedSettings, CreateInstanceRequest, DisplaySettings,
        InstallationInfo, InstanceConfig, JavaSelection, LoaderConfig, MemorySettings,
        INSTANCE_SCHEMA_VERSION,
    };
    use crate::data::{load_or_create_settings, save_settings, AppPaths};
    use std::fs;
    use std::path::PathBuf;

    fn temporary_paths() -> (PathBuf, AppPaths) {
        let suffix = uuid::Uuid::new_v4().simple();
        let root = std::env::temp_dir().join(format!(
            "nacl-instance-test-{}-{suffix}",
            std::process::id()
        ));
        let paths = AppPaths::from_roots(root.join("roaming"), root.join("local"));
        (root, paths)
    }

    #[test]
    fn import_external_version_preserves_game_files_on_delete_and_restore() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let version = paths.minecraft_root.join("versions/1.20.1");
        fs::create_dir_all(&version).unwrap();
        let metadata = br#"{"id":"1.20.1","mainClass":"net.minecraft.client.main.Main","assetIndex":{"id":"1.20"},"arguments":{"game":[]},"libraries":[]}"#;
        fs::write(version.join("1.20.1.json"), metadata).unwrap();
        fs::write(version.join("1.20.1.jar"), b"jar").unwrap();
        fs::write(paths.minecraft_root.join("options.txt"), b"lang:en_us\n").unwrap();
        let record = super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Root).unwrap();
        assert_eq!(record.game_version, "1.20.1");
        assert_eq!(record.game_path(&paths).unwrap().canonicalize().unwrap(), paths.minecraft_root.canonicalize().unwrap());
        assert_eq!(super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Root).unwrap().id, record.id);
        assert!(super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Version).is_err());
        let mut modified = record.clone();
        modified.game_directory_mode = crate::game_directory::GameDirectoryChoice::Version;
        assert!(update_instance_in(&paths, modified).is_err());
        let mut modified = record.clone();
        modified.source = super::InstanceSource::Managed;
        assert!(update_instance_in(&paths, modified).is_err());
        assert!(duplicate_instance_in(&paths, &record.id).is_err());
        delete_instance_in(&paths, &record.id).unwrap();
        assert_eq!(fs::read(version.join("1.20.1.json")).unwrap(), metadata);
        assert_eq!(fs::read(version.join("1.20.1.jar")).unwrap(), b"jar");
        assert_eq!(fs::read(paths.minecraft_root.join("options.txt")).unwrap(), b"lang:en_us\n");
        let scan = crate::data::open_lock_file(&paths.instances_dir.join(".import.lock")).unwrap();
        scan.try_lock().unwrap();
        assert!(restore_instance_in(&paths, &record.id).is_err());
        drop(scan);
        restore_instance_in(&paths, &record.id).unwrap();
        assert_eq!(fs::read(version.join("1.20.1.json")).unwrap(), metadata);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_external_imports_do_not_create_duplicate_records() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let version = paths.minecraft_root.join("versions/1.20.1");
        fs::create_dir_all(&version).unwrap();
        fs::write(version.join("1.20.1.json"), br#"{"id":"1.20.1","mainClass":"net.minecraft.client.main.Main","assetIndex":{"id":"1.20"},"arguments":{"game":[]},"libraries":[]}"#).unwrap();
        fs::write(version.join("1.20.1.jar"), b"jar").unwrap();
        let paths = std::sync::Arc::new(paths);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(16));
        let handles: Vec<_> = (0..16).map(|_| {
            let paths = paths.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Version)
            })
        }).collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let records = list_instances_in(&paths).unwrap();
        assert_eq!(records.len(), 1);
        assert!(results.iter().any(Result::is_ok));
        for result in results {
            match result {
                Ok(instance) => assert_eq!(instance.id, records[0].id),
                Err(super::InstanceError::External(message)) => assert!(message.contains("无法锁定记录目录")),
                Err(error) => panic!("unexpected import error: {error}"),
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn import_rejects_non_file_lock_path() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        fs::create_dir(paths.instances_dir.join(".import.lock")).unwrap();
        let error = super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Version).unwrap_err();
        assert!(error.to_string().contains("锁文件必须是普通文件"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn import_rejects_symlink_lock_without_touching_target() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let target = root.join("target");
        fs::write(&target, b"unchanged").unwrap();
        std::os::unix::fs::symlink(&target, paths.instances_dir.join(".import.lock")).unwrap();
        assert!(super::import_game_version_in(&paths, "1.20.1".into(), crate::game_directory::GameDirectoryChoice::Version).is_err());
        assert_eq!(fs::read(target).unwrap(), b"unchanged");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imports_modded_version_without_fabricating_loader_version() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        for name in ["1.20.1", "模组版本"] {
            fs::create_dir_all(paths.minecraft_root.join("versions").join(name)).unwrap();
        }
        let base = paths.minecraft_root.join("versions/1.20.1");
        fs::write(base.join("1.20.1.json"), br#"{"id":"1.20.1","mainClass":"net.minecraft.client.main.Main","assetIndex":{"id":"1.20"},"arguments":{"game":[]},"libraries":[]}"#).unwrap();
        fs::write(base.join("1.20.1.jar"), b"jar").unwrap();
        let child = paths.minecraft_root.join("versions/模组版本");
        fs::write(child.join("模组版本.json"), br#"{"id":"NeoForge-to-Fabric","inheritsFrom":"1.20.1","mainClass":"net.fabricmc.loader.Main","libraries":[]}"#).unwrap();
        let imported = super::import_game_version_in(&paths, "模组版本".into(), crate::game_directory::GameDirectoryChoice::Version).unwrap();
        assert_eq!(imported.loader.kind, super::GameLoader::Fabric);
        assert_eq!(imported.loader.version, None);
        assert_eq!(imported.loader.profile_id, None);
        assert_eq!(imported.game_version, "1.20.1");
        assert_eq!(imported.game_path(&paths).unwrap().canonicalize().unwrap(), child.canonicalize().unwrap());
        assert_eq!(list_instances_in(&paths).unwrap()[0].id, imported.id);

        let forge = paths.minecraft_root.join("versions/Forge");
        fs::create_dir_all(&forge).unwrap();
        fs::write(forge.join("Forge.json"), br#"{"id":"My Forge","mainClass":"net.minecraftforge.bootstrap.ForgeBootstrap","assetIndex":{"id":"1.20"},"arguments":{"game":[]},"libraries":[{"name":"net.minecraftforge:forge:1.20.1-47.2.0:universal"}]}"#).unwrap();
        use std::io::Write;
        let mut jar = zip::ZipWriter::new(fs::File::create(forge.join("Forge.jar")).unwrap());
        jar.start_file("version.json", zip::write::SimpleFileOptions::default()).unwrap();
        jar.write_all(br#"{"id":"1.20.1"}"#).unwrap();
        jar.finish().unwrap();
        let imported = super::import_game_version_in(&paths, "Forge".into(), crate::game_directory::GameDirectoryChoice::Version).unwrap();
        let saved = list_instances_in(&paths).unwrap().into_iter().find(|item| item.id == imported.id).unwrap();
        assert_eq!(saved.loader.kind, super::GameLoader::Forge);
        assert_eq!(saved.game_version, "1.20.1");
        assert_eq!(saved.loader.version.as_deref(), Some("1.20.1-47.2.0"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unresolved_external_profile_without_creating_record() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let version = paths.minecraft_root.join("versions/broken");
        fs::create_dir_all(&version).unwrap();
        fs::write(version.join("broken.json"), br#"{"id":"broken","mainClass":"unknown.Main"}"#).unwrap();
        assert!(super::import_game_version_in(&paths, "broken".into(), crate::game_directory::GameDirectoryChoice::Version).is_err());
        assert!(list_instances_in(&paths).unwrap().is_empty());
        assert!(!version.join("options.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn duplicates_legacy_instance_into_shared_versions_without_changing_source() {
        let (root, paths) = temporary_paths();
        let created = create_instance_in(&paths, CreateInstanceRequest {
            name: "Legacy".to_string(), game_version: "1.21.1".to_string(),
        }).unwrap();
        let record = paths.instances_dir.join(&created.id);
        let legacy_game = record.join("game");
        fs::rename(created.game_path(&paths).unwrap(), &legacy_game).unwrap();
        fs::write(legacy_game.join("options.txt"), "legacy settings").unwrap();
        let mut legacy = created;
        legacy.schema_version = INSTANCE_SCHEMA_VERSION;
        legacy.version_directory = None;
        fs::write(record.join("instance.json"), serde_json::to_vec(&legacy).unwrap()).unwrap();

        let copy = duplicate_instance_in(&paths, &legacy.id).unwrap();
        let copied_game = copy.game_path(&paths).unwrap();
        assert!(copied_game.starts_with(paths.minecraft_root.join("versions")));
        assert_eq!(fs::read_to_string(copied_game.join("options.txt")).unwrap(), "legacy settings\nlang:zh_cn\n");
        assert_eq!(fs::read_to_string(legacy_game.join("options.txt")).unwrap(), "legacy settings");
        assert_eq!(list_instances_in(&paths).unwrap().iter().find(|i| i.id == legacy.id).unwrap(), &legacy);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn vanilla_instance_model_round_trips() {
        let instance = InstanceConfig {
            schema_version: INSTANCE_SCHEMA_VERSION,
            id: "survival".to_string(),
            name: "原版生存".to_string(),
            game_version: "1.21".to_string(),
            loader: LoaderConfig::vanilla(),
            game_directory: PathBuf::from("game"),
            source: super::InstanceSource::Managed,
            game_directory_mode: crate::game_directory::GameDirectoryChoice::Version,
            version_directory: None,
            can_rollback: false,
            java: JavaSelection::Auto,
            memory: MemorySettings {
                minimum_mb: 1024,
                maximum_mb: 4096,
            },
            display: DisplaySettings::default(),
            advanced: AdvancedSettings::default(),
            installation: InstallationInfo::default(),
        };

        let json = serde_json::to_string(&instance).expect("instance should serialize");
        let restored: InstanceConfig =
            serde_json::from_str(&json).expect("instance should deserialize");
        assert_eq!(restored, instance);
    }

    #[test]
    fn creates_and_lists_a_real_instance_directory() {
        let (root, paths) = temporary_paths();
        let created = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "原版生存".to_string(),
                game_version: "1.21.1".to_string(),
            },
        )
        .expect("instance should be created");

        let instance_dir = paths.instances_dir.join(&created.id);
        assert!(instance_dir.join("instance.json").is_file());
        assert!(created.game_path(&paths).unwrap().is_dir());
        assert_eq!(created.game_directory, PathBuf::from("game"));

        let listed = list_instances_in(&paths).expect("instance should be listed");
        assert_eq!(listed, vec![created.clone()]);

        let settings = load_or_create_settings(&paths).expect("settings should load");
        assert_eq!(
            settings.selected_instance_id.as_deref(),
            Some(created.id.as_str())
        );
        assert!(fs::read_dir(&paths.instances_dir)
            .expect("instances directory should be readable")
            .all(|entry| !entry
                .expect("entry should be readable")
                .file_name()
                .to_string_lossy()
                .starts_with(".create-")));

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    fn installed_fixture(profile: &[u8]) -> (PathBuf, AppPaths, InstanceConfig, PathBuf) {
        let (root, paths) = temporary_paths();
        let mut original = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "Local".into(),
                game_version: "1.21.1".into(),
            },
        )
        .unwrap();
        let source = original.game_path(&paths).unwrap();
        fs::write(source.join("Local.json"), profile).unwrap();
        fs::write(source.join("Local.jar"), b"installed client").unwrap();
        original.installation.state = super::InstallationState::Ready;
        let config = paths.instances_dir.join(&original.id).join("instance.json");
        fs::write(config, serde_json::to_vec(&original).unwrap()).unwrap();
        (root, paths, original, source)
    }

    #[test]
    fn ready_copy_preserves_installed_profile_and_client_without_cache() {
        let profile = br#"{"id":"Local","mainClass":"example.Local","custom":42}"#;
        let (root, paths, original, source) = installed_fixture(profile);

        let copy = duplicate_instance_in(&paths, &original.id).unwrap();
        let dir = copy.game_path(&paths).unwrap();
        let name = copy.version_name().unwrap();
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(format!("{name}.json"))).unwrap()).unwrap();
        assert_eq!(metadata["id"], name);
        assert_eq!(metadata["custom"], 42);
        assert_eq!(fs::read(dir.join(format!("{name}.jar"))).unwrap(), b"installed client");
        assert_eq!(fs::read(source.join("Local.json")).unwrap(), profile);
        assert!(!dir.join("Local.jar").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_installed_profile_cannot_publish_a_partial_copy() {
        let (root, paths, original, source) = installed_fixture(br#"{"mainClass":"missing.id"}"#);
        let save = source.join("saves/Fixture/level.dat");
        fs::create_dir_all(save.parent().unwrap()).unwrap();
        fs::write(&save, b"unchanged").unwrap();
        assert!(duplicate_instance_in(&paths, &original.id).is_err());
        assert_eq!(list_instances_in(&paths).unwrap(), vec![original]);
        assert_eq!(fs::read_dir(paths.minecraft_root.join("versions")).unwrap().count(), 1);
        assert_eq!(fs::read(save).unwrap(), b"unchanged");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_instance_uses_default_language_and_copy_keeps_players_choice() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let mut settings = load_or_create_settings(&paths).unwrap();
        settings.default_game_language = "ja_jp".to_string();
        save_settings(&paths, &settings).unwrap();
        let created = create_instance_in(&paths, CreateInstanceRequest {
            name: "Language".to_string(), game_version: "1.21.1".to_string(),
        }).unwrap();
        let options = created.game_path(&paths).unwrap().join("options.txt");
        assert_eq!(fs::read_to_string(&options).unwrap(), "lang:ja_jp\n");
        fs::write(&options, "lang:en_us\n").unwrap();
        let copy = duplicate_instance_in(&paths, &created.id).unwrap();
        assert_eq!(fs::read_to_string(copy.game_path(&paths).unwrap().join("options.txt")).unwrap(), "lang:en_us\n");
        assert_eq!(fs::read_to_string(options).unwrap(), "lang:en_us\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrates_legacy_vanilla_loader_config_atomically() {
        let (root, paths) = temporary_paths();
        let created = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "旧版实例".to_string(),
                game_version: "1.20.1".to_string(),
            },
        )
        .expect("fixture instance should be created");
        let config_path = paths.instances_dir.join(&created.id).join("instance.json");
        let mut legacy = serde_json::to_value(&created).expect("fixture should serialize");
        legacy["schemaVersion"] = serde_json::json!(1);
        legacy.as_object_mut().unwrap().remove("versionDirectory");
        legacy["loader"] = serde_json::json!("vanilla");
        fs::write(
            &config_path,
            serde_json::to_vec_pretty(&legacy).expect("legacy fixture should serialize"),
        )
        .expect("legacy fixture should be written");

        let migrated = list_instances_in(&paths).expect("legacy instance should migrate");
        assert_eq!(migrated[0].schema_version, INSTANCE_SCHEMA_VERSION);
        assert!(migrated[0].loader.is_vanilla());
        let persisted: serde_json::Value = serde_json::from_slice(
            &fs::read(&config_path).expect("migrated config should be readable"),
        )
        .expect("migrated config should be valid");
        assert_eq!(persisted["schemaVersion"], INSTANCE_SCHEMA_VERSION);
        assert_eq!(persisted["loader"]["kind"], "vanilla");
        assert!(!config_path.with_extension("tmp").exists());

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn rejects_invalid_instance_input_without_creating_files() {
        let (root, paths) = temporary_paths();
        paths
            .initialize()
            .expect("directory tree should initialize");

        let result = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: " ".to_string(),
                game_version: "../1.21".to_string(),
            },
        );
        assert!(result.is_err());
        assert_eq!(
            fs::read_dir(paths.minecraft_root.join("versions"))
                .expect("versions directory should be readable")
                .count(),
            0
        );

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn installation_respects_a_selection_saved_during_download() {
        let (root, paths) = temporary_paths();
        let request = |name: &str| CreateInstanceRequest {
            name: name.into(), game_version: "1.20.1".into(),
        };
        let a = create_instance_in(&paths, request("A")).unwrap();
        let b = create_instance_in(&paths, request("B")).unwrap();
        let before = select_instance_in(&paths, &a.id).unwrap().selected_instance_id;
        select_instance_in(&paths, &b.id).unwrap();
        let publish = |name, previous| super::create_reserved_instance_in(
            &paths, request(name), false, super::SelectionPolicy::IfUnchanged(previous),
        ).unwrap();
        let (c, record) = publish("C", before);
        assert!(crate::data::lock_instance_record(&paths, &c.id).is_err());
        drop(record);
        assert!(crate::data::lock_instance_record(&paths, &c.id).is_ok());
        let current = load_or_create_settings(&paths).unwrap().selected_instance_id;
        assert_eq!(current.as_ref(), Some(&b.id));
        let (next, _) = publish("D", current);
        assert_eq!(load_or_create_settings(&paths).unwrap().selected_instance_id, Some(next.id));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn persists_an_existing_instance_selection() {
        let (root, paths) = temporary_paths();
        let first = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "第一实例".to_string(),
                game_version: "1.20.6".to_string(),
            },
        )
        .expect("first instance should be created");
        create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "第二实例".to_string(),
                game_version: "1.21.1".to_string(),
            },
        )
        .expect("second instance should be created");

        let settings =
            select_instance_in(&paths, &first.id).expect("existing instance should be selected");
        assert_eq!(
            settings.selected_instance_id.as_deref(),
            Some(first.id.as_str())
        );

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn open_world_blocks_copy_export_and_recycle_until_session_lock_is_released() {
        let (root, paths) = temporary_paths();
        let first = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "WorldLock".to_string(),
                game_version: "1.21".to_string(),
            },
        )
        .unwrap();
        let world = first.game_path(&paths).unwrap().join("saves").join("Live");
        fs::create_dir_all(&world).unwrap();
        let marker = world.join("level.dat");
        fs::write(&marker, b"unchanged").unwrap();
        let session = fs::File::create(world.join("session.lock")).unwrap();
        session.try_lock().unwrap();
        let archive = root.join("live.zip");
        assert!(crate::maintenance::export_instance_in(&paths, &first.id, archive.clone()).is_err());
        assert!(!archive.exists());
        assert!(duplicate_instance_in(&paths, &first.id).is_err());
        assert!(delete_instance_in(&paths, &first.id).is_err());
        assert_eq!(fs::read(&marker).unwrap(), b"unchanged");
        assert_eq!(list_instances_in(&paths).unwrap().len(), 1);
        drop(session);
        crate::maintenance::export_instance_in(&paths, &first.id, archive).unwrap();
        let saves = world.parent().unwrap();
        for index in 0..32 {
            let other = saves.join(format!("World-{index}"));
            fs::create_dir(&other).unwrap();
            fs::write(other.join("session.lock"), b"session").unwrap();
            fs::write(other.join("level.dat"), [index]).unwrap();
        }
        let state = first.game_path(&paths).unwrap().join(".nacl");
        fs::create_dir_all(state.join("natives")).unwrap();
        fs::write(state.join("natives/runtime.dll"), b"runtime").unwrap();
        fs::write(state.join(".content-task.lock"), b"").unwrap();
        fs::write(state.join("modpack.json"), b"[]").unwrap();
        let copy = duplicate_instance_in(&paths, &first.id).unwrap();
        let game = copy.game_path(&paths).unwrap();
        assert!(!game.join(".nacl/natives").exists());
        assert!(!game.join(".nacl/.content-task.lock").exists());
        assert_eq!(fs::read(game.join(".nacl/modpack.json")).unwrap(), b"[]");
        let copied = game.join("saves").join("Live");
        assert_eq!(fs::read(copied.join("level.dat")).unwrap(), b"unchanged");
        assert!(!copied.join("session.lock").exists());
        for index in 0..32 {
            let other = copied.parent().unwrap().join(format!("World-{index}"));
            assert!(!other.join("session.lock").exists());
            assert_eq!(fs::read(other.join("level.dat")).unwrap(), [index]);
        }
        delete_instance_in(&paths, &first.id).unwrap();
        restore_instance_in(&paths, &first.id).unwrap();
        assert_eq!(fs::read(marker).unwrap(), b"unchanged");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_contention_keeps_the_existing_instance_and_selection() {
        let (root, paths) = temporary_paths();
        let first = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "First".to_string(),
                game_version: "1.21".to_string(),
            },
        )
        .unwrap();
        let edit = crate::data::SettingsEdit::begin(&paths).unwrap();
        assert!(delete_instance_in(&paths, &first.id).is_err());
        assert!(duplicate_instance_in(&paths, &first.id).is_err());
        assert!(select_instance_in(&paths, &first.id).is_err());
        let instances = list_instances_in(&paths).unwrap();
        assert_eq!(instances.len(), 1);
        assert_eq!(instances[0].id, first.id);
        assert!(first.game_path(&paths).unwrap().is_dir());
        drop(edit);
        let saved = load_or_create_settings(&paths).unwrap();
        assert_eq!(saved.selected_instance_id.as_deref(), Some(first.id.as_str()));
        let copy = duplicate_instance_in(&paths, &first.id).unwrap();
        let saved = load_or_create_settings(&paths).unwrap();
        assert_eq!(saved.selected_instance_id.as_deref(), Some(copy.id.as_str()));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn selecting_an_instance_does_not_persist_it_when_remembering_is_disabled() {
        let (root, paths) = temporary_paths();
        let first = create_instance_in(&paths, CreateInstanceRequest {
            name: "First".to_string(), game_version: "1.21".to_string(),
        }).unwrap();
        let second = create_instance_in(&paths, CreateInstanceRequest {
            name: "Second".to_string(), game_version: "1.21".to_string(),
        }).unwrap();
        let mut settings = load_or_create_settings(&paths).unwrap();
        settings.remember_last_instance = false;
        save_settings(&paths, &settings).unwrap();

        select_instance_in(&paths, &first.id).unwrap();
        assert_eq!(load_or_create_settings(&paths).unwrap().selected_instance_id, None);
        assert!(list_instances_in(&paths).unwrap().iter().any(|instance| instance.id == second.id));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn creating_or_copying_does_not_persist_selection_when_remembering_is_disabled() {
        let (root, paths) = temporary_paths();
        paths.initialize().unwrap();
        let mut settings = load_or_create_settings(&paths).unwrap();
        settings.remember_last_instance = false;
        save_settings(&paths, &settings).unwrap();
        let first = create_instance_in(&paths, CreateInstanceRequest {
            name: "First".to_string(), game_version: "1.21".to_string(),
        }).unwrap();
        assert_eq!(load_or_create_settings(&paths).unwrap().selected_instance_id, None);
        let duplicate = duplicate_instance_in(&paths, &first.id).unwrap();
        assert_eq!(load_or_create_settings(&paths).unwrap().selected_instance_id, None);
        delete_instance_in(&paths, &duplicate.id).unwrap();
        restore_instance_in(&paths, &duplicate.id).unwrap();
        assert_eq!(load_or_create_settings(&paths).unwrap().selected_instance_id, None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn updates_instance_settings_atomically() {
        let (root, paths) = temporary_paths();
        let mut instance = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "设置测试".to_string(),
                game_version: "1.21.1".to_string(),
            },
        )
        .expect("instance should be created");
        let original = instance.clone();
        instance.memory.maximum_mb = 6144;
        instance.display.width = 1600;
        instance.advanced.debug_logging = true;

        let updated = update_instance_in(&paths, instance.clone()).expect("instance should update");
        assert_eq!(updated, instance);
        let mut draft = original.clone();
        draft.display.height = 900;
        draft.advanced.jvm_arguments = "-Dexample=true".into();
        let merged = super::save_instance_settings_in(&paths, &original, draft).unwrap();
        instance.display.height = 900;
        instance.advanced.jvm_arguments = "-Dexample=true".into();
        assert_eq!(merged, instance);

        // Both edits are valid alone, but the new minimum exceeds the newer maximum.
        let mut stale = merged.clone();
        stale.memory.minimum_mb = 4096;
        instance.memory.maximum_mb = 3072;
        super::save_instance_settings_in(&paths, &merged, instance.clone()).unwrap();
        assert!(matches!(
            super::save_instance_settings_in(&paths, &merged, stale),
            Err(super::InstanceError::InvertedMemoryRange(_))
        ));
        assert_eq!(
            list_instances_in(&paths)
                .expect("instance should reload")
                .first()
                .expect("instance should exist"),
            &instance
        );

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn duplicates_and_deletes_an_instance() {
        let (root, paths) = temporary_paths();
        let created = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "原版生存".to_string(),
                game_version: "1.21.1".to_string(),
            },
        )
        .expect("instance should be created");
        fs::write(
            created.game_path(&paths).unwrap()
                .join("options.txt"),
            "guiScale:3",
        )
        .expect("fixture should be written");

        let duplicate =
            duplicate_instance_in(&paths, &created.id).expect("instance should duplicate");
        assert_eq!(duplicate.name, "原版生存 副本");
        assert!(duplicate.game_path(&paths).unwrap()
            .join("options.txt")
            .is_file());

        let settings =
            delete_instance_in(&paths, &duplicate.id).expect("duplicate should be deleted");
        assert_eq!(
            settings.selected_instance_id.as_deref(),
            Some(created.id.as_str())
        );
        assert_eq!(
            list_instances_in(&paths)
                .expect("instances should list")
                .len(),
            1
        );

        let deleted = list_deleted_instances_in(&paths).expect("deleted instances should list");
        assert_eq!(deleted, vec![duplicate.clone()]);
        let previous = super::recycle_entries_in(&paths).unwrap().remove(0);
        assert_eq!(
            fs::read_to_string(
                paths
                    .instances_dir
                    .join(".deleted")
                    .join(&duplicate.id)
                    .join(".shared-game")
                    .join("options.txt")
            )
            .expect("world files should remain recoverable"),
            "guiScale:3\nlang:zh_cn\n"
        );
        let replacement = create_instance_in(&paths, CreateInstanceRequest {
            name: duplicate.name.clone(),
            game_version: duplicate.game_version.clone(),
        }).unwrap();
        let new_options = replacement.game_path(&paths).unwrap().join("options.txt");
        fs::write(&new_options, "lang:fr_fr\n").unwrap();
        let restored = restore_instance_in(&paths, &duplicate.id).expect("instance should restore");
        assert_eq!(restored, duplicate);
        assert_eq!(fs::read_to_string(&new_options).unwrap(), "lang:fr_fr\n");
        assert!(list_deleted_instances_in(&paths)
            .expect("deleted instances should list")
            .is_empty());
        assert!(duplicate.game_path(&paths).unwrap()
            .join("options.txt")
            .is_file());

        delete_instance_in(&paths, &duplicate.id).expect("restored instance should be deleted");
        assert!(permanently_delete_instance_in(&paths, &duplicate.id, &previous.recycle_id).is_err());
        let current = super::recycle_entries_in(&paths).unwrap().remove(0);
        permanently_delete_instance_in(&paths, &duplicate.id, &current.recycle_id)
            .expect("deleted instance should be permanently removed");
        assert_eq!(fs::read_to_string(new_options).unwrap(), "lang:fr_fr\n");
        assert!(!paths
            .instances_dir
            .join(".deleted")
            .join(&duplicate.id)
            .exists());

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn restore_refuses_to_overwrite_an_existing_instance_directory() {
        let (root, paths) = temporary_paths();
        let created = create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "冲突测试".to_string(),
                game_version: "1.21.1".to_string(),
            },
        )
        .expect("instance should be created");
        delete_instance_in(&paths, &created.id).expect("instance should move to recycle area");
        let collision = paths.instances_dir.join(&created.id);
        fs::create_dir(&collision).expect("collision directory should be created");

        assert!(restore_instance_in(&paths, &created.id).is_err());
        assert!(paths
            .instances_dir
            .join(".deleted")
            .join(&created.id)
            .exists());
        assert!(collision.exists());

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }
}
