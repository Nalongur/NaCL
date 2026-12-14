use crate::auth::{self, AuthError};
use crate::data::{load_or_create_settings, AppPaths, DataError};
use crate::instance::{
    self, DisplaySettings, InstallationState, InstanceConfig, InstanceError, JavaSelection,
    WindowMode,
};
use crate::java::{self, JavaRuntime};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;

const PROFILE_SCHEMA_VERSION: u32 = 1;
const LAUNCHER_NAME: &str = "NaCL";
const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineProfile {
    pub schema_version: u32,
    pub username: String,
    pub uuid: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchGameRequest {
    pub instance_id: String,
    #[serde(default)]
    pub account: LaunchAccountKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchAccountKind {
    Microsoft,
    #[default]
    Offline,
}

#[derive(Debug, Clone)]
struct LaunchIdentity {
    username: String,
    uuid: String,
    access_token: String,
    client_id: String,
    xuid: String,
    user_type: &'static str,
    mode_label: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub instance_id: String,
    pub process_id: u32,
    pub started_epoch_ms: u128,
    pub log_file: PathBuf,
}

pub struct LaunchedGame {
    pub result: LaunchResult,
    pub child: Child,
}

#[derive(Debug)]
pub enum LaunchError {
    Auth(AuthError),
    Data(DataError),
    Instance(InstanceError),
    MissingProfile,
    InvalidUsername,
    InstanceNotReady,
    MissingVersionMetadata(PathBuf),
    MissingClient(PathBuf),
    MissingLibrary(PathBuf),
    InvalidMetadata {
        path: PathBuf,
        source: serde_json::Error,
    },
    MissingMainClass,
    MissingArguments,
    ProfileResolution(String),
    MissingNativeClassifier(String),
    JavaUnavailable(u16),
    Java(java::JavaError),
    JavaVersionMismatch {
        expected: u16,
        actual: Option<u16>,
    },
    InvalidCustomArguments,
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    Archive {
        path: PathBuf,
        source: zip::result::ZipError,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(error) => error.fmt(formatter),
            Self::Data(error) => error.fmt(formatter),
            Self::Instance(error) => error.fmt(formatter),
            Self::MissingProfile => write!(formatter, "请先创建离线档案"),
            Self::InvalidUsername => write!(
                formatter,
                "离线用户名须为 3–16 位，只能包含英文字母、数字和下划线"
            ),
            Self::InstanceNotReady => write!(formatter, "实例尚未安装完整"),
            Self::MissingVersionMetadata(path) => {
                write!(formatter, "找不到版本元数据 {}", path.display())
            }
            Self::MissingClient(path) => write!(formatter, "找不到游戏客户端 {}", path.display()),
            Self::MissingLibrary(path) => write!(formatter, "缺少游戏依赖 {}", path.display()),
            Self::InvalidMetadata { path, source } => {
                write!(formatter, "版本元数据 {} 无效：{source}", path.display())
            }
            Self::MissingMainClass => write!(formatter, "版本元数据缺少主类"),
            Self::MissingArguments => write!(formatter, "版本元数据缺少启动参数"),
            Self::ProfileResolution(error) => write!(formatter, "无法解析版本配置：{error}"),
            Self::MissingNativeClassifier(name) => write!(formatter, "缺少原生库分类 {name}"),
            Self::JavaUnavailable(major) => {
                write!(formatter, "未找到兼容的 Java {major} 运行环境")
            }
            Self::Java(error) => error.fmt(formatter),
            Self::JavaVersionMismatch { expected, actual } => write!(
                formatter,
                "所选 Java 版本不兼容：需要 Java {expected}，当前为 {}",
                actual.map_or_else(|| "未知版本".to_string(), |value| format!("Java {value}"))
            ),
            Self::InvalidCustomArguments => write!(formatter, "自定义启动参数包含未闭合的引号"),
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
            Self::Archive { path, source } => {
                write!(formatter, "无法解压原生库 {}：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for LaunchError {}

impl From<DataError> for LaunchError {
    fn from(value: DataError) -> Self {
        Self::Data(value)
    }
}

impl From<AuthError> for LaunchError {
    fn from(value: AuthError) -> Self {
        Self::Auth(value)
    }
}

impl From<InstanceError> for LaunchError {
    fn from(value: InstanceError) -> Self {
        Self::Instance(value)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionMetadata {
    #[serde(default)]
    main_class: String,
    #[serde(rename = "type", default)]
    version_type: String,
    asset_index: AssetIndexReference,
    #[serde(default)]
    java_version: Option<JavaVersionMetadata>,
    #[serde(default)]
    libraries: Vec<Library>,
    #[serde(default)]
    arguments: Option<VersionArguments>,
    #[serde(default)]
    minecraft_arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaVersionMetadata {
    major_version: u16,
}

#[derive(Debug, Deserialize)]
struct AssetIndexReference {
    #[serde(default)]
    id: String,
}

#[derive(Debug, Deserialize)]
struct VersionArguments {
    #[serde(default)]
    game: Vec<ArgumentEntry>,
    #[serde(default)]
    jvm: Vec<ArgumentEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ArgumentEntry {
    Plain(String),
    Conditional {
        #[serde(default)]
        rules: Vec<Rule>,
        value: ArgumentValue,
    },
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ArgumentValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize)]
struct Library {
    name: String,
    downloads: LibraryDownloads,
    #[serde(default)]
    natives: HashMap<String, String>,
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Debug, Deserialize)]
struct LibraryDownloads {
    #[serde(default)]
    artifact: Option<Artifact>,
    #[serde(default)]
    classifiers: HashMap<String, Artifact>,
}

#[derive(Debug, Clone, Deserialize)]
struct Artifact {
    #[serde(default)]
    path: String,
}

#[derive(Debug, Deserialize)]
struct Rule {
    action: String,
    #[serde(default)]
    os: Option<RuleOs>,
    #[serde(default)]
    features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Deserialize)]
struct RuleOs {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arch: Option<String>,
}

pub fn load_offline_profile() -> Result<Option<OfflineProfile>, LaunchError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    load_offline_profile_in(&paths)
}

pub fn save_offline_profile(username: String) -> Result<OfflineProfile, LaunchError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    save_offline_profile_in(&paths, username)
}

pub fn launch_game(request: LaunchGameRequest) -> Result<LaunchedGame, LaunchError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    let identity = match request.account {
        LaunchAccountKind::Microsoft => {
            let online = auth::online_launch_identity()?;
            LaunchIdentity {
                username: online.username,
                uuid: online.uuid,
                access_token: online.access_token,
                client_id: online.client_id,
                xuid: online.xuid,
                user_type: "msa",
                mode_label: "Microsoft",
            }
        }
        LaunchAccountKind::Offline => {
            let profile = load_offline_profile_in(&paths)?.ok_or(LaunchError::MissingProfile)?;
            LaunchIdentity {
                username: profile.username,
                uuid: profile.uuid,
                access_token: "0".to_string(),
                client_id: String::new(),
                xuid: String::new(),
                user_type: "legacy",
                mode_label: "offline",
            }
        }
    };
    let instance = instance::list_instances_in(&paths)?
        .into_iter()
        .find(|candidate| candidate.id == request.instance_id)
        .ok_or_else(|| InstanceError::InstanceNotFound(request.instance_id.clone()))?;
    launch_game_in(&paths, instance, identity)
}

/// Optional compatibility advice; mandatory launch validation remains in launch_game.
pub fn launch_preflight(instance_id: &str) -> Result<Vec<String>, LaunchError> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    launch_preflight_in(&paths, instance_id)
}

pub fn launch_preflight_in(
    paths: &AppPaths,
    instance_id: &str,
) -> Result<Vec<String>, LaunchError> {
    if !load_or_create_settings(paths)?.compatibility_warnings {
        return Ok(Vec::new());
    }
    let instance = instance::list_instances_in(paths)?
        .into_iter()
        .find(|candidate| candidate.id == instance_id)
        .ok_or_else(|| InstanceError::InstanceNotFound(instance_id.to_owned()))?;
    let metadata = inspect_launch_plan(paths, &instance)?.metadata;
    let required = metadata
        .java_version
        .as_ref()
        .map_or(8, |java| java.major_version);
    let runtime = select_java(paths, &instance, required)?;
    let mut warnings = Vec::new();
    if cfg!(target_pointer_width = "64")
        && runtime.architecture.as_deref().is_some_and(|arch| {
            matches!(
                arch.to_ascii_lowercase().as_str(),
                "x86" | "i386" | "i486" | "i586" | "i686" | "x32"
            )
        })
    {
        warnings
            .push("当前使用 32 位 Java，可能无法分配所需内存；建议改用 64 位 Java。".to_owned());
    }
    Ok(warnings)
}

fn load_offline_profile_in(paths: &AppPaths) -> Result<Option<OfflineProfile>, LaunchError> {
    let path = profile_path(paths);
    if !path.is_file() {
        return Ok(None);
    }
    let contents =
        fs::read_to_string(&path).map_err(|source| io_error("读取离线档案", &path, source))?;
    let profile = serde_json::from_str::<OfflineProfile>(&contents).map_err(|source| {
        LaunchError::InvalidMetadata {
            path: path.clone(),
            source,
        }
    })?;
    if profile.schema_version != PROFILE_SCHEMA_VERSION || !valid_username(&profile.username) {
        return Err(LaunchError::InvalidUsername);
    }
    Ok(Some(profile))
}

fn save_offline_profile_in(
    paths: &AppPaths,
    username: String,
) -> Result<OfflineProfile, LaunchError> {
    let username = username.trim().to_string();
    if !valid_username(&username) {
        return Err(LaunchError::InvalidUsername);
    }
    let profile = OfflineProfile {
        schema_version: PROFILE_SCHEMA_VERSION,
        uuid: offline_uuid(&username),
        username,
    };
    let path = profile_path(paths);
    let bytes =
        serde_json::to_vec_pretty(&profile).map_err(|source| LaunchError::InvalidMetadata {
            path: path.clone(),
            source,
        })?;
    let mut temporary = NamedTempFile::new_in(&paths.config_dir)
        .map_err(|source| io_error("创建离线档案临时文件", &paths.config_dir, source))?;
    temporary
        .write_all(&bytes)
        .and_then(|_| temporary.write_all(b"\n"))
        .and_then(|_| temporary.as_file().sync_all())
        .map_err(|source| io_error("写入离线档案", temporary.path(), source))?;
    temporary
        .persist(&path)
        .map_err(|error| io_error("保存离线档案", &path, error.error))?;
    Ok(profile)
}

fn profile_path(paths: &AppPaths) -> PathBuf {
    paths.config_dir.join("offline-profile.json")
}

fn valid_username(value: &str) -> bool {
    (3..=16).contains(&value.len())
        && value
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || character == b'_')
}

fn offline_uuid(username: &str) -> String {
    let digest = md5::compute(format!("OfflinePlayer:{username}").as_bytes());
    let mut bytes = digest.0;
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes.iter().map(|value| format!("{value:02x}")).collect()
}

/// Validates the selected profile and applicable local dependencies without starting Java.
/// This is not evidence that the game or native libraries will run successfully.
pub struct LaunchPlan {
    pub game_directory: PathBuf,
    pub client_path: PathBuf,
    pub classpath: Vec<PathBuf>,
    metadata: VersionMetadata,
}

/// Converts a validated Windows DOS/UNC path for Java without changing filesystem checks.
pub fn java_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
        let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        let is_unc = wide.len() >= unc.len()
            && wide
                .iter()
                .zip(&unc)
                .all(|(&a, &b)| a == b || ((97..=122).contains(&a) && a - 32 == b));
        let result = if is_unc {
            [vec![b'\\' as u16, b'\\' as u16], wide[unc.len()..].to_vec()].concat()
        } else if wide.starts_with(&prefix)
            && wide.len() >= 7
            && ((wide[4] >= b'A' as u16 && wide[4] <= b'Z' as u16)
                || (wide[4] >= b'a' as u16 && wide[4] <= b'z' as u16))
            && wide[5] == b':' as u16
            && wide[6] == b'\\' as u16
        {
            wide[4..].to_vec()
        } else {
            wide
        };
        PathBuf::from(std::ffi::OsString::from_wide(&result))
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Formats already-validated paths for the Java class loader without changing filesystem checks.
pub fn java_classpath(paths: &[PathBuf]) -> Result<std::ffi::OsString, std::env::JoinPathsError> {
    std::env::join_paths(paths.iter().map(|path| java_path(path)))
}

pub fn inspect_launch_plan(
    paths: &AppPaths,
    instance: &InstanceConfig,
) -> Result<LaunchPlan, LaunchError> {
    if instance.installation.state != InstallationState::Ready {
        return Err(LaunchError::InstanceNotReady);
    }
    // Instance validation also enforces the managed/external source rules.
    let expected_game_directory = instance.game_path(paths)?;
    let resolved = crate::game_directory::resolve_profile(
        &paths.minecraft_root,
        instance.version_name()?,
        instance.game_directory_mode,
    )
    .map_err(LaunchError::ProfileResolution)?;
    let expected = expected_game_directory
        .canonicalize()
        .map_err(|source| io_error("读取游戏目录", &expected_game_directory, source))?;
    if expected != resolved.game_directory {
        return Err(LaunchError::ProfileResolution(
            "实例工作目录与版本配置不一致".into(),
        ));
    }
    let metadata_path = instance
        .version_path(paths)?
        .join(format!("{}.json", instance.version_name()?));
    let metadata: VersionMetadata =
        serde_json::from_value(resolved.metadata).map_err(|source| {
            LaunchError::InvalidMetadata {
                path: metadata_path,
                source,
            }
        })?;
    if metadata.main_class.is_empty() {
        return Err(LaunchError::MissingMainClass);
    }
    let index_id = &metadata.asset_index.id;
    if index_id.is_empty()
        || index_id == "."
        || index_id == ".."
        || index_id
            .chars()
            .any(|c| c.is_control() || "<>:\\/\"|?*".contains(c))
    {
        return Err(LaunchError::ProfileResolution("资源索引名称不安全".into()));
    }
    let index = paths
        .assets_dir
        .join("indexes")
        .join(format!("{index_id}.json"));
    let safe_index = paths
        .assets_dir
        .canonicalize()
        .ok()
        .zip(index.canonicalize().ok())
        .zip(paths.minecraft_root.canonicalize().ok())
        .is_some_and(|((assets, path), game_root)| {
            assets.starts_with(game_root) && path.starts_with(assets) && path.is_file()
        });
    if !safe_index {
        return Err(LaunchError::ProfileResolution(format!(
            "缺少或无法安全读取资源索引 {}",
            index.display()
        )));
    }
    let mut classpath = Vec::new();
    for library in &metadata.libraries {
        if !rules_allow(&library.rules, true)
            || (is_native_artifact(&library.name)
                && !native_artifact_for_current_arch(&library.name))
        {
            continue;
        }
        if let Some(artifact) = &library.downloads.artifact {
            classpath.push(checked_library_path(paths, &artifact.path)?);
        }
        if let Some(classifier) = library.natives.get("windows") {
            let classifier = classifier.replace("${arch}", windows_arch());
            let artifact = library
                .downloads
                .classifiers
                .get(&classifier)
                .ok_or_else(|| LaunchError::MissingNativeClassifier(classifier.clone()))?;
            checked_library_path(paths, &artifact.path)?;
        }
    }
    classpath.push(resolved.client_path.clone());
    Ok(LaunchPlan {
        game_directory: resolved.game_directory,
        client_path: resolved.client_path,
        classpath,
        metadata,
    })
}
fn launch_game_in(
    paths: &AppPaths,
    instance: InstanceConfig,
    identity: LaunchIdentity,
) -> Result<LaunchedGame, LaunchError> {
    if instance.installation.state != InstallationState::Ready {
        return Err(LaunchError::InstanceNotReady);
    }
    let plan = inspect_launch_plan(paths, &instance)?;
    let game_directory = plan.game_directory;
    let metadata_id = instance.version_name()?;
    let metadata = plan.metadata;
    let required_java = metadata
        .java_version
        .as_ref()
        .map_or(8, |java| java.major_version);
    let java = select_java(paths, &instance, required_java)?;
    let instance_root = paths.instances_dir.join(&instance.id);
    let natives_directory = instance_root.join(".nacl").join("natives");
    prepare_natives(paths, &metadata.libraries, &natives_directory)?;
    let classpath = plan.classpath;
    let classpath_value = java_classpath(&classpath)
        .map_err(|source| {
            io_error(
                "生成 classpath",
                &paths.libraries_dir,
                io::Error::other(source),
            )
        })?
        .to_string_lossy()
        .into_owned();

    let replacements = HashMap::from([
        ("${auth_player_name}", identity.username.clone()),
        ("${version_name}", metadata_id.to_owned()),
        (
            "${game_directory}",
            java_path(&game_directory).to_string_lossy().into_owned(),
        ),
        (
            "${assets_root}",
            java_path(&paths.assets_dir).to_string_lossy().into_owned(),
        ),
        ("${assets_index_name}", metadata.asset_index.id.clone()),
        ("${auth_uuid}", identity.uuid.clone()),
        ("${auth_access_token}", identity.access_token.clone()),
        ("${clientid}", identity.client_id.clone()),
        ("${auth_xuid}", identity.xuid.clone()),
        ("${user_properties}", "{}".to_string()),
        ("${user_type}", identity.user_type.to_string()),
        (
            "${version_type}",
            if metadata.version_type.is_empty() {
                "release".to_string()
            } else {
                metadata.version_type.clone()
            },
        ),
        (
            "${natives_directory}",
            java_path(&natives_directory).to_string_lossy().into_owned(),
        ),
        ("${launcher_name}", LAUNCHER_NAME.to_string()),
        ("${launcher_version}", LAUNCHER_VERSION.to_string()),
        ("${classpath}", classpath_value.clone()),
        (
            "${classpath_separator}",
            if cfg!(windows) { ";" } else { ":" }.to_string(),
        ),
        (
            "${library_directory}",
            java_path(&paths.libraries_dir)
                .to_string_lossy()
                .into_owned(),
        ),
        ("${resolution_width}", instance.display.width.to_string()),
        ("${resolution_height}", instance.display.height.to_string()),
    ]);

    let mut jvm_arguments = vec![
        format!("-Xms{}M", instance.memory.minimum_mb),
        format!("-Xmx{}M", instance.memory.maximum_mb),
        "-Dfile.encoding=UTF-8".to_string(),
    ];
    let mut game_arguments = Vec::new();
    if let Some(arguments) = &metadata.arguments {
        jvm_arguments.extend(expand_arguments(&arguments.jvm, &replacements, true));
        game_arguments.extend(expand_arguments(&arguments.game, &replacements, true));
        if let Some(arguments) = &metadata.minecraft_arguments {
            game_arguments.extend(
                split_custom_arguments(arguments)?
                    .into_iter()
                    .map(|value| replace_placeholders(&value, &replacements)),
            );
        }
        if !jvm_arguments
            .iter()
            .any(|argument| argument == "${classpath}" || argument == &classpath_value)
        {
            jvm_arguments.extend(
                [
                    "-Djava.library.path=${natives_directory}",
                    "-cp",
                    "${classpath}",
                ]
                .map(|value| replace_placeholders(value, &replacements)),
            );
        }
    } else if let Some(arguments) = &metadata.minecraft_arguments {
        game_arguments.extend(
            split_custom_arguments(arguments)?
                .into_iter()
                .map(|value| replace_placeholders(&value, &replacements)),
        );
        jvm_arguments.extend(
            [
                "-Djava.library.path=${natives_directory}",
                "-cp",
                "${classpath}",
            ]
            .map(|value| replace_placeholders(value, &replacements)),
        );
    } else {
        return Err(LaunchError::MissingArguments);
    }
    jvm_arguments.extend(split_custom_arguments(&instance.advanced.jvm_arguments)?);
    game_arguments.extend(split_custom_arguments(&instance.advanced.game_arguments)?);
    apply_display_arguments(&mut game_arguments, instance.display);

    let started_epoch_ms = now_epoch_ms();
    let log_file = paths
        .logs_dir
        .join(format!("game-{}-{started_epoch_ms}.log", instance.id));
    let mut log = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&log_file)
        .map_err(|source| io_error("创建游戏日志", &log_file, source))?;
    let java_executable = launch_java_executable(&java.path);
    writeln!(
        log,
        "NaCL {} launch: instance={} version={} player={} java={}",
        identity.mode_label,
        instance.id,
        instance.game_version,
        identity.username,
        java_executable.display()
    )
    .map_err(|source| io_error("写入游戏日志", &log_file, source))?;
    crate::logs::record_launch_details(
        paths,
        &mut log,
        instance.advanced.debug_logging,
        crate::logs::LaunchDebugSummary {
            java_major: java.major_version,
            custom_java: matches!(instance.java, JavaSelection::Custom { .. }),
            jvm_argument_count: jvm_arguments.len(),
            game_argument_count: game_arguments.len(),
        },
    )
    .map_err(|source| io_error("写入游戏调试日志", &log_file, source))?;
    let stderr = log
        .try_clone()
        .map_err(|source| io_error("打开游戏错误日志", &log_file, source))?;

    let mut command = Command::new(&java_executable);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .args(&jvm_arguments)
        .arg(&metadata.main_class)
        .args(&game_arguments)
        .current_dir(&game_directory)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr));
    let child = command
        .spawn()
        .map_err(|source| io_error("启动 Java 进程", &java_executable, source))?;
    #[cfg(windows)]
    if instance.display.mode == WindowMode::Maximized {
        maximize_game_window(child.id());
    }
    let result = LaunchResult {
        instance_id: instance.id,
        process_id: child.id(),
        started_epoch_ms,
        log_file,
    };
    Ok(LaunchedGame { result, child })
}

