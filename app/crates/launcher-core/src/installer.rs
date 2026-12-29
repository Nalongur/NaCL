use crate::data::{
    load_or_create_download_settings, load_or_create_settings, AppPaths, DataError,
    DownloadSettings,
};
use crate::downloader::{
    self, DownloadBatch, DownloadEngine, DownloadOptions, DownloadRequest, TransferUpdate,
};
use crate::instance::{
    self, CreateInstanceRequest, GameLoader, InstallationState, InstanceConfig, InstanceError,
    LoaderConfig,
};
use crate::java::{self, JavaError};
use crate::loaders::{self, LoaderError};
use crate::platform::{library_allowed, windows_arch, Rule};
use crate::versions::{self, VersionError};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;

pub use crate::downloader::DownloadControl as InstallControl;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallInstanceRequest {
    pub name: String,
    pub version_id: String,
    #[serde(default)]
    pub loader: Option<GameLoader>,
    #[serde(default)]
    pub loader_version: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub stage: InstallStage,
    pub completed_files: usize,
    pub total_files: usize,
    pub current_file: String,
    pub downloaded_bytes: u64,
    pub download_speed_bytes_per_second: u64,
    pub download_engine: DownloadEngine,
    pub active_connections: u8,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallStage {
    Metadata,
    Loader,
    Libraries,
    Assets,
    Finalizing,
    Complete,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionMetadata {
    downloads: VersionDownloads,
    libraries: Vec<Library>,
    asset_index: DownloadArtifact,
    java_version: Option<JavaVersionMetadata>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaVersionMetadata {
    major_version: u16,
}

#[derive(Debug, Deserialize)]
struct VersionDownloads {
    client: DownloadArtifact,
}

#[derive(Debug, Clone, Deserialize)]
struct DownloadArtifact {
    #[serde(default)]
    path: String,
    url: String,
    #[serde(default)]
    sha1: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    id: String,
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
    artifact: Option<DownloadArtifact>,
    #[serde(default)]
    classifiers: HashMap<String, DownloadArtifact>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AssetIndex {
    pub(crate) objects: HashMap<String, AssetObject>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct AssetObject {
    pub(crate) hash: String,
    pub(crate) size: u64,
}

impl AssetIndex {
    pub(crate) fn parse(contents: &[u8]) -> serde_json::Result<Self> {
        let index: Self = serde_json::from_slice(contents)?;
        if index.objects.values().any(|object| !valid_sha1(&object.hash)) {
            return Err(serde::de::Error::custom("资源对象缺少有效的 SHA-1"));
        }
        Ok(index)
    }
}

fn valid_sha1(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Clone)]
struct DownloadSpec {
    label: String,
    url: String,
    sha1: String,
    size: u64,
    destination: PathBuf,
}

pub(crate) const EMPTY_TRANSFER: TransferUpdate = TransferUpdate {
    downloaded_bytes: 0,
    speed_bytes_per_second: 0,
    engine: DownloadEngine::Cache,
    active_connections: 0,
};

pub(crate) const STARTING_TRANSFER: TransferUpdate = TransferUpdate {
    engine: DownloadEngine::Streaming,
    ..EMPTY_TRANSFER
};

pub(crate) fn transfer_reporter<'a>(
    progress: &'a (impl Fn(InstallProgress) + Sync),
    stage: InstallStage,
    label: &'a str,
    completed_files: usize,
    total_files: usize,
    previous_bytes: u64,
) -> impl Fn(TransferUpdate) + Sync + 'a {
    move |update| {
        progress(InstallProgress {
            stage,
            completed_files,
            total_files,
            current_file: label.to_owned(),
            downloaded_bytes: previous_bytes + update.downloaded_bytes,
            download_speed_bytes_per_second: update.speed_bytes_per_second,
            download_engine: update.engine,
            active_connections: update.active_connections,
        });
    }
}

#[derive(Debug)]
pub enum InstallError {
    Data(DataError),
    Version(VersionError),
    Instance(InstanceError),
    Java(JavaError),
    Loader(LoaderError),
    VersionNotFound(String),
    Network(reqwest::Error),
    HttpStatus {
        url: String,
        status: reqwest::StatusCode,
    },
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InvalidJson {
        path: PathBuf,
        source: serde_json::Error,
    },
    InvalidDownloadPath(String),
    ChecksumMismatch(String),
    Download(String),
    JavaRequired(u16),
    ThreadPool(String),
    Cancelled,
}

impl fmt::Display for InstallError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(error) => error.fmt(formatter),
            Self::Version(error) => error.fmt(formatter),
            Self::Instance(error) => error.fmt(formatter),
            Self::Java(error) => error.fmt(formatter),
            Self::Loader(error) => error.fmt(formatter),
            Self::VersionNotFound(version) => write!(formatter, "官方清单中找不到版本 {version}"),
            Self::Network(error) => write!(formatter, "下载失败：{error}"),
            Self::HttpStatus { url, status } => {
                write!(formatter, "下载 {url} 时返回 HTTP {status}")
            }
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
            Self::InvalidJson { path, source } => {
                write!(formatter, "安装元数据 {} 无效：{source}", path.display())
            }
            Self::InvalidDownloadPath(path) => write!(formatter, "下载路径不安全：{path}"),
            Self::ChecksumMismatch(file) => write!(formatter, "文件校验失败：{file}"),
            Self::Download(message) => write!(formatter, "下载失败：{message}"),
            Self::JavaRequired(major) => write!(
                formatter,
                "此版本需要 Java {major}。请在设置的 Java 运行环境中下载，或启用运行环境自动管理"
            ),
            Self::ThreadPool(error) => write!(formatter, "无法创建下载任务池：{error}"),
            Self::Cancelled => write!(formatter, "安装已取消"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<DataError> for InstallError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

impl From<VersionError> for InstallError {
    fn from(error: VersionError) -> Self {
        Self::Version(error)
    }
}

impl From<InstanceError> for InstallError {
    fn from(error: InstanceError) -> Self {
        Self::Instance(error)
    }
}

impl From<JavaError> for InstallError {
    fn from(error: JavaError) -> Self {
        Self::Java(error)
    }
}

impl From<LoaderError> for InstallError {
    fn from(error: LoaderError) -> Self {
        Self::Loader(error)
    }
}

pub fn install_instance<F>(
    request: InstallInstanceRequest,
    progress: F,
) -> Result<InstanceConfig, InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
{
    install_instance_controlled(request, progress, || InstallControl::Running)
}

pub fn install_instance_controlled<F, C>(
    request: InstallInstanceRequest,
    progress: F,
    control: C,
) -> Result<InstanceConfig, InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    install_instance_controlled_in(&AppPaths::resolve()?, request, progress, control)
}

fn install_instance_controlled_in(
    paths: &AppPaths,
    request: InstallInstanceRequest,
    progress: impl Fn(InstallProgress) + Sync + Send,
    control: impl Fn() -> InstallControl + Sync + Send,
) -> Result<InstanceConfig, InstallError> {
    let previous = load_or_create_settings(paths)?.selected_instance_id;
    let prepared = prepare_install(paths, &request, &progress, &control)?;
    let total = prepared.total_files;
    wait_for_control(&control)?;
    let (instance, _record) = publish_install(paths, request, prepared, true, previous)?;
    report_complete(&progress, &instance.name, total);
    Ok(instance)
}

pub(crate) fn publish_install(
    paths: &AppPaths,
    request: InstallInstanceRequest,
    prepared: PreparedInstall,
    initialize_language: bool,
    previous: Option<String>,
) -> Result<(InstanceConfig, fs::File), InstallError> {
    let (mut instance, record) = instance::create_reserved_instance_in(
        paths,
        CreateInstanceRequest {
            name: request.name,
            game_version: request.version_id,
        },
        false,
        instance::SelectionPolicy::IfUnchanged(previous),
    )?;
    instance.loader = prepared.loader;
    instance.installation.state = InstallationState::Ready;
    instance.installation.installed_epoch_ms = Some(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis()),
    );
    let created_instance_id = instance.id.clone();
    let game = instance.game_path(paths)?;
    let published = instance::write_version_files(paths, &instance, &game, prepared.revision.as_ref())
        .and_then(|()| {
            if initialize_language {
                crate::language::initialize_default_language_for_version(
                    &game,
                    &prepared.default_language,
                    &instance.game_version,
                    Some(&prepared.asset_contents),
                )
                .map_err(|source| instance::InstanceError::Io {
                    action: "初始化游戏语言",
                    path: game.clone(),
                    source,
                })?;
            }
            Ok(())
        })
        .and_then(|()| instance::update_instance_in(paths, instance));
    let instance = match published {
        Ok(instance) => instance,
        Err(error) => {
            let _ = instance::delete_instance_in(paths, &created_instance_id);
            return Err(error.into());
        }
    };
    Ok((instance, record))
}

pub(crate) fn repair_files<F, C>(
    paths: &AppPaths,
    instance: &InstanceConfig,
    progress: F,
    control: C,
) -> Result<(), InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    if instance.source == instance::InstanceSource::External {
        return Err(LoaderError::InvalidProfile("外部实例由原启动器维护".into()).into());
    }
    let request = InstallInstanceRequest {
        name: instance.name.clone(),
        version_id: instance.game_version.clone(),
        loader: Some(instance.loader.kind),
        loader_version: instance.loader.version.clone(),
    };
    let prepared = prepare_install(paths, &request, &progress, control)?;
    if prepared
        .loader
        .profile_id
        .as_deref()
        .unwrap_or(&request.version_id)
        != instance.cached_profile()
    {
        return Err(LoaderError::InvalidProfile("修复配置与原实例不匹配".into()).into());
    }
    let game = instance.version_path(paths)?;
    instance::write_version_files(paths, instance, &game, prepared.revision.as_ref())?;
    report_complete(&progress, &instance.name, prepared.total_files);
    Ok(())
}

