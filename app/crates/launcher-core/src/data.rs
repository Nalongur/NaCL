use serde::{Deserialize, Serialize};
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const SETTINGS_SCHEMA_VERSION: u32 = 1;
const STORAGE_PATHS_SCHEMA_VERSION: u32 = 2;

#[derive(Debug)]
pub enum DataError {
    MissingEnvironment(&'static str),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidSettings {
        path: PathBuf,
        source: serde_json::Error,
    },
    InstallDirectoryBusy,
    InstanceBusy,
    GameDirectoryBusy,
    InvalidSettingsValue(&'static str),
    SerializeSettings(serde_json::Error),
}

impl fmt::Display for DataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnvironment(variable) => {
                write!(
                    formatter,
                    "required environment variable {variable} is missing"
                )
            }
            Self::Io {
                action,
                path,
                source,
            } => {
                write!(formatter, "failed to {action} {}: {source}", path.display())?;
                if source.kind() == io::ErrorKind::PermissionDenied {
                    write!(
                        formatter,
                        "；请将 NaCL 移到可写位置，或选择可写的游戏与缓存目录"
                    )?;
                }
                Ok(())
            }
            Self::InvalidSettings { path, source } => write!(
                formatter,
                "settings file {} is invalid: {source}",
                path.display()
            ),
            Self::InstallDirectoryBusy => formatter.write_str("游戏目录或缓存已有安装、修复或清理任务，请稍后重试"),
            Self::InstanceBusy => formatter.write_str("该实例正在运行或被其他任务使用，请退出游戏或等待任务结束后重试"),
            Self::GameDirectoryBusy => formatter.write_str("该游戏目录正在被游戏或内容任务使用，请退出游戏或等待任务结束后重试"),
            Self::InvalidSettingsValue(message) => {
                write!(formatter, "settings value is invalid: {message}")
            }
            Self::SerializeSettings(source) => {
                write!(formatter, "failed to serialize settings: {source}")
            }
        }
    }
}

impl std::error::Error for DataError {}