#[cfg(windows)]
fn maximize_game_window(process_id: u32) {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, ShowWindowAsync, SW_MAXIMIZE,
    };

    unsafe extern "system" fn find_window(
        window: windows_sys::Win32::Foundation::HWND,
        param: isize,
    ) -> i32 {
        let search = &mut *(param as *mut (u32, windows_sys::Win32::Foundation::HWND));
        let mut owner = 0;
        GetWindowThreadProcessId(window, &mut owner);
        if owner == search.0 && IsWindowVisible(window) != 0 {
            search.1 = window;
            return 0;
        }
        1
    }

    // Open before returning: the caller still holds the child handle, so this PID cannot be reused.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, process_id) };
    if handle.is_null() {
        return;
    }
    let handle_value = handle as usize;
    std::thread::spawn(move || {
        let handle = handle_value as windows_sys::Win32::Foundation::HANDLE;
        for _ in 0..60 {
            if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT {
                break;
            }
            let mut search: (u32, windows_sys::Win32::Foundation::HWND) =
                (process_id, std::ptr::null_mut());
            unsafe {
                EnumWindows(Some(find_window), &mut search as *mut _ as isize);
            }
            if !search.1.is_null() {
                unsafe {
                    ShowWindowAsync(search.1, SW_MAXIMIZE);
                }
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        unsafe {
            CloseHandle(handle);
        }
    });
}

/// Complete display options omitted by version metadata while respecting explicit arguments.
pub fn apply_display_arguments(arguments: &mut Vec<String>, display: DisplaySettings) {
    for (name, value) in [("--width", display.width), ("--height", display.height)] {
        if !arguments
            .iter()
            .any(|argument| argument == name || argument.starts_with(&format!("{name}=")))
        {
            arguments.push(name.to_owned());
            arguments.push(value.to_string());
        }
    }
    if display.mode == WindowMode::Fullscreen
        && !arguments.iter().any(|argument| argument == "--fullscreen")
    {
        arguments.push("--fullscreen".to_owned());
    }
}

fn launch_java_executable(java_path: &str) -> PathBuf {
    let configured = PathBuf::from(java_path);
    #[cfg(target_os = "windows")]
    {
        let javaw = configured.with_file_name("javaw.exe");
        if javaw.is_file() {
            return javaw;
        }
    }
    configured
}

fn select_java(
    paths: &AppPaths,
    instance: &InstanceConfig,
    required_major: u16,
) -> Result<JavaRuntime, LaunchError> {
    match &instance.java {
        JavaSelection::Custom { path } => {
            let runtime =
                java::inspect_java_runtime(path).map_err(|_| LaunchError::JavaVersionMismatch {
                    expected: required_major,
                    actual: None,
                })?;
            if runtime.major_version != Some(required_major) {
                return Err(LaunchError::JavaVersionMismatch {
                    expected: required_major,
                    actual: runtime.major_version,
                });
            }
            Ok(runtime)
        }
        JavaSelection::Auto => {
            let settings = load_or_create_settings(paths)?;
            java::runtimes_for_automatic_use(paths, &settings)
                .map_err(LaunchError::Java)?
                .into_iter()
                .find(|runtime| runtime.major_version == Some(required_major))
                .ok_or(LaunchError::JavaUnavailable(required_major))
        }
    }
}

fn checked_library_path(paths: &AppPaths, relative: &str) -> Result<PathBuf, LaunchError> {
    let relative = Path::new(relative);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(LaunchError::MissingLibrary(
            paths.libraries_dir.join(relative),
        ));
    }
    let path = paths.libraries_dir.join(relative);
    let root = paths
        .libraries_dir
        .canonicalize()
        .map_err(|_| LaunchError::MissingLibrary(path.clone()))?;
    let canonical = path
        .canonicalize()
        .map_err(|_| LaunchError::MissingLibrary(path.clone()))?;
    let game_root = paths
        .minecraft_root
        .canonicalize()
        .map_err(|_| LaunchError::MissingLibrary(path.clone()))?;
    if !root.starts_with(game_root) || !canonical.starts_with(&root) || !canonical.is_file() {
        return Err(LaunchError::MissingLibrary(path));
    }
    Ok(path)
}