pub(crate) fn report_complete(progress: &impl Fn(InstallProgress), name: &str, total_files: usize) {
    progress(InstallProgress {
        stage: InstallStage::Complete,
        completed_files: total_files,
        total_files,
        current_file: name.to_owned(),
        downloaded_bytes: 0,
        download_speed_bytes_per_second: 0,
        download_engine: DownloadEngine::Streaming,
        active_connections: 0,
    });
}

pub(crate) struct PreparedInstall {
    loader: LoaderConfig,
    revision: Option<instance::AssetIndexRevision>,
    total_files: usize,
    default_language: String,
    asset_contents: String,
}

// Repairs stop after preparing dependencies and rewriting the existing version.
// They must never select, register or recycle a temporary player instance.
pub(crate) fn prepare_install<F, C>(
    paths: &AppPaths,
    request: &InstallInstanceRequest,
    progress: F,
    control: C,
) -> Result<PreparedInstall, InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    paths.initialize()?;
    let download_settings = load_or_create_download_settings(paths)?;

    let launcher_settings = load_or_create_settings(paths)?;
    let catalog = versions::load_version_catalog_in(paths, false)?;
    let version = catalog
        .versions
        .into_iter()
        .find(|candidate| candidate.id == request.version_id)
        .ok_or_else(|| InstallError::VersionNotFound(request.version_id.clone()))?;

    let version_json_path = paths.versions_dir.join(format!("{}.json", version.id));
    download_single(
        InstallStage::Metadata,
        &DownloadSpec {
            label: format!("{}.json", version.id),
            url: version.url,
            sha1: version.sha1,
            size: 0,
            destination: version_json_path.clone(),
        },
        &download_settings,
        &control,
        &progress,
    )?;
    let metadata_contents = fs::read_to_string(&version_json_path)
        .map_err(|source| io_error("读取版本元数据", &version_json_path, source))?;
    let metadata_value: serde_json::Value =
        serde_json::from_str(&metadata_contents).map_err(|source| InstallError::InvalidJson {
            path: version_json_path.clone(),
            source,
        })?;
    let metadata: VersionMetadata =
        serde_json::from_str(&metadata_contents).map_err(|source| InstallError::InvalidJson {
            path: version_json_path.clone(),
            source,
        })?;
    let required_java_major = metadata
        .java_version
        .as_ref()
        .map_or(8, |java| java.major_version);

    let loader_kind = request.loader.unwrap_or(GameLoader::Vanilla);
    let needs_processor = matches!(loader_kind, GameLoader::Forge | GameLoader::NeoForge);
    let mut selected_java = None;
    if metadata.java_version.is_some() || needs_processor {
        selected_java = java::automatic_runtimes_controlled(paths, &launcher_settings, &control)
            .map_err(|error| match error {
                JavaError::Cancelled => InstallError::Cancelled,
                other => InstallError::Java(other),
            })?
            .into_iter()
            .find(|runtime| runtime.major_version == Some(required_java_major));
        if selected_java.is_none() {
            if launcher_settings.manage_runtimes {
                let label = format!("Java {required_java_major} 运行环境");
                let report = transfer_reporter(&progress, InstallStage::Metadata, &label, 0, 0, 0);
                report(STARTING_TRANSFER);
                selected_java = Some(
                    java::install_managed_runtime_controlled(
                        required_java_major,
                        &control,
                        &report,
                    )
                    .map_err(|error| match error {
                        JavaError::Cancelled => InstallError::Cancelled,
                        error => InstallError::Java(error),
                    })?,
                );
            } else {
                return Err(InstallError::JavaRequired(required_java_major));
            }
        }
    }

    let indexes = paths.assets_dir.join("indexes");
    let index_id = local_index_id(&indexes, &metadata.asset_index.id, &metadata.asset_index.sha1)?;
    let asset_index_path = indexes.join(format!("{index_id}.json"));
    download_single(
        InstallStage::Metadata,
        &DownloadSpec {
            label: format!("assets/indexes/{index_id}.json"),
            url: metadata.asset_index.url.clone(),
            sha1: metadata.asset_index.sha1.clone(),
            size: metadata.asset_index.size,
            destination: asset_index_path.clone(),
        },
        &download_settings,
        &control,
        &progress,
    )?;

    let mut library_downloads = Vec::new();
    for library in metadata
        .libraries
        .into_iter()
        .filter(|library| library_allowed(&library.name, &library.rules))
    {
        if let Some(artifact) = library.downloads.artifact {
            library_downloads.push(spec_from_library(paths, artifact)?);
        }
        if let Some(classifier) = library.natives.get("windows") {
            let classifier = classifier.replace("${arch}", windows_arch());
            if let Some(artifact) = library.downloads.classifiers.get(&classifier) {
                library_downloads.push(spec_from_library(paths, artifact.clone())?);
            }
        }
    }
    library_downloads.push(DownloadSpec {
        label: format!("client/{}.jar", version.id),
        url: metadata.downloads.client.url,
        sha1: metadata.downloads.client.sha1,
        size: metadata.downloads.client.size,
        destination: paths.versions_dir.join(format!("{}.jar", version.id)),
    });
    download_group(
        &library_downloads,
        InstallStage::Libraries,
        &download_settings,
        &progress,
        &control,
    )?;

    let mut loader_config = LoaderConfig::vanilla();
    let mut loader_artifact_count = 0;
    if loader_kind != GameLoader::Vanilla {
        let loader_version = request
            .loader_version
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| LoaderError::VersionNotFound("未选择版本".to_string()))?;
        let mut plan = match loader_kind {
            GameLoader::Fabric | GameLoader::Quilt => loaders::plan_profile_loader_install(
                loader_kind,
                &request.version_id,
                loader_version,
                &metadata_value,
            )?,
            GameLoader::Forge | GameLoader::NeoForge => install_processor_loader(
                paths,
                loader_kind,
                &request.version_id,
                loader_version,
                &selected_java
                    .as_ref()
                    .ok_or(InstallError::JavaRequired(required_java_major))?
                    .path,
                &metadata_value,
                &download_settings,
                &progress,
                &control,
            )?,
            GameLoader::Vanilla => unreachable!(),
        };
        resolve_loader_checksums(&mut plan, &download_settings, &control)?;
        let loader_downloads = plan
            .artifacts
            .iter()
            .map(|artifact| {
                Ok(DownloadSpec {
                    label: artifact.label.clone(),
                    url: artifact.url.clone(),
                    sha1: artifact.sha1.clone(),
                    size: artifact.size,
                    destination: paths
                        .libraries_dir
                        .join(safe_relative_path(&artifact.relative_path)?),
                })
            })
            .collect::<Result<Vec<_>, InstallError>>()?;
        loader_artifact_count = loader_downloads.len();
        download_group(
            &loader_downloads,
            InstallStage::Loader,
            &download_settings,
            &progress,
            &control,
        )?;
        let profile_id = plan
            .config
            .profile_id
            .as_deref()
            .ok_or_else(|| LoaderError::InvalidProfile("缺少 profile id".to_string()))?;
        if !valid_profile_id(profile_id) {
            return Err(
                LoaderError::InvalidProfile("profile id 不是安全文件名".to_string()).into(),
            );
        }
        let effective_path = paths.versions_dir.join(format!("{profile_id}.json"));
        let mut effective_contents =
            serde_json::to_vec_pretty(&plan.effective_profile).map_err(|source| {
                InstallError::InvalidJson {
                    path: effective_path.clone(),
                    source,
                }
            })?;
        effective_contents.push(b'\n');
        let mut temporary = NamedTempFile::new_in(&paths.versions_dir).map_err(|source| {
            io_error("创建加载器启动配置临时文件", &paths.versions_dir, source)
        })?;
        temporary
            .write_all(&effective_contents)
            .map_err(|source| io_error("写入加载器启动配置", temporary.path(), source))?;
        temporary
            .as_file_mut()
            .sync_all()
            .map_err(|source| io_error("同步加载器启动配置", temporary.path(), source))?;
        temporary
            .persist(&effective_path)
            .map_err(|error| io_error("替换加载器启动配置", &effective_path, error.error))?;
        ensure_loader_client_alias(paths, &request.version_id, profile_id)?;
        loader_config = plan.config;
    }

    let asset_contents = fs::read_to_string(&asset_index_path)
        .map_err(|source| io_error("读取资源索引", &asset_index_path, source))?;
    let asset_index =
        AssetIndex::parse(asset_contents.as_bytes()).map_err(|source| InstallError::InvalidJson {
            path: asset_index_path,
            source,
        })?;
    let mut asset_downloads = asset_index
        .objects
        .into_iter()
        .map(|(name, object)| {
            let prefix = &object.hash[..2];
            DownloadSpec {
                label: name,
                url: format!(
                    "https://resources.download.minecraft.net/{prefix}/{}",
                    object.hash
                ),
                sha1: object.hash.clone(),
                size: object.size,
                destination: paths
                    .assets_dir
                    .join("objects")
                    .join(prefix)
                    .join(object.hash),
            }
        })
        .collect::<Vec<_>>();
    // Several logical names can share one object and therefore one .part file.
    asset_downloads.sort_unstable_by(|a, b| a.sha1.cmp(&b.sha1));
    asset_downloads.dedup_by(|a, b| a.sha1 == b.sha1);
    download_group(
        &asset_downloads,
        InstallStage::Assets,
        &download_settings,
        &progress,
        &control,
    )?;

    let total_files = library_downloads.len() + asset_downloads.len() + loader_artifact_count;
    progress(InstallProgress {
        stage: InstallStage::Finalizing,
        completed_files: total_files,
        total_files,
        current_file: "instance.json".to_string(),
        downloaded_bytes: 0,
        download_speed_bytes_per_second: 0,
        download_engine: DownloadEngine::Streaming,
        active_connections: 0,
    });
    let revision = (index_id != metadata.asset_index.id).then_some(instance::AssetIndexRevision {
        original_id: metadata.asset_index.id,
        local_id: index_id,
        sha1: metadata.asset_index.sha1,
    });
    Ok(PreparedInstall {
        loader: loader_config,
        revision,
        total_files,
        default_language: launcher_settings.default_game_language,
        asset_contents,
    })
}

