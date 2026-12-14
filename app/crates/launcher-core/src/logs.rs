use crate::data::{load_or_create_settings, AppPaths, DataError, LogLevel};
use serde::Serialize;
use std::fmt;
use std::fs;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFile {
    pub name: String,
    pub size_bytes: u64,
    pub modified_epoch_ms: u128,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogContent {
    pub name: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug)]
pub enum LogError {
    Data(DataError),
    InvalidName,
    NotFound(String),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for LogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(error) => error.fmt(formatter),
            Self::InvalidName => write!(formatter, "日志文件名无效"),
            Self::NotFound(name) => write!(formatter, "找不到日志 {name}"),
            Self::Io {
                action,
                path,
                source,
            } => write!(formatter, "无法{action} {}：{source}", path.display()),
        }
    }
}

impl std::error::Error for LogError {}

impl From<DataError> for LogError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

pub type LogResult<T> = Result<T, LogError>;

pub struct LaunchDebugSummary {
    pub java_major: Option<u16>,
    pub custom_java: bool,
    pub jvm_argument_count: usize,
    pub game_argument_count: usize,
}

/// Never accepts arguments, paths or account data: only bounded launch metadata.
pub fn record_launch_details(
    paths: &AppPaths,
    game_log: &mut impl Write,
    instance_debug: bool,
    summary: LaunchDebugSummary,
) -> io::Result<()> {
    let message = format!(
        "launch details: java_major={} custom_java={} jvm_arguments={} game_arguments={}",
        summary
            .java_major
            .map_or_else(|| "unknown".to_owned(), |v| v.to_string()),
        summary.custom_java,
        summary.jvm_argument_count,
        summary.game_argument_count
    );
    if instance_debug {
        writeln!(game_log, "[NaCL DEBUG] {message}")?;
    }
    // Launcher logging must not make the game fail to start.
    let _ = append_launcher_log_in(paths, "debug", &message);
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub enum FailureKind {
    Launch,
    GameExit,
    Install,
}

pub fn record_failure_diagnostic(kind: FailureKind) -> LogResult<()> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    record_failure_diagnostic_in(&paths, kind)
}

pub fn record_failure_diagnostic_in(paths: &AppPaths, kind: FailureKind) -> LogResult<()> {
    let settings = load_or_create_settings(paths)?;
    if !settings.auto_diagnostics {
        return Ok(());
    }
    let event = match kind {
        FailureKind::Launch => "launch",
        FailureKind::GameExit => "game-exit",
        FailureKind::Install => "install",
    };
    let path = paths.logs_dir.join("diagnostics.log");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|source| io_error("打开诊断日志", &path, source))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let instance_count = crate::instance::list_instances_in(paths)
        .map(|instances| instances.len().to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    writeln!(file, "[{timestamp}] failure={event} version={} instances={instance_count} java_auto_scan={} java_preferred_configured={} instances_dir_exists={} runtimes_dir_exists={}",
        env!("CARGO_PKG_VERSION"), settings.auto_detect_java, settings.preferred_java_path.is_some(),
        paths.instances_dir.is_dir(), paths.runtimes_dir.is_dir())
        .map_err(|source| io_error("写入诊断日志", &path, source))
}

pub fn list_logs() -> LogResult<Vec<LogFile>> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    list_logs_in(&paths)
}

pub fn read_log(name: String) -> LogResult<LogContent> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    read_log_in(&paths, &name)
}

pub fn delete_log(name: String) -> LogResult<()> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    delete_log_in(&paths, &name)
}

pub fn clear_old_logs(retention_days: u16) -> LogResult<usize> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    clear_old_logs_in(&paths, retention_days)
}

/// Rotate launcher-owned logs at startup, then remove expired launcher-owned archives.
pub fn maintain_launcher_logs() -> LogResult<usize> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    maintain_launcher_logs_in(&paths)
}