fn prepare_natives(
    paths: &AppPaths,
    libraries: &[Library],
    destination: &Path,
) -> Result<(), LaunchError> {
    if destination.is_dir() {
        fs::remove_dir_all(destination)
            .map_err(|source| io_error("清理旧原生库", destination, source))?;
    }
    fs::create_dir_all(destination)
        .map_err(|source| io_error("创建原生库目录", destination, source))?;

    for library in libraries {
        if !rules_allow(&library.rules, true) {
            continue;
        }
        let mut native_artifacts: Vec<(&Artifact, NativeGroup)> = Vec::new();
        if native_artifact_for_current_arch(&library.name) {
            if let Some(artifact) = &library.downloads.artifact {
                native_artifacts.push((artifact, native_group(&library.name)));
            }
        }
        if let Some(classifier) = library.natives.get("windows") {
            let classifier = classifier.replace("${arch}", windows_arch());
            if let Some(artifact) = library.downloads.classifiers.get(&classifier) {
                native_artifacts.push((artifact, NativeGroup::Root));
            }
        }
        for (artifact, group) in native_artifacts {
            let archive_path = checked_library_path(paths, &artifact.path)?;
            extract_native_archive(&archive_path, destination, group)?;
        }
    }
    for group in ["java", "jna", "lwjgl", "netty"] {
        fs::create_dir_all(destination.join(group))
            .map_err(|source| io_error("创建原生库分组目录", destination, source))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum NativeGroup {
    Root,
    Java,
    Lwjgl,
}

fn native_group(library_name: &str) -> NativeGroup {
    if library_name.starts_with("org.lwjgl:") {
        NativeGroup::Lwjgl
    } else {
        NativeGroup::Java
    }
}

fn extract_native_archive(
    archive_path: &Path,
    destination: &Path,
    group: NativeGroup,
) -> Result<(), LaunchError> {
    let file =
        File::open(archive_path).map_err(|source| io_error("读取原生库", archive_path, source))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|source| LaunchError::Archive {
        path: archive_path.to_path_buf(),
        source,
    })?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|source| LaunchError::Archive {
                path: archive_path.to_path_buf(),
                source,
            })?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            continue;
        };
        let Some(file_name) = enclosed.file_name() else {
            continue;
        };
        let name = file_name.to_string_lossy();
        if !name.to_ascii_lowercase().ends_with(".dll") {
            continue;
        }
        let group_directory = match group {
            NativeGroup::Root => destination.to_path_buf(),
            NativeGroup::Java => destination.join("java"),
            NativeGroup::Lwjgl => destination.join("lwjgl"),
        };
        fs::create_dir_all(&group_directory)
            .map_err(|source| io_error("创建原生库分组目录", &group_directory, source))?;
        let output = group_directory.join(file_name);
        let mut output_file =
            File::create(&output).map_err(|source| io_error("创建原生库文件", &output, source))?;
        io::copy(&mut entry, &mut output_file)
            .map_err(|source| io_error("解压原生库文件", &output, source))?;
        if !matches!(group, NativeGroup::Root) {
            let root_output = destination.join(file_name);
            fs::copy(&output, &root_output)
                .map_err(|source| io_error("复制原生库兼容文件", &root_output, source))?;
        }
    }
    Ok(())
}