fn build_client(settings: &DownloadSettings) -> Result<reqwest::blocking::Client, InstallError> {
    downloader::build_client(settings).map_err(InstallError::Network)
}

// Some Fabric and Quilt profiles omit hashes even though Maven publishes them.
// Bind the same digest to the transfer and to future offline file checks.
pub(crate) fn resolve_loader_checksums(
    plan: &mut loaders::LoaderInstallPlan,
    settings: &DownloadSettings,
    control: &(impl Fn() -> InstallControl + Sync),
) -> Result<(), InstallError> {
    let missing = plan.artifacts.iter().filter(|a| a.sha1.is_empty()).count();
    if missing == 0 {
        return Ok(());
    }
    let client = build_client(settings)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(missing.min(usize::from(settings.concurrent_downloads.max(1))))
        .build()
        .map_err(|error| InstallError::ThreadPool(error.to_string()))?;
    pool.install(|| {
        plan.artifacts
            .par_iter_mut()
            .filter(|a| a.sha1.is_empty())
            .try_for_each(|artifact| {
                for _ in 0..=settings.retry_count {
                    wait_for_control(control)?;
                    if let Ok(hash) = loaders::maven_sha1(&client, &artifact.url) {
                        artifact.sha1 = hash;
                        return Ok(());
                    }
                }
                Err(InstallError::Download(format!(
                    "无法获取有效的依赖 SHA-1：{}",
                    artifact.label
                )))
            })
    })?;
    let hashes: HashMap<_, _> = plan
        .artifacts
        .iter()
        .map(|a| (a.url.as_str(), a.sha1.as_str()))
        .collect();
    let libraries = plan.effective_profile["libraries"]
        .as_array_mut()
        .ok_or_else(|| LoaderError::InvalidProfile("缺少加载器依赖清单".into()))?;
    for library in libraries {
        if let Some(file) = library.pointer_mut("/downloads/artifact") {
            if let Some(hash) = file["url"].as_str().and_then(|url| hashes.get(url)) {
                file["sha1"] = serde_json::Value::String((*hash).to_owned());
            }
        }
    }
    Ok(())
}


fn spec_from_library(
    paths: &AppPaths,
    artifact: DownloadArtifact,
) -> Result<DownloadSpec, InstallError> {
    let relative = safe_relative_path(&artifact.path)?;
    Ok(DownloadSpec {
        label: artifact.path,
        url: artifact.url,
        sha1: artifact.sha1,
        size: artifact.size,
        destination: paths.libraries_dir.join(relative),
    })
}

fn safe_relative_path(value: &str) -> Result<PathBuf, InstallError> {
    let path = Path::new(value);
    if value.is_empty()
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(InstallError::InvalidDownloadPath(value.to_owned()));
    }
    Ok(path.to_path_buf())
}