pub type DataResult<T> = Result<T, DataError>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    pub roaming_root: PathBuf,
    pub config_dir: PathBuf,
    pub settings_file: PathBuf,
    pub download_settings_file: PathBuf,
    pub storage_paths_file: PathBuf,
    pub instances_dir: PathBuf,
    pub local_root: PathBuf,
    pub cache_dir: PathBuf,
    pub manifests_dir: PathBuf,
    pub versions_dir: PathBuf,
    pub minecraft_root: PathBuf,
    pub assets_dir: PathBuf,
    pub libraries_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub runtimes_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> DataResult<Self> {
        Self::resolve_in(&Self::installation_defaults()?)
    }

    fn installation_defaults() -> DataResult<Self> {
        let roaming = env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or(DataError::MissingEnvironment("APPDATA"))?;
        let local = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or(DataError::MissingEnvironment("LOCALAPPDATA"))?;

        let executable = env::current_exe()
            .map_err(|source| io_error("locate executable", Path::new("."), source))?;
        let installation = executable
            .parent()
            .ok_or(DataError::InvalidSettingsValue("无法确定安装目录"))?
            .to_path_buf();
        let defaults = Self::from_installation_roots(roaming, local, installation);
        Ok(defaults)
    }

    pub fn resolve_in(defaults: &AppPaths) -> DataResult<Self> {
        let storage_paths = load_storage_paths(defaults)?;
        defaults.clone().active_storage_paths(&storage_paths)
    }

    pub fn from_roots(roaming: PathBuf, local: PathBuf) -> Self {
        let roaming_root = roaming.join("NaCL");
        let config_dir = roaming_root.join("config");
        let local_root = local.join("NaCL");
        let cache_dir = local_root.join("cache");

        Self {
            settings_file: config_dir.join("settings.json"),
            download_settings_file: config_dir.join("download-settings.json"),
            storage_paths_file: config_dir.join("storage-paths.json"),
            instances_dir: roaming_root.join("instances"),
            manifests_dir: cache_dir.join("manifests"),
            versions_dir: cache_dir.join("versions"),
            minecraft_root: roaming_root.join("instances").join(".minecraft"),
            assets_dir: roaming_root
                .join("instances")
                .join(".minecraft")
                .join("assets"),
            libraries_dir: roaming_root
                .join("instances")
                .join(".minecraft")
                .join("libraries"),
            downloads_dir: cache_dir.join("downloads"),
            runtimes_dir: local_root.join("runtimes"),
            logs_dir: local_root.join("logs"),
            roaming_root,
            config_dir,
            local_root,
            cache_dir,
        }
    }

    pub fn from_installation_roots(
        roaming: PathBuf,
        local: PathBuf,
        installation: PathBuf,
    ) -> Self {
        let mut paths = Self::from_roots(roaming, local);
        paths.minecraft_root = installation.join(".minecraft");
        paths.instances_dir = paths.minecraft_root.join(".nacl").join("instances");
        paths.assets_dir = paths.minecraft_root.join("assets");
        paths.libraries_dir = paths.minecraft_root.join("libraries");
        paths.cache_dir = installation.join("cache");
        paths.manifests_dir = paths.cache_dir.join("manifests");
        paths.versions_dir = paths.cache_dir.join("versions");
        paths.downloads_dir = paths.cache_dir.join("downloads");
        paths
    }

    // Recovery may display a previously saved ambiguous registration and switch
    // away from it. Never use it to bind legacy records to either set of games.
    fn active_storage_paths(self, settings: &StoragePathSettings) -> DataResult<Self> {
        let paths = self.with_storage_paths(settings);
        if settings.active_legacy_records().is_some()
            && paths_equal(
                &resolved_storage_path(&paths.instances_dir)?,
                &resolved_storage_path(&paths.minecraft_root)?,
            )
        {
            return Err(DataError::InvalidSettingsValue(
                "旧实例记录目录与游戏根相同，无法确认版本归属，请切换到其他游戏目录",
            ));
        }
        Ok(paths)
    }

    fn with_storage_paths(mut self, settings: &StoragePathSettings) -> Self {
        if let Some(active) = &settings.active_game_directory {
            self.minecraft_root = active.clone();
            self.instances_dir = settings
                .active_legacy_records()
                .cloned()
                .unwrap_or_else(|| active.join(".nacl").join("instances"));
        } else if let Some(path) = &settings.instances_directory {
            self.instances_dir = path.clone();
            self.minecraft_root = path.join(".minecraft");
        }
        if let Some(path) = &settings.cache_directory {
            self.cache_dir = path.clone();
            self.manifests_dir = path.join("manifests");
            self.versions_dir = path.join("versions");
            self.downloads_dir = path.join("downloads");
        }
        self.assets_dir = self.minecraft_root.join("assets");
        self.libraries_dir = self.minecraft_root.join("libraries");
        self
    }

    pub fn initialize(&self) -> DataResult<()> {
        for directory in [
            &self.config_dir,
            &self.instances_dir,
            &self.manifests_dir,
            &self.versions_dir,
            &self.minecraft_root.join("versions"),
            &self.assets_dir,
            &self.libraries_dir,
            &self.downloads_dir,
            &self.runtimes_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(directory)
                .map_err(|source| io_error("create directory", directory, source))?;
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DefaultPage {
    Instances,
    Downloads,
    #[default]
    #[serde(other)]
    Home,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseBehavior {
    #[default]
    Exit,
    Minimize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AnimationSpeed {
    Fast,
    #[default]
    Normal,
    Relaxed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InterfaceDensity {
    Compact,
    #[default]
    Comfortable,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct LauncherSettings {
    pub schema_version: u32,
    pub theme: Theme,
    pub selected_instance_id: Option<String>,
    pub default_page: DefaultPage,
    pub remember_last_instance: bool,
    pub close_behavior: CloseBehavior,
    pub check_updates: bool,
    pub notifications: bool,
    pub animations_enabled: bool,
    pub animation_speed: AnimationSpeed,
    pub interface_density: InterfaceDensity,
    pub use_smiley_headings: bool,
    pub auto_detect_java: bool,
    pub preferred_java_path: Option<PathBuf>,
    pub manage_runtimes: bool,
    pub compatibility_warnings: bool,
    pub default_memory_mb: u32,
    pub default_game_language: String,
    pub default_window_width: u32,
    pub default_window_height: u32,
    pub log_level: LogLevel,
    pub log_retention_days: u16,
    pub auto_diagnostics: bool,
}

impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            theme: Theme::Dark,
            selected_instance_id: None,
            default_page: DefaultPage::Home,
            remember_last_instance: true,
            close_behavior: CloseBehavior::Exit,
            check_updates: true,
            notifications: true,
            animations_enabled: true,
            animation_speed: AnimationSpeed::Normal,
            interface_density: InterfaceDensity::Comfortable,
            use_smiley_headings: true,
            auto_detect_java: true,
            preferred_java_path: None,
            manage_runtimes: true,
            compatibility_warnings: true,
            default_memory_mb: 4096,
            default_game_language: "zh_cn".to_owned(),
            default_window_width: 1280,
            default_window_height: 720,
            log_level: LogLevel::Info,
            log_retention_days: 14,
            auto_diagnostics: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct DownloadSettings {
    pub schema_version: u32,
    pub concurrent_downloads: u8,
    pub connections_per_download: u8,
    pub segmented_download_threshold_mib: u16,
    pub retry_count: u8,
    pub connection_timeout_seconds: u16,
    pub speed_limit_kib_per_second: u32,
    pub show_snapshots: bool,
    pub verify_after_download: bool,
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            concurrent_downloads: 4,
            connections_per_download: 4,
            segmented_download_threshold_mib: 8,
            retry_count: 3,
            connection_timeout_seconds: 30,
            speed_limit_kib_per_second: 0,
            show_snapshots: false,
            verify_after_download: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppBootstrap {
    pub paths: AppPaths,
    pub storage_paths: StoragePathSettings,
    pub settings: LauncherSettings,
    pub download_settings: DownloadSettings,
    pub game_languages: &'static [(&'static str, &'static str)],
}

pub fn bootstrap_app() -> DataResult<AppBootstrap> {
    let defaults = AppPaths::installation_defaults()?;
    let storage_paths = load_storage_paths(&defaults)?;
    let paths = defaults.active_storage_paths(&storage_paths)?;
    paths.initialize()?;
    verify_storage_writable(&paths)?;
    let settings = load_or_create_settings(&paths)?;
    let download_settings = load_or_create_download_settings(&paths)?;

    Ok(AppBootstrap {
        paths,
        storage_paths,
        settings,
        download_settings,
        game_languages: crate::language::DEFAULT_LANGUAGES,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct StoragePathSettings {
    #[serde(default = "legacy_storage_schema")]
    pub schema_version: u32,
    pub instances_directory: Option<PathBuf>,
    pub cache_directory: Option<PathBuf>,
    pub game_directories: Vec<GameDirectory>,
    pub active_game_directory: Option<PathBuf>,
}

impl StoragePathSettings {
    fn active_legacy_records(&self) -> Option<&PathBuf> {
        let active = self.active_game_directory.as_ref()?;
        self.game_directories
            .iter()
            .find(|entry| paths_equal(&entry.path, active))?
            .legacy_instances_directory.as_ref()
    }
}

fn legacy_storage_schema() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameDirectory {
    pub path: PathBuf,
    #[serde(default)]
    pub legacy_instances_directory: Option<PathBuf>,
}

impl Default for StoragePathSettings {
    fn default() -> Self {
        Self {
            schema_version: STORAGE_PATHS_SCHEMA_VERSION,
            instances_directory: None,
            cache_directory: None,
            game_directories: Vec::new(),
            active_game_directory: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoragePathConfiguration {
    pub paths: AppPaths,
    pub storage_paths: StoragePathSettings,
}

/// Read the existing storage selection without initializing or modifying directories.
pub fn read_storage_path_configuration() -> DataResult<StoragePathConfiguration> {
    read_storage_path_configuration_in(&AppPaths::installation_defaults()?)
}

pub fn read_storage_path_configuration_in(
    defaults: &AppPaths,
) -> DataResult<StoragePathConfiguration> {
    let storage_paths = load_storage_paths(defaults)?;
    let paths = defaults.clone().with_storage_paths(&storage_paths);
    Ok(StoragePathConfiguration {
        paths,
        storage_paths,
    })
}

pub fn update_storage_paths(settings: StoragePathSettings) -> DataResult<StoragePathConfiguration> {
    update_storage_paths_if_unchanged(settings, None)
}

pub fn update_storage_paths_if_unchanged(
    settings: StoragePathSettings,
    expected: Option<StoragePathSettings>,
) -> DataResult<StoragePathConfiguration> {
    update_storage_paths_if_unchanged_in(&AppPaths::installation_defaults()?, settings, expected)
}

pub fn update_storage_paths_in(
    defaults: &AppPaths,
    settings: StoragePathSettings,
) -> DataResult<StoragePathConfiguration> {
    update_storage_paths_if_unchanged_in(defaults, settings, None)
}

pub fn update_storage_paths_if_unchanged_in(
    defaults: &AppPaths,
    mut settings: StoragePathSettings,
    expected: Option<StoragePathSettings>,
) -> DataResult<StoragePathConfiguration> {
    let lock = open_storage_lock(defaults)?;
    lock.try_lock().map_err(|error| storage_lock_error(defaults, error))?;
    // Unreadable or corrupt state is not a reset request.
    let current = load_storage_paths(defaults)?;
    if expected.as_ref().is_some_and(|expected| expected != &current) {
        return Err(DataError::InvalidSettingsValue("存储配置已更改，请重新读取"));
    }
    if settings.schema_version != STORAGE_PATHS_SCHEMA_VERSION {
        return Err(DataError::InvalidSettingsValue("不支持的存储路径配置版本"));
    }
    settings.schema_version = STORAGE_PATHS_SCHEMA_VERSION;
    settings.instances_directory = None;
    if settings.game_directories.is_empty() && settings.active_game_directory.is_none() {
        settings.game_directories.push(GameDirectory {
            path: defaults.minecraft_root.clone(),
            legacy_instances_directory: None,
        });
        settings.active_game_directory = Some(defaults.minecraft_root.clone());
    }
    validate_storage_paths(&settings)?;
    validate_storage_paths_against_defaults(&settings, defaults)?;
    let paths = defaults.clone().active_storage_paths(&settings)?;
    paths.initialize()?;
    verify_storage_writable(&paths)?;
    let resolved_cache = fs::canonicalize(&paths.cache_dir)
        .map_err(|source| io_error("resolve cache directory", &paths.cache_dir, source))?;
    let protected = [&paths.config_dir, &paths.runtimes_dir, &paths.logs_dir]
        .iter()
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect::<Vec<_>>();
    let resolved_game = fs::canonicalize(&paths.minecraft_root)
        .map_err(|source| io_error("resolve game directory", &paths.minecraft_root, source))?;
    if paths_overlap(&resolved_game, &resolved_cache)
        || protected
            .iter()
            .any(|path| paths_overlap(path, &resolved_game) || paths_overlap(path, &resolved_cache))
    {
        return Err(DataError::InvalidSettingsValue(
            "游戏或缓存目录与受保护目录重叠",
        ));
    }
    save_json_atomically(defaults, &defaults.storage_paths_file, &settings)?;
    Ok(StoragePathConfiguration {
        paths,
        storage_paths: settings,
    })
}

/// Hold this guard from before resolving a task's paths until its last use of them.
pub fn hold_storage_paths() -> DataResult<fs::File> {
    let defaults = AppPaths::installation_defaults()?;
    let lock = open_storage_lock(&defaults)?;
    lock.try_lock_shared().map_err(|error| storage_lock_error(&defaults, error))?;
    Ok(lock)
}

/// Keep the lock outside the record so it remains valid during recycling and restore.
/// Never unlink it on release: another process may already have opened the same file.
pub fn lock_instance_record(paths: &AppPaths, id: &str) -> DataResult<fs::File> {
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(DataError::InvalidSettingsValue("实例标识无效"));
    }
    let path = paths
        .instances_dir
        .join(format!(".instance-{}.lock", id.to_ascii_lowercase()));
    let lock = open_lock_file(&path)?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => DataError::InstanceBusy,
        fs::TryLockError::Error(source) => io_error("lock instance record", &path, source),
    })?;
    Ok(lock)
}

/// Different instance records can share a game directory. Use the existing
/// content lock so older content writers also respect a running game.
pub fn lock_game_directory(root: &Path) -> DataResult<fs::File> {
    let directory = root.join(".nacl");
    match fs::create_dir(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(source) => return Err(io_error("创建游戏锁目录", &directory, source)),
    }
    let metadata = fs::symlink_metadata(&directory)
        .map_err(|source| io_error("检查游戏锁目录", &directory, source))?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(DataError::InvalidSettingsValue("游戏锁目录必须是普通目录"));
    }
    let path = directory.join(".content-task.lock");
    let lock = open_lock_file(&path)?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => DataError::GameDirectoryBusy,
        fs::TryLockError::Error(source) => io_error("锁定游戏目录", &path, source),
    })?;
    Ok(lock)
}

/// Exclusively reserve both download destinations until installation or cleanup finishes.
pub fn lock_install_directories(paths: &AppPaths) -> DataResult<Vec<fs::File>> {
    let mut guards = Vec::new();
    let mut directories = Vec::new();
    for directory in [&paths.minecraft_root, &paths.cache_dir] {
        let canonical = directory.canonicalize()
            .map_err(|source| io_error("resolve install directory", directory, source))?;
        if directories.contains(&canonical) { continue; }
        let file = open_lock_file(&canonical.join(".nacl-install.lock"))?;
        file.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => DataError::InstallDirectoryBusy,
            fs::TryLockError::Error(source) => io_error("lock install directory", directory, source),
        })?;
        directories.push(canonical);
        guards.push(file);
    }
    Ok(guards)
}

fn storage_lock_error(defaults: &AppPaths, error: fs::TryLockError) -> DataError {
    match error {
        fs::TryLockError::WouldBlock => DataError::InvalidSettingsValue(
            "启动器正在使用或更改存储目录，请在任务结束后重试",
        ),
        fs::TryLockError::Error(source) => io_error("lock storage configuration", &defaults.config_dir, source),
    }
}

fn open_storage_lock(defaults: &AppPaths) -> DataResult<fs::File> {
    fs::create_dir_all(&defaults.config_dir)
        .map_err(|source| io_error("create config directory", &defaults.config_dir, source))?;
    let metadata = fs::symlink_metadata(&defaults.config_dir)
        .map_err(|source| io_error("inspect config directory", &defaults.config_dir, source))?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(DataError::InvalidSettingsValue("配置目录必须是普通目录"));
    }
    open_lock_file(&defaults.config_dir.join(".storage-paths.lock"))
}

pub(crate) fn open_lock_file(path: &Path) -> DataResult<fs::File> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() || is_reparse(&metadata) => {
            return Err(DataError::InvalidSettingsValue("锁文件必须是普通文件"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(source) => return Err(io_error("inspect storage lock", path, source)),
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000).share_mode(0x0000_0001 | 0x0000_0002);
    }
    let lock = options.open(path).map_err(|source| io_error("open storage lock", path, source))?;
    let metadata = lock.metadata().map_err(|source| io_error("inspect storage lock", path, source))?;
    if !metadata.is_file() || is_reparse(&metadata) {
        return Err(DataError::InvalidSettingsValue("锁文件必须是普通文件"));
    }
    Ok(lock)
}

pub(crate) fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn verify_storage_writable(paths: &AppPaths) -> DataResult<()> {
    for directory in [
        &paths.config_dir,
        &paths.instances_dir,
        &paths.minecraft_root,
        &paths.minecraft_root.join("versions"),
        &paths.assets_dir,
        &paths.libraries_dir,
        &paths.cache_dir,
        &paths.manifests_dir,
        &paths.versions_dir,
        &paths.downloads_dir,
        &paths.runtimes_dir,
        &paths.logs_dir,
    ] {
        NamedTempFile::new_in(directory).map_err(|source| {
            io_error("verify storage directory is writable", directory, source)
        })?;
    }
    Ok(())
}

fn load_storage_paths(defaults: &AppPaths) -> DataResult<StoragePathSettings> {
    let missing = match fs::symlink_metadata(&defaults.storage_paths_file) {
        Ok(metadata) => {
            #[cfg(windows)]
            let is_reparse = {
                use std::os::windows::fs::MetadataExt;
                metadata.file_attributes() & 0x400 != 0
            };
            #[cfg(not(windows))]
            let is_reparse = metadata.file_type().is_symlink();
            if !metadata.is_file() || is_reparse {
                return Err(DataError::InvalidSettingsValue(
                    "存储路径配置必须是普通文件",
                ));
            }
            false
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(source) => {
            return Err(io_error(
                "inspect storage paths",
                &defaults.storage_paths_file,
                source,
            ))
        }
    };
    if missing {
        let mut settings = StoragePathSettings::default();
        settings.game_directories.push(GameDirectory {
            path: defaults.minecraft_root.clone(),
            legacy_instances_directory: None,
        });
        settings.active_game_directory = Some(defaults.minecraft_root.clone());
        let legacy = defaults.roaming_root.join("instances");
        if legacy.is_dir() {
            let path = legacy.join(".minecraft");
            if !paths_equal(&path, &defaults.minecraft_root) {
                settings.game_directories.push(GameDirectory {
                    path,
                    legacy_instances_directory: Some(legacy),
                });
            }
        }
        validate_storage_paths(&settings)?;
        validate_storage_paths_against_defaults(&settings, defaults)?;
        return Ok(settings);
    }
    let contents = fs::read_to_string(&defaults.storage_paths_file).map_err(|source| {
        io_error(
            "read storage paths file",
            &defaults.storage_paths_file,
            source,
        )
    })?;
    let mut settings =
        serde_json::from_str::<StoragePathSettings>(&contents).map_err(|source| {
            DataError::InvalidSettings {
                path: defaults.storage_paths_file.clone(),
                source,
            }
        })?;
    if settings.schema_version == 1 {
        let legacy_records = settings
            .instances_directory
            .take()
            .unwrap_or_else(|| defaults.roaming_root.join("instances"));
        // v1 always appended this component, even to a directory named .minecraft.
        let legacy_root = legacy_records.join(".minecraft");
        settings.schema_version = STORAGE_PATHS_SCHEMA_VERSION;
        // When installed in the record directory, the new default cache would
        // overlap it. Retain the actual v1 default unless a cache was specified.
        let same_root = paths_equal(&legacy_root, &defaults.minecraft_root);
        if same_root
            && settings.cache_directory.is_none()
            && defaults.cache_dir.parent().is_some_and(|dir| paths_equal(dir, &legacy_records))
        {
            settings.cache_directory = Some(defaults.local_root.join("cache"));
        }
        let default_conflicts = same_root || paths_equal(&legacy_records, &defaults.minecraft_root);
        let legacy = GameDirectory {
            path: legacy_root,
            legacy_instances_directory: Some(legacy_records),
        };
        if default_conflicts {
            // The default would either hide the v1 records or contain their game root.
            settings.active_game_directory = Some(legacy.path.clone());
            settings.game_directories = vec![legacy];
        } else {
            settings.active_game_directory = Some(defaults.minecraft_root.clone());
            settings.game_directories = vec![
                GameDirectory {
                    path: defaults.minecraft_root.clone(),
                    legacy_instances_directory: None,
                },
                legacy,
            ];
        }
    }
    validate_storage_paths(&settings)?;
    validate_storage_paths_against_defaults(&settings, defaults)?;
    Ok(settings)
}

fn validate_storage_paths(settings: &StoragePathSettings) -> DataResult<()> {
    if settings.schema_version != STORAGE_PATHS_SCHEMA_VERSION {
        return Err(DataError::InvalidSettingsValue("不支持的存储路径配置版本"));
    }
    if let Some(active) = &settings.active_game_directory {
        if !settings
            .game_directories
            .iter()
            .any(|entry| paths_equal(&entry.path, active))
        {
            return Err(DataError::InvalidSettingsValue("当前游戏目录未登记"));
        }
    } else if !settings.game_directories.is_empty() {
        return Err(DataError::InvalidSettingsValue("未选择当前游戏目录"));
    }
    for (index, entry) in settings.game_directories.iter().enumerate() {
        for path in std::iter::once(&entry.path).chain(entry.legacy_instances_directory.iter()) {
            if !path.is_absolute()
                || path.parent().is_none()
                || path.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )
                })
            {
                return Err(DataError::InvalidSettingsValue(
                    "游戏目录必须是规范的非磁盘根绝对路径",
                ));
            }
        }
        if settings.game_directories[..index]
            .iter()
            .any(|other| paths_equal(&entry.path, &other.path))
        {
            return Err(DataError::InvalidSettingsValue("游戏目录重复"));
        }
    }
    for path in [
        settings.instances_directory.as_ref(),
        settings.cache_directory.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if !path.is_absolute() || path.parent().is_none() {
            return Err(DataError::InvalidSettingsValue(
                "自定义存储目录必须是非磁盘根目录的绝对路径",
            ));
        }
    }
    if let (Some(instances), Some(cache)) = (
        settings.instances_directory.as_ref(),
        settings.cache_directory.as_ref(),
    ) {
        if paths_overlap(instances, cache) {
            return Err(DataError::InvalidSettingsValue(
                "实例目录和缓存目录不能相同或互相包含",
            ));
        }
    }
    Ok(())
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    normalized_path(left) == normalized_path(right)
}

fn normalized_path(path: &Path) -> String {
    let path = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let path = if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    path.trim_end_matches('\\').to_owned()
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    let left = normalized_path(left);
    let right = normalized_path(right);
    let left = left.trim_end_matches('\\');
    let right = right.trim_end_matches('\\');
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|suffix| suffix.starts_with('\\'))
        || right
            .strip_prefix(left)
            .is_some_and(|suffix| suffix.starts_with('\\'))
}

/// Resolve junctions/symlinks even when the final directory does not exist yet.
fn resolved_storage_path(path: &Path) -> DataResult<PathBuf> {
    let mut ancestor = path;
    let mut suffix = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let mut resolved = fs::canonicalize(ancestor)
                    .map_err(|source| io_error("resolve storage directory", ancestor, source))?;
                for component in suffix.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let name = ancestor
                    .file_name()
                    .ok_or(DataError::InvalidSettingsValue("无法解析存储目录"))?;
                suffix.push(name.to_os_string());
                ancestor = ancestor
                    .parent()
                    .ok_or(DataError::InvalidSettingsValue("无法解析存储目录"))?;
            }
            Err(source) => return Err(io_error("inspect storage directory", ancestor, source)),
        }
    }
}