fn native_artifact_for_current_arch(name: &str) -> bool {
    let Some(classifier) = name.rsplit(':').next() else {
        return false;
    };
    match std::env::consts::ARCH {
        "x86" => classifier == "natives-windows-x86",
        "aarch64" => classifier == "natives-windows-arm64",
        _ => classifier == "natives-windows" || classifier == "natives-windows-x86_64",
    }
}

fn is_native_artifact(name: &str) -> bool {
    name.rsplit(':')
        .next()
        .is_some_and(|classifier| classifier.starts_with("natives-"))
}

fn rules_allow(rules: &[Rule], custom_resolution: bool) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        let os_matches = rule.os.as_ref().is_none_or(|os| {
            os.name.as_deref().is_none_or(|name| name == "windows")
                && os.arch.as_deref().is_none_or(arch_matches)
        });
        let features_match = rule.features.as_ref().is_none_or(|features| {
            features.iter().all(|(name, expected)| {
                let actual = name == "has_custom_resolution" && custom_resolution;
                actual == *expected
            })
        });
        if os_matches && features_match {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

fn arch_matches(value: &str) -> bool {
    match std::env::consts::ARCH {
        "x86_64" => matches!(value, "x86_64" | "amd64" | "64"),
        "aarch64" => matches!(value, "aarch64" | "arm64"),
        "x86" => matches!(value, "x86" | "i386" | "32"),
        other => value == other,
    }
}

fn windows_arch() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    }
}