#[allow(clippy::too_many_arguments)]
fn install_processor_loader<F, C>(
    paths: &AppPaths,
    loader: GameLoader,
    game_version: &str,
    loader_version: &str,
    java_executable: &str,
    base_profile: &serde_json::Value,
    download_settings: &DownloadSettings,
    progress: &F,
    control: &C,
) -> Result<loaders::LoaderInstallPlan, InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
    C: Fn() -> InstallControl + Sync + Send,
{
    let installer = loaders::plan_installer_loader_install(loader, loader_version)?;
    let installer_path = paths.downloads_dir.join(&installer.installer_file_name);
    download_single(
        InstallStage::Loader,
        &DownloadSpec {
            label: installer.installer_file_name.clone(),
            url: installer.installer_url,
            sha1: installer.installer_sha1,
            size: 0,
            destination: installer_path.clone(),
        },
        download_settings,
        control,
        progress,
    )?;

    wait_for_control(control)?;
    prepare_processor_client(paths, game_version)?;
    let launcher_profiles = paths.cache_dir.join("launcher_profiles.json");
    if !launcher_profiles.is_file() {
        fs::write(&launcher_profiles, b"{\"profiles\":{}}\n")
            .map_err(|source| io_error("创建隔离安装器配置", &launcher_profiles, source))?;
    }
    let process_log = paths
        .downloads_dir
        .join(format!("{}-install.log", installer.installer_file_name));
    let output = fs::File::create(&process_log)
        .map_err(|source| io_error("创建加载器安装日志", &process_log, source))?;
    let error_output = output
        .try_clone()
        .map_err(|source| io_error("复制加载器安装日志句柄", &process_log, source))?;
    let mut command = Command::new(java_executable);
    command
        .arg("-jar")
        .arg(&installer_path)
        .arg("--installClient")
        .arg(&paths.cache_dir)
        .current_dir(&paths.downloads_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(output))
        .stderr(Stdio::from(error_output));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|source| io_error("运行加载器安装器", &installer_path, source))?;
    let status = loop {
        if control() == InstallControl::Cancelled {
            let _ = child.kill();
            let _ = child.wait();
            return Err(InstallError::Cancelled);
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|source| io_error("读取加载器安装器状态", &installer_path, source))?
        {
            break status;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let (bytes, _) = fs::File::open(&process_log)
            .and_then(|file| crate::logs::read_log_tail(file, 2000 * 4))
            .unwrap_or_default();
        let detail = String::from_utf8_lossy(&bytes)
            .chars()
            .rev()
            .take(2000)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        return Err(InstallError::Download(format!(
            "{} 安装器退出码 {:?}：{}",
            match loader {
                GameLoader::Forge => "Forge",
                GameLoader::NeoForge => "NeoForge",
                _ => "加载器",
            },
            status.code(),
            detail.trim()
        )));
    }

    let metadata = read_processor_profile(&installer_path)?;
    let installed_profile = find_installed_loader_profile(paths, &metadata)?;
    let mut plan = loaders::merge_installed_loader_profile(
        loader,
        game_version,
        loader_version,
        base_profile,
        &installed_profile,
    )
    .map_err(InstallError::from)?;
    sync_processor_libraries(paths, &installed_profile, control)?;
    if loader == GameLoader::NeoForge {
        let runtime = sync_neoforge_runtime(paths, &metadata, control)?;
        plan.effective_profile["naclRuntimeLibraries"] = serde_json::json!(runtime);
    }
    Ok(plan)
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct RuntimeLibrary {
    pub path: String,
    pub sha1: String,
}

fn read_processor_profile(path: &Path) -> Result<serde_json::Value, InstallError> {
    let file = fs::File::open(path).map_err(|e| io_error("读取安装器", path, e))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| LoaderError::InvalidProfile(e.to_string()))?;
    let entry = archive
        .by_name("install_profile.json")
        .map_err(|e| LoaderError::InvalidProfile(e.to_string()))?;
    serde_json::from_reader(entry.take(4 * 1024 * 1024))
        .map_err(|e| LoaderError::InvalidProfile(e.to_string()).into())
}

pub(crate) fn legacy_neoforge_runtime(
    paths: &AppPaths,
    version: &str,
) -> Result<Vec<RuntimeLibrary>, InstallError> {
    if !valid_profile_id(version) {
        return Err(InstallError::InvalidDownloadPath(version.into()));
    }
    let installer = paths
        .downloads_dir
        .join(format!("neoforge-{version}-installer.jar"));
    let metadata = read_processor_profile(&installer)?;
    neoforge_runtime(&metadata)
}

// NeoForge discovers these files through libraryDirectory, outside the classpath.
fn sync_neoforge_runtime(
    paths: &AppPaths,
    metadata: &serde_json::Value,
    control: &(impl Fn() -> InstallControl + Sync),
) -> Result<Vec<RuntimeLibrary>, InstallError> {
    let mut runtime = neoforge_runtime(metadata)?;
    for file in &mut runtime {
        wait_for_control(control)?;
        let expected = (!file.sha1.is_empty()).then_some(file.sha1.as_str());
        file.sha1 = sync_processor_file(paths, &file.path, expected)?;
    }
    Ok(runtime)
}

fn neoforge_runtime(metadata: &serde_json::Value) -> Result<Vec<RuntimeLibrary>, InstallError> {
    let mut runtime = Vec::new();
    for key in ["MC_EXTRA", "MC_SRG", "PATCHED"] {
        let Some(value) = metadata["data"][key]["client"].as_str() else {
            continue;
        };
        let coordinate = value
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .ok_or_else(|| LoaderError::InvalidProfile(format!("无效客户端坐标：{key}")))?;
        runtime.push(RuntimeLibrary {
            path: loaders::maven_path(coordinate)?,
            sha1: String::new(),
        });
    }
    for library in metadata["libraries"].as_array().into_iter().flatten() {
        if library["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("net.neoforged:") && name.ends_with(":universal"))
        {
            runtime.push(processor_artifact(&library["downloads"]["artifact"])?);
        }
    }
    Ok(runtime)
}

// The official installer writes to the isolated cache. Some libraries (including
// the patched client) have no download URL and exist only after processing.
fn sync_processor_libraries(
    paths: &AppPaths,
    profile: &serde_json::Value,
    control: &(impl Fn() -> InstallControl + Sync),
) -> Result<(), InstallError> {
    let libraries = profile["libraries"]
        .as_array()
        .ok_or_else(|| LoaderError::InvalidProfile("缺少安装器依赖清单".into()))?;
    for library in libraries {
        wait_for_control(control)?;
        let Some(artifact) = library.pointer("/downloads/artifact") else {
            continue;
        };
        let file = processor_artifact(artifact)?;
        sync_processor_file(paths, &file.path, Some(&file.sha1))?;
    }
    Ok(())
}

fn processor_artifact(artifact: &serde_json::Value) -> Result<RuntimeLibrary, InstallError> {
    let path = artifact["path"].as_str().unwrap_or_default();
    let expected = artifact["sha1"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LoaderError::InvalidProfile(format!("安装器依赖缺少 SHA1：{path}")))?;
    Ok(RuntimeLibrary {
        path: path.into(),
        sha1: expected.into(),
    })
}

fn sync_processor_file(
    paths: &AppPaths,
    path: &str,
    expected: Option<&str>,
) -> Result<String, InstallError> {
    let cache = paths.cache_dir.join("libraries");
    let relative = safe_relative_path(path)?;
    let source = cache.join(&relative);
    let destination = paths.libraries_dir.join(&relative);
    for (root, create) in [(&cache, false), (&paths.libraries_dir, true)] {
        let mut folder = root.clone();
        if !fs::symlink_metadata(root).is_ok_and(|m| m.file_type().is_dir()) {
            return Err(InstallError::InvalidDownloadPath(path.to_owned()));
        }
        for part in relative.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            if create {
                match fs::create_dir(&folder) {
                    Ok(()) => continue,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io_error("创建加载器依赖目录", &folder, e)),
                }
            }
            if !fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_dir()) {
                return Err(InstallError::InvalidDownloadPath(path.to_owned()));
            }
        }
    }
    if !fs::symlink_metadata(&source).is_ok_and(|m| m.is_file()) {
        return Err(InstallError::InvalidDownloadPath(path.to_owned()));
    }
    // Generated outputs have no published digest. Verify the copy against
    // the file just produced by the official installer.
    let digest;
    let hash = match expected {
        Some(hash) => hash,
        None => {
            digest = file_sha1(&source)?;
            &digest
        }
    };
    copy_verified_artifact(&source, &destination, hash)?;
    Ok(hash.to_owned())
}