fn validate_storage_paths_against_defaults(
    settings: &StoragePathSettings,
    defaults: &AppPaths,
) -> DataResult<()> {
    let cache = settings
        .cache_directory
        .as_deref()
        .unwrap_or(&defaults.cache_dir);
    if cache.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    }) {
        return Err(DataError::InvalidSettingsValue("缓存目录必须是规范路径"));
    }
    let cache_resolved = resolved_storage_path(cache)?;
    let protected = [
        &defaults.config_dir,
        &defaults.runtimes_dir,
        &defaults.logs_dir,
    ]
    .iter()
    .map(|path| resolved_storage_path(path))
    .collect::<DataResult<Vec<_>>>()?;
    if protected
        .iter()
        .any(|path| paths_overlap(path, &cache_resolved))
    {
        return Err(DataError::InvalidSettingsValue("缓存目录与受保护目录重叠"));
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut legacy_records: Vec<(usize, PathBuf)> = Vec::new();
    for entry in &settings.game_directories {
        let root = resolved_storage_path(&entry.path)?;
        if roots.iter().any(|other| paths_overlap(other, &root)) {
            return Err(DataError::InvalidSettingsValue("游戏目录重复或互相包含"));
        }
        if paths_overlap(&root, &cache_resolved)
            || protected.iter().any(|path| paths_overlap(path, &root))
        {
            return Err(DataError::InvalidSettingsValue(
                "游戏目录与缓存或受保护目录重叠",
            ));
        }
        if let Some(records) = &entry.legacy_instances_directory {
            let records = resolved_storage_path(records)?;
            if paths_overlap(&records, &cache_resolved)
                || protected.iter().any(|path| paths_overlap(path, &records))
            {
                return Err(DataError::InvalidSettingsValue(
                    "旧实例记录目录与缓存或受保护目录重叠",
                ));
            }
            if !paths_equal(&records, &root)
                && !(entry
                    .path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(".minecraft"))
                    && root
                        .parent()
                        .is_some_and(|parent| paths_equal(parent, &records)))
            {
                return Err(DataError::InvalidSettingsValue(
                    "旧实例记录目录与游戏根的关系无效",
                ));
            }
            legacy_records.push((roots.len(), records));
        }
        roots.push(root);
    }
    for (owner, records) in &legacy_records {
        if roots
            .iter()
            .enumerate()
            .any(|(index, root)| index != *owner && paths_overlap(root, records))
        {
            return Err(DataError::InvalidSettingsValue(
                "旧实例记录目录与其他游戏根重叠",
            ));
        }
    }
    for game in settings
        .game_directories
        .iter()
        .map(|entry| entry.path.as_path())
        .chain(settings.active_game_directory.iter().map(PathBuf::as_path))
    {
        if paths_overlap(game, cache) {
            return Err(DataError::InvalidSettingsValue(
                "游戏目录和缓存目录不能相同或互相包含",
            ));
        }
    }
    for custom in settings
        .game_directories
        .iter()
        .flat_map(|entry| {
            std::iter::once(entry.path.as_path()).chain(
                entry
                    .legacy_instances_directory
                    .iter()
                    .map(PathBuf::as_path),
            )
        })
        .chain(std::iter::once(cache))
    {
        if [
            defaults.config_dir.as_path(),
            defaults.runtimes_dir.as_path(),
            defaults.logs_dir.as_path(),
        ]
        .into_iter()
        .any(|protected| paths_overlap(custom, protected))
        {
            return Err(DataError::InvalidSettingsValue(
                "自定义实例或缓存目录不能包含 NaCL 的配置、运行环境或日志目录",
            ));
        }
    }
    Ok(())
}