fn expand_arguments(
    entries: &[ArgumentEntry],
    replacements: &HashMap<&str, String>,
    custom_resolution: bool,
) -> Vec<String> {
    let mut result = Vec::new();
    for entry in entries {
        match entry {
            ArgumentEntry::Plain(value) => {
                result.push(replace_placeholders(value, replacements));
            }
            ArgumentEntry::Conditional { rules, value }
                if rules_allow(rules, custom_resolution) =>
            {
                match value {
                    ArgumentValue::One(value) => {
                        result.push(replace_placeholders(value, replacements))
                    }
                    ArgumentValue::Many(values) => result.extend(
                        values
                            .iter()
                            .map(|value| replace_placeholders(value, replacements)),
                    ),
                }
            }
            ArgumentEntry::Conditional { .. } => {}
        }
    }
    result
}

fn replace_placeholders(value: &str, replacements: &HashMap<&str, String>) -> String {
    replacements
        .iter()
        .fold(value.to_string(), |current, (from, to)| {
            current.replace(from, to)
        })
}

fn split_custom_arguments(value: &str) -> Result<Vec<String>, LaunchError> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        if character == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if character == '"' || character == '\'' {
            if quote == Some(character) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(character);
            } else {
                current.push(character);
            }
            continue;
        }
        if character.is_whitespace() && quote.is_none() {
            if !current.is_empty() {
                result.push(std::mem::take(&mut current));
            }
        } else {
            current.push(character);
        }
    }
    if quote.is_some() || escaped {
        return Err(LaunchError::InvalidCustomArguments);
    }
    if !current.is_empty() {
        result.push(current);
    }
    Ok(result)
}