fn find_installed_loader_profile(
    paths: &AppPaths,
    metadata: &serde_json::Value,
) -> Result<serde_json::Value, InstallError> {
    // The installer writes a nested profile. Flat files are NaCL's merged launch cache.
    let id = metadata["version"]
        .as_str()
        .or_else(|| metadata["install"]["target"].as_str())
        .ok_or_else(|| LoaderError::InvalidProfile("安装器未声明目标版本".into()))?;
    if !valid_profile_id(id) || id.ends_with('.') {
        return Err(InstallError::InvalidDownloadPath(id.to_owned()));
    }
    let directory = paths.versions_dir.join(id);
    let path = directory.join(format!("{id}.json"));
    for entry in [&directory, &path] {
        let info = fs::symlink_metadata(entry)
            .map_err(|e| io_error("检查安装器输出", entry, e))?;
        if crate::data::is_reparse(&info) {
            return Err(InstallError::InvalidDownloadPath(entry.display().to_string()));
        }
    }
    let file = fs::File::open(&path).map_err(|e| io_error("读取安装器配置", &path, e))?;
    let profile: serde_json::Value = serde_json::from_reader(io::BufReader::new(file))
        .map_err(|source| InstallError::InvalidJson { path, source })?;
    if profile["id"].as_str() != Some(id) {
        return Err(LoaderError::InvalidProfile(format!("安装器输出版本与目标 {id} 不符")).into());
    }
    Ok(profile)
}

// Forge and NeoForge read a nested client, separate from our verified flat cache.
// Never hard-link it: an interrupted installer can truncate its own copy.
fn prepare_processor_client(paths: &AppPaths, version: &str) -> Result<(), InstallError> {
    if !valid_profile_id(version) || version.ends_with('.') {
        return Err(InstallError::InvalidDownloadPath(version.to_owned()));
    }
    let folder = paths.versions_dir.join(version);
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&folder).is_ok_and(|m| m.file_type().is_dir()) {
                return Err(InstallError::InvalidDownloadPath(version.to_owned()));
            }
        }
        Err(e) => return Err(io_error("创建安装器版本目录", &folder, e)),
    }
    let name = format!("{version}.jar");
    let source = paths.versions_dir.join(&name);
    let destination = folder.join(name);
    let expected = file_sha1(&source)?;
    copy_verified_artifact(&source, &destination, &expected)
}

fn copy_verified_artifact(
    source: &Path,
    destination: &Path,
    expected: &str,
) -> Result<(), InstallError> {
    let folder = destination
        .parent()
        .ok_or_else(|| InstallError::InvalidDownloadPath(destination.display().to_string()))?;
    if let Ok(metadata) = fs::symlink_metadata(destination) {
        if !metadata.is_file() {
            return Err(InstallError::InvalidDownloadPath(
                destination.display().to_string(),
            ));
        }
        if file_sha1(destination)? == expected {
            return Ok(());
        }
    }
    let mut input = fs::File::open(source).map_err(|e| io_error("读取安装器文件", source, e))?;
    let mut temporary =
        NamedTempFile::new_in(folder).map_err(|e| io_error("创建安装器临时文件", folder, e))?;
    io::copy(&mut input, &mut temporary).map_err(|e| io_error("复制安装器文件", destination, e))?;
    if file_sha1(temporary.path())? != expected {
        return Err(InstallError::ChecksumMismatch(
            destination.display().to_string(),
        ));
    }
    temporary
        .persist(destination)
        .map_err(|e| io_error("保存安装器文件", destination, e.error))?;
    Ok(())
}

fn ensure_loader_client_alias(
    paths: &AppPaths,
    game_version: &str,
    profile_id: &str,
) -> Result<(), InstallError> {
    let source = paths.versions_dir.join(format!("{game_version}.jar"));
    let destination = paths.versions_dir.join(format!("{profile_id}.jar"));
    if destination.is_file() && file_sha1(&destination)? == file_sha1(&source)? {
        return Ok(());
    }

    let temporary = paths
        .versions_dir
        .join(format!(".{profile_id}.{}.jar.tmp", uuid::Uuid::new_v4()));
    if fs::hard_link(&source, &temporary).is_err() {
        fs::copy(&source, &temporary)
            .map_err(|source_error| io_error("复制加载器客户端别名", &temporary, source_error))?;
    }
    if destination.exists() {
        if let Err(source_error) = fs::remove_file(&destination) {
            let _ = fs::remove_file(&temporary);
            return Err(io_error("替换加载器客户端别名", &destination, source_error));
        }
    }
    if let Err(source_error) = fs::rename(&temporary, &destination) {
        let _ = fs::remove_file(&temporary);
        return Err(io_error("完成加载器客户端别名", &destination, source_error));
    }
    if file_sha1(&destination)? != file_sha1(&source)? {
        return Err(InstallError::ChecksumMismatch(
            destination.to_string_lossy().into_owned(),
        ));
    }
    Ok(())
}

pub(crate) fn valid_index_id(id: &str) -> bool {
    valid_profile_id(id) && !matches!(id, "." | "..")
}

fn local_index_id(indexes: &Path, id: &str, sha1: &str) -> Result<String, InstallError> {
    if !valid_index_id(id) {
        return Err(InstallError::InvalidDownloadPath(id.to_owned()));
    }
    if !sha1.is_empty() && !valid_sha1(sha1) {
        return Err(InstallError::ChecksumMismatch(format!(
            "assets/indexes/{id}.json"
        )));
    }
    let exists = |path: &Path, directory: bool| match fs::symlink_metadata(path) {
        Ok(info) => {
            let expected_type = if directory { info.is_dir() } else { info.is_file() };
            if !expected_type || crate::data::is_reparse(&info) {
                return Err(InstallError::InvalidDownloadPath(path.display().to_string()));
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error("检查资源索引路径", path, error)),
    };
    let base = indexes.join(format!("{id}.json"));
    if !exists(indexes, true)?
        || !exists(&base, false)?
        || sha1.is_empty()
        || file_sha1(&base)?.eq_ignore_ascii_case(sha1)
    {
        return Ok(id.to_owned());
    }
    // A different revision may still be pinned by another launcher or instance.
    let revision = format!("{id}-nacl-{}", sha1.to_ascii_lowercase());
    exists(&indexes.join(format!("{revision}.json")), false)?;
    Ok(revision)
}

fn valid_profile_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || ".-_+".contains(character))
}

struct BatchProgress {
    pending: HashMap<usize, TransferUpdate>,
    completed: usize,
    completed_bytes: u64,
    sampled_bytes: u64,
    sampled_at: Instant,
}