pub fn set_theme(theme: Theme) -> DataResult<LauncherSettings> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    let mut edit = SettingsEdit::begin(&paths)?;
    edit.settings.theme = theme;
    edit.commit()
}

pub type SettingsPatch = serde_json::Map<String, serde_json::Value>;

fn apply_settings_patch<T: Serialize + serde::de::DeserializeOwned>(
    current: &T,
    changes: SettingsPatch,
) -> DataResult<T> {
    let mut value = serde_json::to_value(current).map_err(DataError::SerializeSettings)?;
    for (key, field) in changes {
        value[key] = field;
    }
    serde_json::from_value(value)
        .map_err(|_| DataError::InvalidSettingsValue("设置值类型无效，请检查输入"))
}

pub fn update_settings(changes: SettingsPatch) -> DataResult<LauncherSettings> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    update_settings_in(&paths, changes)
}

fn update_settings_in(paths: &AppPaths, mut changes: SettingsPatch) -> DataResult<LauncherSettings> {
    let mut edit = SettingsEdit::begin(paths)?;
    // Only instance operations own the selection.
    changes.remove("selectedInstanceId");
    edit.settings = apply_settings_patch(&edit.settings, changes)?;
    edit.commit()
}

pub fn update_download_settings(changes: SettingsPatch) -> DataResult<DownloadSettings> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    let _lock = settings_lock(&paths)?;
    let current = read_download_settings(&paths)?.unwrap_or_default();
    let settings = apply_settings_patch(&current, changes)?;
    write_download_settings(&paths, &settings)?;
    Ok(settings)
}

fn settings_lock(paths: &AppPaths) -> DataResult<fs::File> {
    config_lock(paths, ".launcher-settings.lock", "启动器设置正在保存，请稍后重试")
}

pub(crate) fn config_lock(paths: &AppPaths, name: &str, busy: &'static str) -> DataResult<fs::File> {
    fs::create_dir_all(&paths.config_dir)
        .map_err(|source| io_error("create config directory", &paths.config_dir, source))?;
    let path = paths.config_dir.join(name);
    let lock = open_lock_file(&path)?;
    lock.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => DataError::InvalidSettingsValue(busy),
        fs::TryLockError::Error(source) => io_error("lock configuration", &path, source),
    })?;
    Ok(lock)
}

pub(crate) struct SettingsEdit<'a> {
    paths: &'a AppPaths,
    _lock: fs::File,
    pub(crate) settings: LauncherSettings,
}

impl<'a> SettingsEdit<'a> {
    pub(crate) fn begin(paths: &'a AppPaths) -> DataResult<Self> {
        let lock = settings_lock(paths)?;
        let settings = read_settings(paths)?.unwrap_or_default();
        Ok(Self {
            paths,
            _lock: lock,
            settings,
        })
    }

    pub(crate) fn commit(mut self) -> DataResult<LauncherSettings> {
        if !self.settings.remember_last_instance {
            self.settings.selected_instance_id = None;
        }
        write_settings(self.paths, &self.settings)?;
        Ok(self.settings)
    }
}

pub fn load_or_create_settings(paths: &AppPaths) -> DataResult<LauncherSettings> {
    load_or_create_preferences(paths, read_settings, write_settings)
}

fn load_or_create_preferences<T: Default>(
    paths: &AppPaths,
    read: fn(&AppPaths) -> DataResult<Option<T>>,
    write: fn(&AppPaths, &T) -> DataResult<()>,
) -> DataResult<T> {
    if let Some(settings) = read(paths)? {
        return Ok(settings);
    }
    // Recheck under the writer lock before publishing defaults.
    let _lock = settings_lock(paths)?;
    if let Some(settings) = read(paths)? {
        return Ok(settings);
    }
    let settings = T::default();
    write(paths, &settings)?;
    Ok(settings)
}

fn read_preferences<T: serde::de::DeserializeOwned>(path: &Path) -> DataResult<Option<T>> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_error("read settings file", path, source)),
    };
    serde_json::from_str(&contents).map(Some).map_err(|source| DataError::InvalidSettings {
        path: path.to_path_buf(),
        source,
    })
}