fn now_epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis())
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> LaunchError {
    LaunchError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn java_path_normalizes_native_and_assets_paths_without_modifying_unc() {
        assert_eq!(
            super::java_path(std::path::Path::new(r"\\?\P:\game\.nacl\natives")),
            std::path::PathBuf::from(r"P:\game\.nacl\natives")
        );
        assert_eq!(
            super::java_path(std::path::Path::new(r"\\?\UNC\server\share\assets")),
            std::path::PathBuf::from(r"\\server\share\assets")
        );
    }
    #[cfg(windows)]
    #[test]
    fn java_classpath_uses_standard_dos_and_unc_paths() {
        let paths = vec![
            std::path::PathBuf::from(r"\\?\C:\Games\Minecraft Test\client.jar"),
            std::path::PathBuf::from(r"\\?\UNC\server\share\library.jar"),
            std::path::PathBuf::from(r"C:\normal\library.jar"),
        ];
        let classpath = super::java_classpath(&paths).unwrap();
        let actual: Vec<_> = std::env::split_paths(&classpath).collect();
        assert_eq!(
            actual,
            vec![
                std::path::PathBuf::from(r"C:\Games\Minecraft Test\client.jar"),
                std::path::PathBuf::from(r"\\server\share\library.jar"),
                std::path::PathBuf::from(r"C:\normal\library.jar"),
            ]
        );
    }
    #[test]
    fn launch_plan_skips_libraries_disallowed_for_windows() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        let mut instance = crate::instance::create_instance_in(
            &paths,
            crate::instance::CreateInstanceRequest {
                name: "flat".into(),
                game_version: "1.20.1".into(),
            },
        )
        .unwrap();
        instance.installation.state = crate::instance::InstallationState::Ready;
        let name = instance.version_name().unwrap();
        let version = paths.minecraft_root.join("versions").join(name);
        let metadata = serde_json::json!({"id":name,"mainClass":"Main","assetIndex":{"id":"x"},"arguments":{"game":[]},"libraries":[{"name":"org.example:linux-only:1","rules":[{"action":"allow","os":{"name":"linux"}}],"downloads":{"artifact":{"path":"missing.jar"}}}]});
        std::fs::write(
            version.join(format!("{name}.json")),
            serde_json::to_vec(&metadata).unwrap(),
        )
        .unwrap();
        std::fs::write(version.join(format!("{name}.jar")), b"test").unwrap();
        let index = paths.assets_dir.join("indexes/x.json");
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(index, "{}").unwrap();
        assert_eq!(
            super::inspect_launch_plan(&paths, &instance)
                .unwrap()
                .classpath
                .len(),
            1
        );
    }
    #[test]
    fn managed_flat_profile_plans_in_version_directory_and_reports_missing_index() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        let mut instance = crate::instance::create_instance_in(
            &paths,
            crate::instance::CreateInstanceRequest {
                name: "flat".into(),
                game_version: "1.20.1".into(),
            },
        )
        .unwrap();
        instance.installation.state = crate::instance::InstallationState::Ready;
        let name = instance.version_name().unwrap();
        let version = paths.minecraft_root.join("versions").join(name);
        std::fs::write(version.join(format!("{name}.json")), format!(r#"{{"id":"{name}","mainClass":"Main","assetIndex":{{"id":"x"}},"arguments":{{"game":[]}},"libraries":[]}}"#)).unwrap();
        std::fs::write(version.join(format!("{name}.jar")), b"test").unwrap();
        assert!(matches!(
            super::inspect_launch_plan(&paths, &instance),
            Err(super::LaunchError::ProfileResolution(_))
        ));
        let index = paths.assets_dir.join("indexes/x.json");
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(index, "{}").unwrap();
        let plan = super::inspect_launch_plan(&paths, &instance).unwrap();
        assert_eq!(plan.game_directory, version.canonicalize().unwrap());
        assert_eq!(
            plan.classpath,
            vec![version.join(format!("{name}.jar")).canonicalize().unwrap()]
        );
    }
    #[test]
    fn launch_plan_resolves_inherited_client_and_root_working_directory() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        let mut instance = crate::instance::create_instance_in(
            &paths,
            crate::instance::CreateInstanceRequest {
                name: "child".into(),
                game_version: "1.20.1".into(),
            },
        )
        .unwrap();
        instance.installation.state = crate::instance::InstallationState::Ready;
        instance.source = crate::instance::InstanceSource::External;
        instance.game_directory_mode = crate::game_directory::GameDirectoryChoice::Root;
        let name = instance.version_name().unwrap();
        let index = paths.assets_dir.join("indexes/x.json");
        std::fs::create_dir_all(index.parent().unwrap()).unwrap();
        std::fs::write(&index, "{}").unwrap();
        let parent = paths.minecraft_root.join("versions/base");
        std::fs::create_dir_all(&parent).unwrap();
        std::fs::write(parent.join("base.json"), r#"{"id":"base","mainClass":"Main","assetIndex":{"id":"x"},"arguments":{"game":[]},"libraries":[{"name":"org.test:demo:1","downloads":{"artifact":{"path":"org/test/demo/1/demo-1.jar"}}}]}"#).unwrap();
        std::fs::write(parent.join("base.jar"), b"test").unwrap();
        let library = paths.libraries_dir.join("org/test/demo/1/demo-1.jar");
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"test").unwrap();
        let child = paths.minecraft_root.join("versions").join(name);
        std::fs::write(
            child.join(format!("{name}.json")),
            format!(r#"{{"id":"{name}","inheritsFrom":"base"}}"#),
        )
        .unwrap();
        let plan = super::inspect_launch_plan(&paths, &instance).unwrap();
        assert_eq!(
            plan.game_directory,
            paths.minecraft_root.canonicalize().unwrap()
        );
        assert_eq!(
            plan.client_path,
            parent.join("base.jar").canonicalize().unwrap()
        );
        assert!(plan.classpath.contains(&library));
        std::fs::remove_file(&library).unwrap();
        assert!(matches!(
            super::inspect_launch_plan(&paths, &instance),
            Err(super::LaunchError::MissingLibrary(_))
        ));
    }
    #[test]
    fn disabled_compatibility_preflight_does_not_inspect_instance() {
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        let settings = crate::data::LauncherSettings {
            compatibility_warnings: false,
            ..Default::default()
        };
        crate::data::save_settings(&paths, &settings).unwrap();
        assert!(super::launch_preflight_in(&paths, "missing")
            .unwrap()
            .is_empty());
    }
    #[test]
    fn display_arguments_supply_missing_resolution_without_duplicates() {
        let display = crate::instance::DisplaySettings {
            width: 1024,
            height: 768,
            ..Default::default()
        };
        let mut arguments = vec!["--width".to_string(), "1024".to_string()];
        super::apply_display_arguments(&mut arguments, display);
        assert_eq!(arguments, ["--width", "1024", "--height", "768"]);
    }
    use super::{
        native_artifact_for_current_arch, offline_uuid, split_custom_arguments, valid_username,
    };

    #[test]
    fn validates_offline_usernames() {
        assert!(valid_username("Steve_01"));
        assert!(!valid_username("ab"));
        assert!(!valid_username("名字"));
        assert!(!valid_username("has space"));
    }

    #[test]
    fn builds_java_compatible_offline_uuid() {
        assert_eq!(offline_uuid("Steve"), "5627dd98e6be3c21b8a8e92344183641");
    }

    #[test]
    fn splits_quoted_custom_arguments() {
        assert_eq!(
            split_custom_arguments(r#"-Dname="Na Craft" --demo"#).unwrap(),
            vec!["-Dname=Na Craft", "--demo"]
        );
        assert!(split_custom_arguments(r#""unfinished"#).is_err());
    }

    #[test]
    fn selects_only_host_native_classifier() {
        if cfg!(target_arch = "x86_64") {
            assert!(native_artifact_for_current_arch(
                "org.lwjgl:lwjgl:3.4.1:natives-windows"
            ));
            assert!(!native_artifact_for_current_arch(
                "org.lwjgl:lwjgl:3.4.1:natives-windows-x86"
            ));
        }
    }
}