impl BatchProgress {
    fn record(
        &mut self,
        index: usize,
        update: Option<TransferUpdate>,
        downloads: &[DownloadSpec],
        stage: InstallStage,
    ) -> Option<InstallProgress> {
        let first = self.completed == 0 && self.pending.is_empty();
        let latest = match update {
            Some(value) => {
                // The first segmented update includes bytes restored from a checkpoint.
                if self.pending.insert(index, value).is_none()
                    && value.engine == DownloadEngine::Segmented
                {
                    self.sampled_bytes += value.downloaded_bytes;
                }
                value
            }
            None => {
                let value = self.pending.remove(&index)?;
                self.completed += 1;
                self.completed_bytes += value.downloaded_bytes;
                value
            }
        };
        let finished = self.completed == downloads.len();
        let now = Instant::now();
        let elapsed = now.duration_since(self.sampled_at);
        if !first && !finished && elapsed < Duration::from_millis(250) {
            return None;
        }
        let mut bytes = self.completed_bytes;
        let mut connections = 0;
        let mut engine = latest.engine;
        let mut current = index;
        for (&id, file) in &self.pending {
            bytes += file.downloaded_bytes;
            if file.active_connections == 0 {
                continue;
            }
            if connections == 0 {
                engine = file.engine;
                current = id;
            } else if engine != file.engine {
                engine = DownloadEngine::Mixed;
            }
            connections += file.active_connections;
        }
        let speed = if first || finished {
            0
        } else {
            (bytes.saturating_sub(self.sampled_bytes) as f64 / elapsed.as_secs_f64()) as u64
        };
        self.sampled_bytes = bytes;
        self.sampled_at = now;
        Some(InstallProgress {
            stage,
            completed_files: self.completed,
            total_files: downloads.len(),
            current_file: downloads[current].label.clone(),
            downloaded_bytes: bytes,
            download_speed_bytes_per_second: speed,
            download_engine: engine,
            active_connections: connections,
        })
    }
}

fn download_group<F>(
    downloads: &[DownloadSpec],
    stage: InstallStage,
    settings: &DownloadSettings,
    progress: &F,
    control: &(impl Fn() -> InstallControl + Sync),
) -> Result<(), InstallError>
where
    F: Fn(InstallProgress) + Sync + Send,
{
    let total = downloads.len();
    let state = Mutex::new(BatchProgress {
        pending: HashMap::new(),
        completed: 0,
        completed_bytes: 0,
        sampled_bytes: 0,
        sampled_at: Instant::now(),
    });
    let client = build_client(settings)?;
    let mut concurrency = usize::from(settings.concurrent_downloads).min(total).max(1);
    if settings.speed_limit_kib_per_second > 0 {
        concurrency = concurrency.min(settings.speed_limit_kib_per_second as usize);
    }
    let mut options = DownloadOptions::from(settings);
    options.segment_connections = options.segment_connections.min(16 / concurrency as u8);
    // Cache hits and completed transfers leave the full rate available to remaining files.
    let batch = DownloadBatch::new(options);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(concurrency)
        .build()
        .map_err(|error| InstallError::ThreadPool(error.to_string()))?;

    pool.install(|| {
        downloads.par_iter().enumerate().try_for_each(|(index, download)| {
            let report = |update| {
                let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
                if let Some(snapshot) = state.record(index, update, downloads, stage) {
                    progress(snapshot);
                }
            };
            download_one(&client, download, &batch, control, &|update| report(Some(update)))?;
            report(None);
            Ok::<(), InstallError>(())
        })
    })
}

fn download_single(
    stage: InstallStage,
    download: &DownloadSpec,
    settings: &DownloadSettings,
    control: &(impl Fn() -> InstallControl + Sync),
    progress: &(impl Fn(InstallProgress) + Sync),
) -> Result<(), InstallError> {
    let report = transfer_reporter(progress, stage, &download.label, 0, 1, 0);
    report(STARTING_TRANSFER);
    download_one(
        &build_client(settings)?,
        download,
        &DownloadBatch::new(settings.into()),
        control,
        &report,
    )?;
    Ok(())
}

impl DownloadSpec {
    fn matches_file(&self, path: &Path) -> Result<bool, InstallError> {
        let info = match fs::metadata(path) {
            Ok(info) => info,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(io_error("读取下载文件", path, error)),
        };
        Ok(info.is_file()
            && (self.size == 0 || info.len() == self.size)
            && (self.sha1.is_empty() || file_sha1(path)?.eq_ignore_ascii_case(&self.sha1)))
    }
}

fn download_one<P>(
    client: &reqwest::blocking::Client,
    download: &DownloadSpec,
    batch: &DownloadBatch,
    control: &(impl Fn() -> InstallControl + Sync),
    progress: &P,
) -> Result<downloader::DownloadOutcome, InstallError>
where
    P: Fn(TransferUpdate) + Sync,
{
    wait_for_control(control)?;
    if download.matches_file(&download.destination)? {
        progress(EMPTY_TRANSFER);
        return Ok(downloader::DownloadOutcome {
            downloaded_bytes: 0,
            engine: DownloadEngine::Cache,
        });
    }
    if let Some(parent) = download.destination.parent() {
        fs::create_dir_all(parent).map_err(|source| io_error("创建下载目录", parent, source))?;
    }
    let mut temporary_name = download.destination.as_os_str().to_os_string();
    temporary_name.push(".part");
    let temporary = PathBuf::from(temporary_name);
    for _ in 0..=batch.options.retry_count {
        let attempt = downloader::download_in_batch(
            client,
            DownloadRequest {
                label: &download.label,
                url: &download.url,
                expected_size: download.size,
                identity: &download.sha1,
                temporary_path: &temporary,
            },
            batch,
            control,
            progress,
        )
        .map_err(|error| match error {
            downloader::DownloadError::Cancelled => InstallError::Cancelled,
            error => InstallError::Download(format!("{}：{error}", download.label)),
        });
        match attempt {
            Ok(outcome) => {
                let bytes = outcome.downloaded_bytes;
                if !download.matches_file(&temporary)? {
                    downloader::cleanup_partial_state(&temporary);
                    progress(EMPTY_TRANSFER);
                    continue;
                }
                fs::rename(&temporary, &download.destination)
                    .map_err(|source| io_error("完成下载", &download.destination, source))?;
                progress(TransferUpdate {
                    downloaded_bytes: bytes,
                    speed_bytes_per_second: 0,
                    engine: outcome.engine,
                    active_connections: 0,
                });
                return Ok(outcome);
            }
            Err(InstallError::Cancelled) => {
                downloader::cleanup_partial_state(&temporary);
                progress(EMPTY_TRANSFER);
                return Err(InstallError::Cancelled);
            }
            Err(error) => {
                downloader::cleanup_unresumable(&temporary);
                progress(EMPTY_TRANSFER);
                return Err(error);
            }
        }
    }
    Err(InstallError::ChecksumMismatch(download.label.clone()))
}