fn read_settings(paths: &AppPaths) -> DataResult<Option<LauncherSettings>> {
    let Some(mut settings) = read_preferences::<LauncherSettings>(&paths.settings_file)? else {
        return Ok(None);
    };
    validate_settings(&settings)?;
    if !settings.remember_last_instance {
        settings.selected_instance_id = None;
    }
    Ok(Some(settings))
}

pub fn save_settings(paths: &AppPaths, settings: &LauncherSettings) -> DataResult<()> {
    let _lock = settings_lock(paths)?;
    write_settings(paths, settings)
}

fn write_settings(paths: &AppPaths, settings: &LauncherSettings) -> DataResult<()> {
    validate_settings(settings)?;
    if settings.remember_last_instance {
        save_json_atomically(paths, &paths.settings_file, settings)
    } else {
        let mut sanitized = settings.clone();
        sanitized.selected_instance_id = None;
        save_json_atomically(paths, &paths.settings_file, &sanitized)
    }
}

fn read_download_settings(paths: &AppPaths) -> DataResult<Option<DownloadSettings>> {
    let settings = read_preferences(&paths.download_settings_file)?;
    if let Some(value) = &settings {
        validate_download_settings(value)?;
    }
    Ok(settings)
}

pub fn load_or_create_download_settings(paths: &AppPaths) -> DataResult<DownloadSettings> {
    load_or_create_preferences(paths, read_download_settings, write_download_settings)
}

pub fn save_download_settings(paths: &AppPaths, settings: &DownloadSettings) -> DataResult<()> {
    let _lock = settings_lock(paths)?;
    write_download_settings(paths, settings)
}

fn write_download_settings(paths: &AppPaths, settings: &DownloadSettings) -> DataResult<()> {
    validate_download_settings(settings)?;
    save_json_atomically(paths, &paths.download_settings_file, settings)
}

fn save_json_atomically<T: Serialize>(
    paths: &AppPaths,
    destination: &Path,
    value: &T,
) -> DataResult<()> {
    fs::create_dir_all(&paths.config_dir)
        .map_err(|source| io_error("create config directory", &paths.config_dir, source))?;

    let contents = serde_json::to_vec_pretty(value).map_err(DataError::SerializeSettings)?;
    let mut temporary = NamedTempFile::new_in(&paths.config_dir)
        .map_err(|source| io_error("create temporary settings file", &paths.config_dir, source))?;
    temporary
        .write_all(&contents)
        .and_then(|_| temporary.write_all(b"\n"))
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|source| io_error("write temporary settings file", temporary.path(), source))?;

    temporary
        .persist(destination)
        .map_err(|error| io_error("replace settings file", destination, error.error))?;
    Ok(())
}

fn validate_settings(settings: &LauncherSettings) -> DataResult<()> {
    if settings.schema_version != SETTINGS_SCHEMA_VERSION {
        return Err(DataError::InvalidSettingsValue(
            "unsupported settings schema version",
        ));
    }
    if !crate::language::validate_default_language(&settings.default_game_language) {
        return Err(DataError::InvalidSettingsValue("不支持的默认游戏语言"));
    }
    if !(1024..=32768).contains(&settings.default_memory_mb) {
        return Err(DataError::InvalidSettingsValue(
            "default memory must be between 1024 MB and 32768 MB",
        ));
    }
    if !(854..=7680).contains(&settings.default_window_width)
        || !(480..=4320).contains(&settings.default_window_height)
    {
        return Err(DataError::InvalidSettingsValue(
            "default game window size is outside the supported range",
        ));
    }
    if !(1..=365).contains(&settings.log_retention_days) {
        return Err(DataError::InvalidSettingsValue(
            "log retention must be between 1 and 365 days",
        ));
    }
    if settings
        .preferred_java_path
        .as_ref()
        .is_some_and(|path| path.as_os_str().is_empty())
    {
        return Err(DataError::InvalidSettingsValue(
            "preferred Java path cannot be empty",
        ));
    }
    Ok(())
}