pub fn maintain_launcher_logs_in(paths: &AppPaths) -> LogResult<usize> {
    let settings = load_or_create_settings(paths)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |v| v.as_millis());
    for stem in ["launcher", "diagnostics"] {
        let current = paths.logs_dir.join(format!("{stem}.log"));
        if current.is_file() {
            let mut stamp = now;
            let archive = loop {
                let candidate = paths.logs_dir.join(format!("{stem}-{stamp}.log"));
                if !candidate.exists() {
                    break candidate;
                }
                stamp += 1;
            };
            fs::rename(&current, &archive)
                .map_err(|source| io_error("轮换启动器日志", &current, source))?;
        }
    }
    let cutoff = now.saturating_sub(u128::from(settings.log_retention_days) * 86_400_000);
    let mut deleted = 0;
    for entry in fs::read_dir(&paths.logs_dir)
        .map_err(|source| io_error("读取日志目录", &paths.logs_dir, source))?
    {
        let entry = entry.map_err(|source| io_error("读取日志目录项", &paths.logs_dir, source))?;
        if !entry
            .file_type()
            .map_err(|source| io_error("读取日志类型", &entry.path(), source))?
            .is_file()
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let timestamp = ["launcher-", "diagnostics-"].iter().find_map(|prefix| {
            name.strip_prefix(prefix)?
                .strip_suffix(".log")?
                .parse::<u128>()
                .ok()
        });
        if timestamp.is_some_and(|stamp| stamp < cutoff) {
            fs::remove_file(entry.path())
                .map_err(|source| io_error("删除旧启动器日志", &entry.path(), source))?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

pub fn append_launcher_log(level: &str, message: &str) -> LogResult<()> {
    let paths = AppPaths::resolve()?;
    paths.initialize()?;
    append_launcher_log_in(&paths, level, message)
}

pub fn append_launcher_log_in(paths: &AppPaths, level: &str, message: &str) -> LogResult<()> {
    let threshold = match load_or_create_settings(paths)?.log_level {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
    };
    let severity = match level.to_ascii_lowercase().as_str() {
        "error" => 0,
        "warn" => 1,
        "info" => 2,
        "debug" => 3,
        _ => return Err(LogError::InvalidName),
    };
    if severity > threshold {
        return Ok(());
    }
    let path = paths.logs_dir.join("launcher.log");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|source| io_error("打开启动器日志", &path, source))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let safe_level: String = level
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(12)
        .collect();
    let safe_message = message.replace(['\r', '\n'], " ");
    writeln!(
        file,
        "[{timestamp}] [{}] {safe_message}",
        safe_level.to_uppercase()
    )
    .map_err(|source| io_error("写入启动器日志", &path, source))
}

pub fn list_logs_in(paths: &AppPaths) -> LogResult<Vec<LogFile>> {
    let mut logs = Vec::new();
    let entries = fs::read_dir(&paths.logs_dir)
        .map_err(|source| io_error("读取日志目录", &paths.logs_dir, source))?;
    for entry in entries {
        let entry = entry.map_err(|source| io_error("读取日志目录项", &paths.logs_dir, source))?;
        let file_type = entry
            .file_type()
            .map_err(|source| io_error("读取日志类型", &entry.path(), source))?;
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_supported_log_name(&name) {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|source| io_error("读取日志信息", &entry.path(), source))?;
        let modified_epoch_ms = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_millis());
        logs.push(LogFile {
            name,
            size_bytes: metadata.len(),
            modified_epoch_ms,
        });
    }
    logs.sort_by(|left, right| {
        right
            .modified_epoch_ms
            .cmp(&left.modified_epoch_ms)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(logs)
}

pub fn read_log_in(paths: &AppPaths, name: &str) -> LogResult<LogContent> {
    if !is_supported_log_name(name)
        || Path::new(name)
            .file_name()
            .is_none_or(|file_name| file_name != name)
    {
        return Err(LogError::InvalidName);
    }
    let path = paths.logs_dir.join(name);
    if !path.is_file() {
        return Err(LogError::NotFound(name.to_owned()));
    }
    let (visible, truncated) = fs::File::open(&path)
        .and_then(|file| read_log_tail(file, MAX_LOG_BYTES))
        .map_err(|source| io_error("读取日志", &path, source))?;
    Ok(LogContent {
        name: name.to_owned(),
        content: String::from_utf8_lossy(&visible).into_owned(),
        truncated,
    })
}

pub(crate) fn read_log_tail(
    mut file: impl Read + Seek,
    limit: usize,
) -> io::Result<(Vec<u8>, bool)> {
    let end = file.seek(SeekFrom::End(0))?;
    let start = end.saturating_sub(limit as u64);
    file.seek(SeekFrom::Start(start))?;
    // Limit reads even when a running game keeps appending to this file.
    let mut bytes = Vec::with_capacity((end - start) as usize);
    file.take(end - start).read_to_end(&mut bytes)?;
    Ok((bytes, start > 0))
}

pub fn delete_log_in(paths: &AppPaths, name: &str) -> LogResult<()> {
    validate_log_name(name)?;
    let path = paths.logs_dir.join(name);
    if !path.is_file() {
        return Err(LogError::NotFound(name.to_owned()));
    }
    fs::remove_file(&path).map_err(|source| io_error("删除日志", &path, source))
}

pub fn clear_old_logs_in(paths: &AppPaths, retention_days: u16) -> LogResult<usize> {
    if !(1..=365).contains(&retention_days) {
        return Err(LogError::InvalidName);
    }
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(
            u64::from(retention_days) * 24 * 60 * 60,
        ))
        .unwrap_or(UNIX_EPOCH);
    let mut deleted = 0;
    for log in list_logs_in(paths)? {
        let path = paths.logs_dir.join(&log.name);
        let modified = path
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map_err(|source| io_error("读取日志信息", &path, source))?;
        if modified < cutoff {
            fs::remove_file(&path).map_err(|source| io_error("删除旧日志", &path, source))?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

fn validate_log_name(name: &str) -> LogResult<()> {
    if !is_supported_log_name(name)
        || Path::new(name)
            .file_name()
            .is_none_or(|file_name| file_name != name)
    {
        return Err(LogError::InvalidName);
    }
    Ok(())
}

fn is_supported_log_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (lower.ends_with(".log") || lower.ends_with(".txt"))
        && !name.is_empty()
        && !name.chars().any(char::is_control)
}

fn io_error(action: &'static str, path: &Path, source: io::Error) -> LogError {
    LogError::Io {
        action,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn instance_debug_writes_safe_launch_summary_to_game_log() {
        use super::{record_launch_details, LaunchDebugSummary};
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        let mut game_log = Vec::new();
        let summary = LaunchDebugSummary {
            java_major: Some(21),
            custom_java: true,
            jvm_argument_count: 3,
            game_argument_count: 8,
        };
        record_launch_details(&paths, &mut game_log, true, summary).unwrap();
        let contents = String::from_utf8(game_log).unwrap();
        assert!(contents.contains("java_major=21"));
        assert!(contents.contains("custom_java=true"));
        assert!(contents.contains("jvm_arguments=3 game_arguments=8"));
        assert!(!paths.logs_dir.join("launcher.log").exists());
    }

    #[test]
    fn global_debug_records_launch_details_without_instance_debug() {
        use super::{record_launch_details, LaunchDebugSummary};
        use crate::data::{save_settings, LauncherSettings, LogLevel};
        let root = tempfile::tempdir().unwrap();
        let paths = crate::data::AppPaths::from_roots(
            root.path().join("roaming"),
            root.path().join("local"),
        );
        paths.initialize().unwrap();
        save_settings(
            &paths,
            &LauncherSettings {
                log_level: LogLevel::Debug,
                ..Default::default()
            },
        )
        .unwrap();
        let mut game_log = Vec::new();
        record_launch_details(
            &paths,
            &mut game_log,
            false,
            LaunchDebugSummary {
                java_major: Some(17),
                custom_java: false,
                jvm_argument_count: 4,
                game_argument_count: 9,
            },
        )
        .unwrap();
        assert!(game_log.is_empty());
        let contents = std::fs::read_to_string(paths.logs_dir.join("launcher.log")).unwrap();
        assert!(contents.contains("[DEBUG] launch details: java_major=17 custom_java=false jvm_arguments=4 game_arguments=9"));
    }
    use super::{
        append_launcher_log_in, clear_old_logs_in, delete_log_in, list_logs_in, read_log_in,
    };
    use crate::data::AppPaths;
    use std::fs;

    #[test]
    fn log_tail_bounds_reads_and_distinguishes_exact_limit() {
        use super::{read_log_tail, MAX_LOG_BYTES};
        use std::io::Cursor;
        let mut data = vec![b'x'; MAX_LOG_BYTES];
        let (full, truncated) = read_log_tail(Cursor::new(&data), MAX_LOG_BYTES).unwrap();
        assert!(!truncated);
        assert_eq!(full, data);
        data.extend_from_slice(b"end");
        let (tail, truncated) = read_log_tail(Cursor::new(&data), MAX_LOG_BYTES).unwrap();
        assert!(truncated);
        assert_eq!(tail, data[3..]);
    }

    #[test]
    fn lists_and_reads_supported_logs_only() {
        let root = tempfile::tempdir().expect("temporary directory should be created");
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().expect("paths should initialize");
        fs::write(paths.logs_dir.join("launcher.log"), "NaCL ready")
            .expect("log should be written");
        fs::write(paths.logs_dir.join("ignore.bin"), [0_u8, 1_u8])
            .expect("binary fixture should be written");

        let logs = list_logs_in(&paths).expect("logs should list");
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].name, "launcher.log");
        let content = read_log_in(&paths, "launcher.log").expect("log should read");
        assert_eq!(content.content, "NaCL ready");
        assert!(!content.truncated);
        delete_log_in(&paths, "launcher.log").expect("log should delete");
        assert!(list_logs_in(&paths).expect("logs should list").is_empty());
    }

    #[test]
    fn rejects_log_path_traversal() {
        let root = tempfile::tempdir().expect("temporary directory should be created");
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().expect("paths should initialize");
        assert!(read_log_in(&paths, "../launcher.log").is_err());
    }

    #[test]
    fn keeps_recent_logs_during_retention_cleanup() {
        let root = tempfile::tempdir().expect("temporary directory should be created");
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().expect("paths should initialize");
        fs::write(paths.logs_dir.join("recent.log"), "recent").expect("log should be written");
        assert_eq!(
            clear_old_logs_in(&paths, 14).expect("cleanup should succeed"),
            0
        );
    }

    #[test]
    fn appends_sanitized_launcher_events() {
        let root = tempfile::tempdir().expect("temporary directory should be created");
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().expect("paths should initialize");
        append_launcher_log_in(&paths, "info", "launch requested\ninstance=test")
            .expect("launcher event should append");
        let content = read_log_in(&paths, "launcher.log").expect("launcher log should read");
        assert!(content
            .content
            .contains("[INFO] launch requested instance=test"));
    }

    #[test]
    fn launcher_log_respects_saved_level() {
        use crate::data::{save_settings, LauncherSettings, LogLevel};
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let settings = LauncherSettings {
            log_level: LogLevel::Warn,
            ..Default::default()
        };
        save_settings(&paths, &settings).unwrap();
        append_launcher_log_in(&paths, "info", "hidden event").unwrap();
        append_launcher_log_in(&paths, "error", "visible event").unwrap();
        let content = read_log_in(&paths, "launcher.log").unwrap();
        assert!(!content.content.contains("hidden event"));
        assert!(content.content.contains("visible event"));
    }

    #[test]
    fn automatic_failure_diagnostics_respect_setting() {
        use super::{record_failure_diagnostic_in, FailureKind};
        use crate::data::{save_settings, LauncherSettings};
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        let mut settings = LauncherSettings {
            auto_diagnostics: false,
            ..Default::default()
        };
        save_settings(&paths, &settings).unwrap();
        record_failure_diagnostic_in(&paths, FailureKind::Launch).unwrap();
        assert!(!paths.logs_dir.join("diagnostics.log").exists());
        settings.auto_diagnostics = true;
        save_settings(&paths, &settings).unwrap();
        record_failure_diagnostic_in(&paths, FailureKind::Launch).unwrap();
        let contents = fs::read_to_string(paths.logs_dir.join("diagnostics.log")).unwrap();
        assert!(contents.contains("launch"));
        assert!(contents.contains("instances=0"));
        assert!(contents.contains("java_auto_scan=true"));
    }

    #[test]
    fn retention_cleans_only_expired_managed_archives() {
        use super::maintain_launcher_logs_in;
        let root = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(root.path().join("roaming"), root.path().join("local"));
        paths.initialize().unwrap();
        fs::write(paths.logs_dir.join("launcher-1.log"), "old").unwrap();
        fs::write(paths.logs_dir.join("game-1.log"), "game").unwrap();
        fs::write(paths.logs_dir.join("launcher.log"), "current").unwrap();
        maintain_launcher_logs_in(&paths).unwrap();
        assert!(!paths.logs_dir.join("launcher-1.log").exists());
        assert!(paths.logs_dir.join("game-1.log").exists());
        assert!(list_logs_in(&paths)
            .unwrap()
            .iter()
            .any(|log| log.name.starts_with("launcher-") && log.name != "launcher-1.log"));
    }
}