pub(crate) fn wait_for_control(control: &(impl Fn() -> InstallControl + Sync)) -> Result<(), InstallError> {
    loop {
        match control() {
            InstallControl::Running => return Ok(()),
            InstallControl::Cancelled => return Err(InstallError::Cancelled),
            InstallControl::Paused => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn file_sha1(path: &Path) -> Result<String, InstallError> {
    let mut file = fs::File::open(path).map_err(|source| io_error("读取缓存文件", path, source))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|source| io_error("校验缓存文件", path, source))?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> InstallError {
    InstallError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ensure_loader_client_alias, find_installed_loader_profile, library_allowed,
        safe_relative_path, valid_profile_id, Library, LibraryDownloads,
    };
    use crate::data::AppPaths;
    use std::collections::HashMap;
    use std::fs;

    #[test]
    fn cache_completion_preserves_parallel_transfers_and_final_totals() {
        use super::{BatchProgress, DownloadEngine, DownloadSpec, InstallStage, TransferUpdate, EMPTY_TRANSFER};
        use std::time::{Duration, Instant};

        let files = ["client", "library", "cached"].map(|label| DownloadSpec {
            label: label.into(),
            url: String::new(),
            sha1: String::new(),
            size: 0,
            destination: label.into(),
        });
        let mut batch = BatchProgress {
            pending: HashMap::new(),
            completed: 0,
            completed_bytes: 0,
            sampled_bytes: 0,
            sampled_at: Instant::now(),
        };
        let stage = InstallStage::Libraries;
        let client = TransferUpdate {
            engine: DownloadEngine::Segmented,
            active_connections: 2,
            downloaded_bytes: 4096,
            ..EMPTY_TRANSFER
        };
        batch.record(0, Some(client), &files, stage);
        batch.record(1, Some(TransferUpdate {
            engine: DownloadEngine::Streaming,
            active_connections: 1,
            downloaded_bytes: 512,
            ..EMPTY_TRANSFER
        }), &files, stage);
        batch.record(2, Some(EMPTY_TRANSFER), &files, stage);
        batch.sampled_at -= Duration::from_secs(1);
        let mixed = batch.record(2, None, &files, stage).unwrap();
        assert_eq!(mixed.download_engine, DownloadEngine::Mixed);
        assert_eq!(mixed.active_connections, 3);
        assert_ne!(mixed.current_file, "cached");
        assert_eq!(mixed.downloaded_bytes, 4608);
        assert!(mixed.download_speed_bytes_per_second <= 512);

        batch.record(0, None, &files, stage);
        let done = batch.record(1, None, &files, stage).unwrap();
        assert_eq!((done.completed_files, done.downloaded_bytes), (3, 4608));
        assert_eq!((done.active_connections, done.download_speed_bytes_per_second), (0, 0));
    }

    #[test]
    fn asset_index_revisions_keep_existing_instances_intact() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let old = dir.join("17.json");
        fs::write(&old, b"old revision").unwrap();
        let old_hash = super::file_sha1(&old).unwrap();
        let latest = dir.join("new.json");
        fs::write(&latest, b"new revision").unwrap();
        let hash = super::file_sha1(&latest).unwrap();

        assert_eq!(super::local_index_id(dir, "17", &old_hash).unwrap(), "17");
        let selected = super::local_index_id(dir, "17", &hash).unwrap();
        assert_ne!(selected, "17");
        fs::copy(latest, dir.join(format!("{selected}.json"))).unwrap();
        assert_eq!(fs::read(old).unwrap(), b"old revision");
        assert_eq!(super::local_index_id(dir, "17", &hash).unwrap(), selected);
        assert_eq!(super::local_index_id(dir, "18", &hash).unwrap(), "18");
    }

    #[test]
    fn asset_index_revisions_are_local_to_the_published_version() {
        use crate::instance::{self, AssetIndexRevision, CreateInstanceRequest};
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(temp.path().join("data"), temp.path().join("local"));
        let instance = instance::create_instance_in(
            &paths,
            CreateInstanceRequest {
                name: "Revision".into(),
                game_version: "1.21.1".into(),
            },
        )
        .unwrap();
        let indexes = paths.assets_dir.join("indexes");
        fs::create_dir_all(&indexes).unwrap();
        fs::write(indexes.join("17.json"), b"old").unwrap();
        let bytes = br#"{"objects":{}}"#;
        let staged = indexes.join("staged");
        fs::write(&staged, bytes).unwrap();
        let sha1 = super::file_sha1(&staged).unwrap();
        let local_id = super::local_index_id(&indexes, "17", &sha1).unwrap();
        fs::rename(staged, indexes.join(format!("{local_id}.json"))).unwrap();
        let cached = paths.versions_dir.join("1.21.1.json");
        let profile = serde_json::json!({
            "id":"1.21.1","assets":"17","assetIndex":{"id":"17","sha1":sha1},
            "downloads":{"client":{}},"libraries":[]
        })
        .to_string();
        fs::write(&cached, &profile).unwrap();
        fs::write(paths.versions_dir.join("1.21.1.jar"), b"client").unwrap();
        let game = instance.game_path(&paths).unwrap();
        let mut revision = AssetIndexRevision {
            original_id: "17".into(),
            local_id,
            sha1,
        };
        instance::write_version_files(&paths, &instance, &game, Some(&revision)).unwrap();
        let config = game.join("Revision.json");
        let published = fs::read(&config).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&published).unwrap();
        assert_eq!(json["assetIndex"]["id"], revision.local_id);
        assert_eq!(json["assets"], revision.local_id);
        assert_eq!(fs::read_to_string(cached).unwrap(), profile);
        assert!(
            crate::maintenance::scan_instance_files_in(&paths, &instance)
                .unwrap()
                .issues
                .is_empty()
        );
        revision.sha1 = "0".repeat(40);
        assert!(instance::write_version_files(&paths, &instance, &game, Some(&revision)).is_err());
        assert_eq!(fs::read(config).unwrap(), published);
    }

    #[test]
    fn asset_index_revisions_reject_invalid_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let hash = "a".repeat(40);
        assert!(super::local_index_id(dir, "../17", &hash).is_err());
        assert!(super::local_index_id(dir, "17", "../bad").is_err());
        fs::write(dir.join("17.json"), b"existing").unwrap();
        fs::create_dir(dir.join(format!("17-nacl-{hash}.json"))).unwrap();
        assert!(super::local_index_id(dir, "17", &hash).is_err());
        assert_eq!(fs::read(dir.join("17.json")).unwrap(), b"existing");
    }


    #[test]
    fn wrong_size_cannot_hit_cache_without_a_checksum() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("partial.jar");
        fs::write(&destination, b"short").unwrap();
        let mut download = super::DownloadSpec {
            label: "test file".into(),
            url: "invalid://offline".into(),
            sha1: String::new(),
            size: 128,
            destination: destination.clone(),
        };
        let settings = super::DownloadSettings {
            retry_count: 0,
            ..Default::default()
        };
        let client = super::build_client(&settings).unwrap();
        let batch = super::DownloadBatch::new((&settings).into());
        let run = |spec: &super::DownloadSpec| {
            super::download_one(
                &client,
                spec,
                &batch,
                &|| super::InstallControl::Running,
                &|_| {},
            )
        };
        assert!(run(&download).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"short");
        download.size = 5;
        assert!(run(&download).is_ok());
        download.sha1 = super::file_sha1(&destination).unwrap().to_ascii_uppercase();
        assert!(run(&download).is_ok());
    }

    #[test]
    fn rejects_parent_directory_download_paths() {
        assert!(safe_relative_path("../client.jar").is_err());
        assert!(safe_relative_path("com/example/client.jar").is_ok());
    }

    #[test]
    fn rejects_unsafe_loader_profile_ids() {
        assert!(valid_profile_id("neoforge-21.1.248"));
        assert!(!valid_profile_id("../outside"));
        assert!(!valid_profile_id("nested/profile"));
    }

    #[test]
    fn applies_windows_library_rules() {
        let library = Library {
            name: "test".to_string(),
            downloads: LibraryDownloads {
                artifact: None,
                classifiers: HashMap::new(),
            },
            natives: HashMap::new(),
            rules: serde_json::from_str(r#"[{"action":"allow","os":{"name":"windows"}}]"#).unwrap(),
        };
        assert!(library_allowed(&library.name, &library.rules));
    }

    #[test]
    fn finds_nested_installer_profile() {
        let temporary = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::from_roots(
            temporary.path().join("roaming"),
            temporary.path().join("local"),
        );
        let profile_id = "1.21.1-forge-52.1.16";
        let profile_dir = paths.versions_dir.join(profile_id);
        fs::create_dir_all(&profile_dir).expect("profile directory");
        fs::write(
            profile_dir.join(format!("{profile_id}.json")),
            serde_json::json!({
                "id": profile_id,
                "inheritsFrom": "1.21.1",
                "mainClass": "net.minecraftforge.bootstrap.ForgeBootstrap"
            })
            .to_string(),
        )
        .expect("profile");

        let other = serde_json::json!({"version":"1.21.1-forge-52.1.1"});
        assert!(find_installed_loader_profile(&paths, &other).is_err());
        for metadata in [
            serde_json::json!({"version": profile_id}),
            serde_json::json!({"install": {"target": profile_id}}),
        ] {
            let profile = find_installed_loader_profile(&paths, &metadata).expect("nested profile");
            assert_eq!(profile["id"], profile_id);
        }
    }

    #[test]
    fn repairing_from_cache_preserves_selection_and_does_not_create_deleted_instances() {
        use crate::instance::{
            create_instance_in, list_deleted_instances_in, list_instances_in, CreateInstanceRequest,
        };
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("data"), root.path().join("local"));
        let new_instance = |name: &str| {
            create_instance_in(
                &paths,
                CreateInstanceRequest {
                    name: name.into(),
                    game_version: "1.21.1".into(),
                },
            )
            .unwrap()
        };
        let target = new_instance("Target");
        let selected = new_instance("Selected");
        crate::instance::select_instance_in(&paths, &selected.id).unwrap();
        let game = target.version_path(&paths).unwrap();
        fs::write(game.join("options.txt"), b"lang:fr_fr").unwrap();
        cache_test_version(&paths);
        super::repair_files(&paths, &target, |_| {}, || super::InstallControl::Running).unwrap();
        assert_eq!(fs::read(game.join("Target.jar")).unwrap(), b"client");
        assert_eq!(fs::read(game.join("options.txt")).unwrap(), b"lang:fr_fr");
        assert_eq!(list_instances_in(&paths).unwrap().len(), 2);
        assert!(list_deleted_instances_in(&paths).unwrap().is_empty());
        assert_eq!(
            super::load_or_create_settings(&paths)
                .unwrap()
                .selected_instance_id,
            Some(selected.id)
        );
    }

    fn cache_test_version(paths: &AppPaths) {
        let catalog = serde_json::json!({
            "latest":{"release":"1.21.1","snapshot":"1.21.1"},
            "versions":[{"id":"1.21.1","type":"release","url":"unused","releaseTime":"fixture"}]
        });
        fs::write(
            paths.manifests_dir.join("version_manifest_v2.json"),
            catalog.to_string(),
        )
        .unwrap();
        let metadata = serde_json::json!({
            "downloads":{"client":{"url":"unused"}}, "libraries":[],
            "assetIndex":{"id":"test","url":"unused"}
        });
        fs::write(paths.versions_dir.join("1.21.1.json"), metadata.to_string()).unwrap();
        fs::write(paths.versions_dir.join("1.21.1.jar"), b"client").unwrap();
        let indexes = paths.assets_dir.join("indexes");
        fs::create_dir_all(&indexes).unwrap();
        fs::write(indexes.join("test.json"), r#"{"objects":{}}"#).unwrap();
    }

    #[test]
    fn cancellation_at_last_asset_prevents_publication() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("data"), root.path().join("local"));
        paths.initialize().unwrap();
        cache_test_version(&paths);
        let client = paths.versions_dir.join("1.21.1.jar");
        let hash = super::file_sha1(&client).unwrap();
        let objects = paths.assets_dir.join("objects").join(&hash[..2]);
        fs::create_dir_all(&objects).unwrap();
        fs::copy(client, objects.join(&hash)).unwrap();
        let index = serde_json::json!({"objects":{"fixture":{"hash":hash,"size":6}}});
        fs::write(paths.assets_dir.join("indexes/test.json"), index.to_string()).unwrap();

        let last_asset = AtomicBool::new(false);
        let paused = AtomicBool::new(false);
        let result = super::install_instance_controlled_in(
            &paths,
            super::InstallInstanceRequest {
                name: "Cancelled".into(),
                version_id: "1.21.1".into(),
                loader: None,
                loader_version: None,
            },
            |p| {
                assert!(!matches!(p.stage, super::InstallStage::Complete));
                if matches!(p.stage, super::InstallStage::Assets) && p.completed_files == p.total_files {
                    last_asset.store(true, Ordering::SeqCst);
                }
            },
            || {
                if !last_asset.load(Ordering::SeqCst) {
                    super::InstallControl::Running
                } else if !paused.swap(true, Ordering::SeqCst) {
                    super::InstallControl::Paused
                } else {
                    super::InstallControl::Cancelled
                }
            },
        );
        assert!(matches!(result, Err(super::InstallError::Cancelled)));
        assert!(crate::instance::list_instances_in(&paths).unwrap().is_empty());
        assert!(!paths.minecraft_root.join("versions/Cancelled").exists());
        assert!(super::load_or_create_settings(&paths).unwrap().selected_instance_id.is_none());
    }

    #[test]
    fn neoforge_runtime_sync_uses_only_client_outputs() {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let path = "net/minecraft/client/1/client-1-srg.jar";
        let source = paths.cache_dir.join("libraries").join(path);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"mapped").unwrap();
        let profile = serde_json::json!({"data":{
            "MC_SRG":{"client":"[net.minecraft:client:1:srg]", "server":"missing"},
            "MC_SLIM":{"client":"intermediate"}
        }});
        super::sync_neoforge_runtime(&paths, &profile, &|| super::InstallControl::Running).unwrap();
        assert_eq!(fs::read(paths.libraries_dir.join(path)).unwrap(), b"mapped");
    }

    #[test]
    fn processor_libraries_include_generated_files_and_preserve_previous_on_failure() {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let source = paths.cache_dir.join("libraries/org/demo/client.jar");
        let destination = paths.libraries_dir.join("org/demo/client.jar");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"generated").unwrap();
        let mut profile = serde_json::json!({"libraries":[{"downloads":{"artifact":{
            "path":"org/demo/client.jar", "url":"", "sha1":super::file_sha1(&source).unwrap()
        }}}]});
        let run = |profile: &serde_json::Value| {
            super::sync_processor_libraries(&paths, profile, &|| super::InstallControl::Running)
        };
        run(&profile).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"generated");
        fs::write(&destination, b"previous").unwrap();
        fs::write(&source, b"broken").unwrap();
        assert!(matches!(
            run(&profile),
            Err(super::InstallError::ChecksumMismatch(_))
        ));
        assert_eq!(fs::read(&destination).unwrap(), b"previous");
        profile["libraries"][0]["downloads"]["artifact"]["path"] = "../outside.jar".into();
        assert!(matches!(
            run(&profile),
            Err(super::InstallError::InvalidDownloadPath(_))
        ));
    }

    #[test]
    fn repairs_interrupted_processor_client_without_sharing_writes() {
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        let folder = paths.versions_dir.join("1.21.1");
        fs::create_dir_all(&folder).unwrap();
        let source = paths.versions_dir.join("1.21.1.jar");
        let nested = folder.join("1.21.1.jar");
        fs::write(&source, b"client").unwrap();
        super::prepare_processor_client(&paths, "1.21.1").unwrap();
        assert_eq!(fs::read(&nested).unwrap(), b"client");
        for broken in [b"cli".as_slice(), b"broken"] {
            fs::write(&nested, broken).unwrap();
            super::prepare_processor_client(&paths, "1.21.1").unwrap();
            assert_eq!(fs::read(&nested).unwrap(), b"client");
            assert_eq!(fs::read(&source).unwrap(), b"client");
        }
        assert!(super::prepare_processor_client(&paths, "..").is_err());
    }

    #[test]
    fn creates_validated_loader_client_alias() {
        let temporary = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::from_roots(
            temporary.path().join("roaming"),
            temporary.path().join("local"),
        );
        fs::create_dir_all(&paths.versions_dir).expect("versions directory");
        fs::write(paths.versions_dir.join("1.21.1.jar"), b"client").expect("client");

        ensure_loader_client_alias(&paths, "1.21.1", "neoforge-21.1.248").expect("client alias");
        assert_eq!(
            fs::read(paths.versions_dir.join("neoforge-21.1.248.jar")).expect("alias"),
            b"client"
        );
    }
}