fn validate_download_settings(settings: &DownloadSettings) -> DataResult<()> {
    if settings.schema_version != SETTINGS_SCHEMA_VERSION {
        return Err(DataError::InvalidSettingsValue(
            "unsupported download settings schema version",
        ));
    }
    if !(1..=16).contains(&settings.concurrent_downloads) {
        return Err(DataError::InvalidSettingsValue(
            "download concurrency must be between 1 and 16",
        ));
    }
    if !(1..=16).contains(&settings.connections_per_download) {
        return Err(DataError::InvalidSettingsValue(
            "connections per download must be between 1 and 16",
        ));
    }
    if !(1..=1024).contains(&settings.segmented_download_threshold_mib) {
        return Err(DataError::InvalidSettingsValue(
            "segmented download threshold must be between 1 and 1024 MiB",
        ));
    }
    if settings.retry_count > 10 {
        return Err(DataError::InvalidSettingsValue(
            "download retry count must be between 0 and 10",
        ));
    }
    if !(5..=300).contains(&settings.connection_timeout_seconds) {
        return Err(DataError::InvalidSettingsValue(
            "connection timeout must be between 5 and 300 seconds",
        ));
    }
    if !settings.verify_after_download {
        return Err(DataError::InvalidSettingsValue(
            "download verification cannot be disabled",
        ));
    }
    Ok(())
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> DataError {
    DataError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn install_guard_reserves_each_destination_and_releases_after_partial_failure() {
        let temp = tempfile::tempdir().unwrap();
        let mut paths = super::AppPaths::from_roots(temp.path().join("roaming"), temp.path().join("local"));
        paths.initialize().unwrap();
        let original_root = paths.minecraft_root.clone();
        let original_cache = paths.cache_dir.clone();
        let first = super::lock_install_directories(&paths).unwrap();
        paths.minecraft_root = temp.path().join("other-root");
        std::fs::create_dir(&paths.minecraft_root).unwrap();
        assert!(super::lock_install_directories(&paths).is_err());
        paths.cache_dir = paths.minecraft_root.clone();
        let independent = super::lock_install_directories(&paths).unwrap();
        drop(independent);
        paths.minecraft_root = original_root;
        assert!(super::lock_install_directories(&paths).is_err());
        drop(first);
        paths.cache_dir = original_cache;
        assert!(super::lock_install_directories(&paths).is_ok());
    }

    #[test]
    fn read_only_storage_preserves_legacy_registration_without_rewriting() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        std::fs::create_dir_all(&defaults.config_dir).unwrap();
        let legacy = root.path().join("old-instances");
        let old = serde_json::json!({"schemaVersion": 1, "instancesDirectory": legacy, "cacheDirectory": null}).to_string();
        std::fs::write(&defaults.storage_paths_file, &old).unwrap();
        let configuration = super::read_storage_path_configuration_in(&defaults).unwrap();
        assert!(configuration
            .storage_paths
            .game_directories
            .iter()
            .any(|entry| entry.path == legacy.join(".minecraft")
                && entry.legacy_instances_directory.as_deref() == Some(legacy.as_path())));
        assert_eq!(
            std::fs::read_to_string(&defaults.storage_paths_file).unwrap(),
            old
        );
        assert!(!legacy.exists());
    }
    #[test]
    fn corrupted_storage_cannot_be_read_or_overwritten_by_recovery() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        std::fs::create_dir_all(&defaults.config_dir).unwrap();
        let damaged = b"{broken storage";
        std::fs::write(&defaults.storage_paths_file, damaged).unwrap();
        assert!(super::read_storage_path_configuration_in(&defaults).is_err());
        let game = root.path().join("recovery/.minecraft");
        let cache = root.path().join("recovery/cache");
        let next = super::StoragePathSettings {
            game_directories: vec![super::GameDirectory {
                path: game.clone(),
                legacy_instances_directory: None,
            }],
            active_game_directory: Some(game),
            cache_directory: Some(cache),
            ..Default::default()
        };
        assert!(super::update_storage_paths_in(&defaults, next).is_err());
        assert_eq!(
            std::fs::read(&defaults.storage_paths_file).unwrap(),
            damaged
        );
    }
    #[test]
    fn reads_blocked_defaults_without_writes_and_recovers_with_both_paths() {
        let root = tempfile::tempdir().unwrap();
        let install = root.path().join("install");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(install.join(".minecraft"), b"blocked-game").unwrap();
        std::fs::write(install.join("cache"), b"blocked-cache").unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            install.clone(),
        );
        std::fs::create_dir_all(&defaults.config_dir).unwrap();
        let original_settings = br#"{"schemaVersion":1,"theme":"light"}"#;
        std::fs::write(&defaults.settings_file, original_settings).unwrap();
        let current = super::read_storage_path_configuration_in(&defaults).unwrap();
        assert_eq!(current.paths.minecraft_root, install.join(".minecraft"));
        assert_eq!(current.paths.cache_dir, install.join("cache"));
        assert_eq!(current.storage_paths.game_directories.len(), 1);
        assert!(!defaults.storage_paths_file.exists());
        assert_eq!(
            std::fs::read(&defaults.settings_file).unwrap(),
            original_settings
        );
        let game = root.path().join("recovery").join(".minecraft");
        let cache = root.path().join("recovery").join("cache");
        let mut next = current.storage_paths;
        next.game_directories.push(super::GameDirectory {
            path: game.clone(),
            legacy_instances_directory: None,
        });
        next.active_game_directory = Some(game.clone());
        next.cache_directory = Some(cache.clone());
        super::update_storage_paths_in(&defaults, next).unwrap();
        let resumed = super::AppPaths::resolve_in(&defaults).unwrap();
        assert_eq!(resumed.minecraft_root, game);
        assert_eq!(resumed.cache_dir, cache);
        assert_eq!(
            std::fs::read(install.join(".minecraft")).unwrap(),
            b"blocked-game"
        );
        assert_eq!(
            std::fs::read(install.join("cache")).unwrap(),
            b"blocked-cache"
        );
        assert_eq!(
            std::fs::read(&defaults.settings_file).unwrap(),
            original_settings
        );
    }
    #[cfg(windows)]
    #[test]
    fn rejects_junction_alias_before_creating_any_game_root() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        let target = root.path().join("existing");
        let alias = root.path().join("junction");
        std::fs::create_dir_all(&target).unwrap();
        let output = std::process::Command::new("cmd.exe")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let settings = super::StoragePathSettings {
            game_directories: vec![
                super::GameDirectory {
                    path: target.clone(),
                    legacy_instances_directory: None,
                },
                super::GameDirectory {
                    path: alias,
                    legacy_instances_directory: None,
                },
            ],
            active_game_directory: Some(target.clone()),
            ..Default::default()
        };
        assert!(super::update_storage_paths_in(&defaults, settings).is_err());
        assert!(!target.join(".nacl").exists());
        assert!(!defaults.storage_paths_file.exists());
    }
    #[test]
    fn rejects_legacy_record_directory_overlapping_cache_before_initializing() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        let game = root.path().join("legacy").join(".minecraft");
        let records = root.path().join("legacy");
        let settings = super::StoragePathSettings {
            game_directories: vec![super::GameDirectory {
                path: game.clone(),
                legacy_instances_directory: Some(records.clone()),
            }],
            active_game_directory: Some(game),
            cache_directory: Some(records.join("cache")),
            ..Default::default()
        };
        assert!(super::update_storage_paths_in(&defaults, settings).is_err());
        assert!(!records.exists());
        assert!(!defaults.storage_paths_file.exists());
    }
    #[cfg(windows)]
    #[test]
    fn rejects_same_game_root_with_extended_path_alias() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        let game = root.path().join("game");
        std::fs::create_dir_all(&game).unwrap();
        let alias = std::path::PathBuf::from(format!(r"\\?\{}", game.display()));
        let settings = super::StoragePathSettings {
            game_directories: vec![
                super::GameDirectory {
                    path: game.clone(),
                    legacy_instances_directory: None,
                },
                super::GameDirectory {
                    path: alias,
                    legacy_instances_directory: None,
                },
            ],
            active_game_directory: Some(game),
            ..Default::default()
        };
        assert!(super::update_storage_paths_in(&defaults, settings).is_err());
        assert!(!defaults.storage_paths_file.exists());
    }
    #[test]
    fn default_game_language_is_persisted_and_validated() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let mut settings = super::load_or_create_settings(&paths).unwrap();
        assert_eq!(settings.default_game_language, "zh_cn");
        settings.default_game_language = "en_us".to_owned();
        super::save_settings(&paths, &settings).unwrap();
        assert_eq!(
            super::load_or_create_settings(&paths)
                .unwrap()
                .default_game_language,
            "en_us"
        );
        settings.default_game_language = "not_a_language".to_owned();
        assert!(super::save_settings(&paths, &settings).is_err());
        assert_eq!(
            super::load_or_create_settings(&paths)
                .unwrap()
                .default_game_language,
            "en_us"
        );
    }
    #[test]
    fn v1_registration_preserves_the_nested_root_without_creating_it() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        std::fs::create_dir_all(&defaults.config_dir).unwrap();
        let legacy = root.path().join("old").join(".minecraft");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("keep.txt"), "keep").unwrap();
        let old = serde_json::json!({"schemaVersion": 1, "instancesDirectory": legacy, "cacheDirectory": null});
        std::fs::write(&defaults.storage_paths_file, old.to_string()).unwrap();
        let settings = super::load_storage_paths(&defaults).unwrap();
        assert_eq!(settings.schema_version, 2);
        assert_eq!(
            settings.active_game_directory.as_ref(),
            Some(&defaults.minecraft_root)
        );
        assert!(settings
            .game_directories
            .iter()
            .any(|entry| entry.path == legacy.join(".minecraft")
                && entry.legacy_instances_directory.as_ref() == Some(&legacy)));
        assert!(!legacy.join(".minecraft").exists());
        assert_eq!(
            std::fs::read_to_string(legacy.join("keep.txt")).unwrap(),
            "keep"
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &std::fs::read(&defaults.storage_paths_file).unwrap()
            )
            .unwrap()["schemaVersion"],
            1
        );
    }
    #[test]
    fn v1_recycle_and_restore_leave_the_same_named_outer_version_untouched() {
        check_v1_recycle("install");
        check_v1_recycle("old");
        check_v1_recycle("old/.minecraft");
    }

    fn check_v1_recycle(installation: &str) {
        use crate::instance::{
            create_instance_in, delete_instance_in, restore_instance_in, CreateInstanceRequest,
        };
        let root = tempfile::tempdir().unwrap();
        let defaults = AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join(installation),
        );
        let records = root.path().join("old/.minecraft");
        let old = StoragePathSettings {
            schema_version: 1,
            instances_directory: Some(records.clone()),
            ..Default::default()
        };
        let original = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"))
            .with_storage_paths(&old);
        let item = create_instance_in(&original, CreateInstanceRequest {
            name: "A".into(), game_version: "1.21.1".into(),
        }).unwrap();
        let outer = records.join("versions/A");
        let inner = records.join(".minecraft/versions/A");
        fs::create_dir_all(&outer).unwrap();
        fs::write(outer.join("marker"), b"PCL").unwrap();
        fs::write(inner.join("marker"), b"NaCL").unwrap();
        fs::write(&defaults.storage_paths_file, serde_json::to_vec(&old).unwrap()).unwrap();

        let snapshot = super::read_storage_path_configuration_in(&defaults).unwrap();
        let mut settings = snapshot.storage_paths;
        if installation == "install" {
            assert_eq!(settings.game_directories.len(), 2);
            assert_eq!(snapshot.paths.minecraft_root, defaults.minecraft_root);
            settings.active_game_directory = Some(original.minecraft_root.clone());
        } else {
            assert_eq!(settings.game_directories.len(), 1);
            let active = AppPaths::resolve_in(&defaults).unwrap();
            assert_eq!(active.minecraft_root, original.minecraft_root);
            assert_eq!(active.instances_dir, records);
            if installation == "old/.minecraft" {
                assert_eq!(active.cache_dir, original.cache_dir);
            }
        }
        super::update_storage_paths_in(&defaults, settings).unwrap();
        let paths = AppPaths::resolve_in(&defaults).unwrap();
        assert_eq!(paths.minecraft_root, original.minecraft_root);
        assert_eq!(paths.instances_dir, records);
        delete_instance_in(&paths, &item.id).unwrap();
        assert!(!inner.exists());
        assert_eq!(fs::read(outer.join("marker")).unwrap(), b"PCL");
        restore_instance_in(&paths, &item.id).unwrap();
        assert_eq!(fs::read(inner.join("marker")).unwrap(), b"NaCL");
        assert_eq!(fs::read(outer.join("marker")).unwrap(), b"PCL");
    }

    #[test]
    fn ambiguous_v2_legacy_root_allows_recovery_but_not_activation() {
        let root = tempfile::tempdir().unwrap();
        let defaults = AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join("install"),
        );
        fs::create_dir_all(&defaults.config_dir).unwrap();
        let records = root.path().join("old/.minecraft");
        let mut settings = super::load_storage_paths(&defaults).unwrap();
        settings.game_directories.push(super::GameDirectory {
            path: records.clone(), legacy_instances_directory: Some(records.clone()),
        });
        settings.active_game_directory = Some(records.clone());
        let saved = serde_json::to_vec(&settings).unwrap();
        fs::write(&defaults.storage_paths_file, &saved).unwrap();
        assert!(AppPaths::resolve_in(&defaults).is_err());
        let mut recovery = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
        assert_eq!(recovery, settings);
        assert_eq!(fs::read(&defaults.storage_paths_file).unwrap(), saved);
        recovery.active_game_directory = Some(defaults.minecraft_root.clone());
        super::update_storage_paths_in(&defaults, recovery).unwrap();
        assert!(super::update_storage_paths_in(&defaults, settings).is_err());
        assert_eq!(AppPaths::resolve_in(&defaults).unwrap().minecraft_root, defaults.minecraft_root);
        assert!(!records.exists());
    }

    #[test]
    fn stale_storage_snapshot_cannot_discard_a_concurrent_registration() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join("install"),
        );
        let snapshot = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
        let mut concurrent = snapshot.clone();
        concurrent.game_directories.push(super::GameDirectory {
            path: root.path().join("registered"), legacy_instances_directory: None,
        });
        super::update_storage_paths_in(&defaults, concurrent.clone()).unwrap();
        let saved = std::fs::read(&defaults.storage_paths_file).unwrap();
        let candidate = root.path().join("candidate");
        let mut stale = snapshot.clone();
        stale.game_directories.push(super::GameDirectory {
            path: candidate.clone(), legacy_instances_directory: None,
        });
        stale.active_game_directory = Some(candidate.clone());
        let error = super::update_storage_paths_if_unchanged_in(&defaults, stale, Some(snapshot)).unwrap_err();
        assert!(error.to_string().contains("存储配置已更改，请重新读取"));
        assert_eq!(std::fs::read(&defaults.storage_paths_file).unwrap(), saved);
        assert!(!candidate.exists());
        assert_eq!(super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths, concurrent);
    }

    #[test]
    fn matching_storage_snapshot_updates_and_independent_lock_blocks_writes() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join("install"),
        );
        let snapshot = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
        let mut updated = snapshot.clone();
        let candidate = root.path().join("selected");
        updated.game_directories.push(super::GameDirectory {
            path: candidate.clone(), legacy_instances_directory: None,
        });
        updated.active_game_directory = Some(candidate);
        let result = super::update_storage_paths_if_unchanged_in(&defaults, updated.clone(), Some(snapshot)).unwrap();
        assert_eq!(result.storage_paths, updated);
        let saved = std::fs::read(&defaults.storage_paths_file).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).write(true)
            .open(defaults.config_dir.join(".storage-paths.lock")).unwrap();
        lock.try_lock().unwrap();
        let mut blocked = updated.clone();
        blocked.cache_directory = Some(root.path().join("blocked-cache"));
        assert!(super::update_storage_paths_in(&defaults, blocked).is_err());
        assert_eq!(std::fs::read(&defaults.storage_paths_file).unwrap(), saved);
        assert!(!root.path().join("blocked-cache").exists());
        drop(lock);
        assert_eq!(super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths, updated);
    }

    #[test]
    fn storage_lock_blocks_a_separate_process() {
        const CHILD_ROOT: &str = "NACL_TEST_STORAGE_LOCK_CHILD_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = std::path::PathBuf::from(root);
            let defaults = super::AppPaths::from_installation_roots(
                root.join("roaming"), root.join("local"), root.join("install"),
            );
            let mut settings = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
            settings.cache_directory = Some(root.join("child-cache"));
            assert!(super::update_storage_paths_in(&defaults, settings).is_err());
            assert!(!root.join("child-cache").exists());
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join("install"),
        );
        let settings = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
        super::update_storage_paths_in(&defaults, settings).unwrap();
        let saved = std::fs::read(&defaults.storage_paths_file).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).write(true)
            .open(defaults.config_dir.join(".storage-paths.lock")).unwrap();
        lock.try_lock().unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "data::tests::storage_lock_blocks_a_separate_process", "--nocapture"])
            .env(CHILD_ROOT, root.path()).output().unwrap();
        assert!(child.status.success(), "child failed: {} {}", String::from_utf8_lossy(&child.stdout), String::from_utf8_lossy(&child.stderr));
        assert_eq!(std::fs::read(&defaults.storage_paths_file).unwrap(), saved);
        assert!(!root.path().join("child-cache").exists());
    }

    #[test]
    fn rejects_non_file_storage_lock_without_initializing_candidate() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"), root.path().join("local"), root.path().join("install"),
        );
        std::fs::create_dir_all(defaults.config_dir.join(".storage-paths.lock")).unwrap();
        let mut candidate = super::read_storage_path_configuration_in(&defaults).unwrap().storage_paths;
        let game = root.path().join("candidate");
        candidate.game_directories.push(super::GameDirectory {
            path: game.clone(), legacy_instances_directory: None,
        });
        candidate.active_game_directory = Some(game.clone());
        assert!(super::update_storage_paths_in(&defaults, candidate).is_err());
        assert!(!game.exists());
        assert!(!defaults.storage_paths_file.exists());
    }

    #[test]
    fn failed_new_root_initialization_does_not_replace_saved_configuration() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        let initial = super::StoragePathSettings {
            game_directories: vec![super::GameDirectory {
                path: defaults.minecraft_root.clone(),
                legacy_instances_directory: None,
            }],
            active_game_directory: Some(defaults.minecraft_root.clone()),
            ..Default::default()
        };
        super::update_storage_paths_in(&defaults, initial).unwrap();
        let saved = std::fs::read(&defaults.storage_paths_file).unwrap();
        let invalid = root.path().join("blocked");
        std::fs::create_dir_all(&invalid).unwrap();
        std::fs::write(invalid.join("versions"), "block directory creation").unwrap();
        let change = super::StoragePathSettings {
            game_directories: vec![super::GameDirectory {
                path: invalid.clone(),
                legacy_instances_directory: None,
            }],
            active_game_directory: Some(invalid),
            ..Default::default()
        };
        assert!(super::update_storage_paths_in(&defaults, change).is_err());
        assert_eq!(std::fs::read(&defaults.storage_paths_file).unwrap(), saved);
        assert_eq!(
            super::AppPaths::resolve_in(&defaults)
                .unwrap()
                .minecraft_root,
            defaults.minecraft_root
        );
    }
    #[test]
    fn selects_existing_game_root_without_nested_minecraft_and_persists_it() {
        let root = tempfile::tempdir().unwrap();
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            root.path().join("install"),
        );
        let game = root.path().join("existing").join(".minecraft");
        std::fs::create_dir_all(game.join("versions")).unwrap();
        let settings = super::StoragePathSettings {
            game_directories: vec![super::GameDirectory {
                path: game.clone(),
                legacy_instances_directory: None,
            }],
            active_game_directory: Some(game.clone()),
            ..Default::default()
        };
        let result = super::update_storage_paths_in(&defaults, settings).unwrap();
        assert_eq!(result.paths.minecraft_root, game);
        assert_eq!(
            super::AppPaths::resolve_in(&defaults)
                .unwrap()
                .minecraft_root,
            game
        );
        assert!(!game.join(".minecraft").exists());
        assert!(!defaults.minecraft_root.exists());
    }
    #[test]
    fn fresh_install_paths_are_inside_installation_directory() {
        let root = tempfile::tempdir().unwrap();
        let installation = root.path().join("install");
        let defaults = super::AppPaths::from_installation_roots(
            root.path().join("roaming"),
            root.path().join("local"),
            installation.clone(),
        );
        assert_eq!(defaults.minecraft_root, installation.join(".minecraft"));
        assert_eq!(
            defaults.instances_dir,
            installation
                .join(".minecraft")
                .join(".nacl")
                .join("instances")
        );
        assert_eq!(defaults.cache_dir, installation.join("cache"));
    }
    #[test]
    fn disabling_remembered_instance_clears_saved_selection() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let settings = super::LauncherSettings {
            remember_last_instance: false,
            selected_instance_id: Some("previous-instance".into()),
            ..Default::default()
        };
        super::save_settings(&paths, &settings).unwrap();
        let loaded = super::load_or_create_settings(&paths).unwrap();
        assert_eq!(loaded.selected_instance_id, None);
    }

    #[test]
    fn old_disabled_settings_do_not_restore_stale_selection_when_reenabled() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        std::fs::write(
            &paths.settings_file,
            r#"{"schemaVersion":1,"rememberLastInstance":false,"selectedInstanceId":"stale"}"#,
        )
        .unwrap();
        let mut settings = super::load_or_create_settings(&paths).unwrap();
        settings.remember_last_instance = true;
        super::save_settings(&paths, &settings).unwrap();
        assert_eq!(
            super::load_or_create_settings(&paths)
                .unwrap()
                .selected_instance_id,
            None
        );
    }
    #[test]
    fn instance_lock_is_scoped_to_one_record_and_released_on_drop() {
        let root = tempfile::tempdir().unwrap();
        let paths = super::AppPaths::from_roots(root.path().join("a"), root.path().join("b"));
        paths.initialize().unwrap();
        let id = "abcdef0123456789abcdef0123456789";
        let lock = super::lock_instance_record(&paths, id).unwrap();
        for same in [id.to_owned(), id.to_uppercase()] {
            assert!(matches!(
                super::lock_instance_record(&paths, &same),
                Err(super::DataError::InstanceBusy)
            ));
        }
        assert!(super::lock_instance_record(&paths, "../unexpected").is_err());
        let other = super::lock_instance_record(&paths, &"1".repeat(32)).unwrap();
        drop(lock);
        assert!(super::lock_instance_record(&paths, id).is_ok());
        drop(other);
    }

    #[test]
    fn stale_preferences_cannot_revert_or_restore_instance_selection() {
        let root = tempfile::tempdir().unwrap();
        let paths = super::AppPaths::from_roots(root.path().join("a"), root.path().join("b"));
        let current = super::LauncherSettings {
            selected_instance_id: Some("duplicate".into()),
            ..Default::default()
        };
        super::save_settings(&paths, &current).unwrap();
        let patch = |changes: serde_json::Value| changes.as_object().unwrap().clone();
        let saved = super::update_settings_in(&paths, patch(serde_json::json!({
            "selectedInstanceId": "old", "theme": "light", "defaultWindowWidth": 1600
        }))).unwrap();
        assert_eq!(saved.selected_instance_id.as_deref(), Some("duplicate"));
        assert_eq!(saved.theme, super::Theme::Light);
        let cleared = super::update_settings_in(&paths, patch(serde_json::json!({
            "rememberLastInstance": false
        }))).unwrap();
        assert!(cleared.selected_instance_id.is_none());
        let restored = super::update_settings_in(&paths, patch(serde_json::json!({
            "rememberLastInstance": true, "selectedInstanceId": "old"
        }))).unwrap();
        assert!(restored.selected_instance_id.is_none());
        assert_eq!(restored.default_window_width, 1600);
        let disk = super::load_or_create_settings(&paths).unwrap();
        assert!(disk.selected_instance_id.is_none());
    }

    #[test]
    fn competing_settings_edit_cannot_overwrite_or_repair_unreadable_settings() {
        let root = tempfile::tempdir().unwrap();
        let paths = super::AppPaths::from_roots(root.path().join("a"), root.path().join("b"));
        let mut edit = super::SettingsEdit::begin(&paths).unwrap();
        edit.settings.selected_instance_id = Some("chosen".into());
        assert!(super::update_settings_in(&paths, Default::default()).is_err());
        assert!(super::load_or_create_settings(&paths).is_err());
        assert!(!paths.settings_file.exists());
        edit.commit().unwrap();
        let saved = super::load_or_create_settings(&paths).unwrap();
        assert_eq!(saved.selected_instance_id.as_deref(), Some("chosen"));
        std::fs::write(&paths.settings_file, b"{").unwrap();
        assert!(super::update_settings_in(&paths, Default::default()).is_err());
        assert_eq!(std::fs::read(&paths.settings_file).unwrap(), b"{");
    }

    #[test]
    fn unknown_default_page_falls_back_to_home_without_replacing_other_settings() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        std::fs::write(
            &paths.settings_file,
            r#"{"schemaVersion":1,"defaultPage":"removedPage","theme":"light"}"#,
        )
        .unwrap();
        let settings = super::load_or_create_settings(&paths).unwrap();
        assert_eq!(settings.default_page, super::DefaultPage::Home);
        assert_eq!(settings.theme, super::Theme::Light);
    }

    #[test]
    fn loading_invalid_launcher_settings_reports_error_without_overwriting_file() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let fixture = r#"{"schemaVersion":1,"defaultMemoryMb":0}"#;
        std::fs::write(&paths.settings_file, fixture).unwrap();
        assert!(super::load_or_create_settings(&paths).is_err());
        assert_eq!(
            std::fs::read_to_string(&paths.settings_file).unwrap(),
            fixture
        );
    }

    #[test]
    fn loading_invalid_download_settings_reports_error_without_overwriting_file() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let fixture = r#"{"schemaVersion":1,"concurrentDownloads":0}"#;
        std::fs::write(&paths.download_settings_file, fixture).unwrap();
        assert!(super::load_or_create_download_settings(&paths).is_err());
        assert_eq!(
            std::fs::read_to_string(&paths.download_settings_file).unwrap(),
            fixture
        );
    }

    #[test]
    fn loading_rejects_unknown_schema_and_malformed_json() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            super::AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        for path in [&paths.settings_file, &paths.download_settings_file] {
            std::fs::write(path, r#"{"schemaVersion":999}"#).unwrap();
        }
        assert!(super::load_or_create_settings(&paths).is_err());
        assert!(super::load_or_create_download_settings(&paths).is_err());
        std::fs::write(&paths.settings_file, "{invalid").unwrap();
        assert!(super::load_or_create_settings(&paths).is_err());
        assert_eq!(
            std::fs::read_to_string(&paths.settings_file).unwrap(),
            "{invalid"
        );
    }
    use super::{
        load_or_create_download_settings, load_or_create_settings, save_download_settings,
        save_settings, AppPaths, DownloadSettings, LauncherSettings, StoragePathSettings, Theme,
        SETTINGS_SCHEMA_VERSION,
    };
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_roots() -> (std::path::PathBuf, AppPaths) {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "nacl-launcher-core-test-{}-{suffix}",
            std::process::id()
        ));
        let paths = AppPaths::from_roots(root.join("roaming"), root.join("local"));
        (root, paths)
    }

    #[test]
    fn initializes_clear_directory_tree() {
        let (root, paths) = temporary_roots();
        paths
            .initialize()
            .expect("directory tree should initialize");

        for directory in [
            &paths.config_dir,
            &paths.instances_dir,
            &paths.manifests_dir,
            &paths.versions_dir,
            &paths.assets_dir,
            &paths.libraries_dir,
            &paths.downloads_dir,
            &paths.runtimes_dir,
            &paths.logs_dir,
        ] {
            assert!(directory.is_dir(), "{} should exist", directory.display());
        }

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn creates_and_updates_settings_atomically() {
        let (root, paths) = temporary_roots();
        paths
            .initialize()
            .expect("directory tree should initialize");

        let default_settings =
            load_or_create_settings(&paths).expect("default settings should be created");
        assert_eq!(default_settings.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(default_settings.theme, Theme::Dark);

        let updated = LauncherSettings {
            theme: Theme::Light,
            ..default_settings
        };
        save_settings(&paths, &updated).expect("settings should be replaced");
        let reloaded = load_or_create_settings(&paths).expect("settings should reload");
        assert_eq!(reloaded, updated);

        let mut download_settings =
            load_or_create_download_settings(&paths).expect("download settings should be created");
        download_settings.concurrent_downloads = 8;
        save_download_settings(&paths, &download_settings)
            .expect("download settings should be replaced");
        assert_eq!(
            load_or_create_download_settings(&paths).expect("download settings should reload"),
            DownloadSettings {
                concurrent_downloads: 8,
                ..DownloadSettings::default()
            }
        );

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn loads_older_settings_with_new_defaults() {
        let (root, paths) = temporary_roots();
        paths
            .initialize()
            .expect("directory tree should initialize");
        fs::write(
            &paths.settings_file,
            r#"{
  "schemaVersion": 1,
  "theme": "light",
  "selectedInstanceId": null
}"#,
        )
        .expect("older settings fixture should be written");

        let settings = load_or_create_settings(&paths).expect("older settings should load");
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(settings.default_memory_mb, 4096);
        assert_eq!(settings.default_window_width, 1280);

        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }

    #[test]
    fn applies_independent_instance_and_cache_roots() {
        let (root, defaults) = temporary_roots();
        let instances = root.join("game-instances");
        let cache = root.join("shared-cache");
        let paths = defaults.with_storage_paths(&StoragePathSettings {
            instances_directory: Some(instances.clone()),
            cache_directory: Some(cache.clone()),
            ..StoragePathSettings::default()
        });
        paths.initialize().expect("custom roots should initialize");
        assert_eq!(paths.instances_dir, instances);
        assert_eq!(paths.cache_dir, cache);
        assert_eq!(paths.versions_dir, cache.join("versions"));
        assert!(paths.instances_dir.is_dir());
        assert!(paths.downloads_dir.is_dir());
        fs::remove_dir_all(root).expect("temporary tree should be removable");
    }
}
