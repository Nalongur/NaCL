mod install_task;
mod instance_location;
use instance_location::InstanceLocation;
mod notifications;
use install_task::{Action, InstallTaskState, TaskProgress};
mod window_behavior;

#[tauri::command]
async fn detect_java_runtimes(configured: Option<bool>) -> Result<Vec<launcher_core::java::JavaRuntime>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if configured == Some(true) {
            launcher_core::java::configured_java_inventory().map_err(|error| error.to_string())
        } else {
            Ok(launcher_core::java::detect_java_runtimes())
        }
    })
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn inspect_java_runtime(
    path: std::path::PathBuf,
) -> Result<launcher_core::java::JavaRuntime, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::java::inspect_java_runtime(&path).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_managed_java(
    major_version: u16,
) -> Result<launcher_core::java::JavaRuntime, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::java::install_managed_runtime(major_version)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn get_offline_profile() -> Result<Option<launcher_core::launch::OfflineProfile>, String> {
    launcher_core::launch::load_offline_profile().map_err(|error| error.to_string())
}

#[tauri::command]
fn save_offline_profile(username: String) -> Result<launcher_core::launch::OfflineProfile, String> {
    launcher_core::launch::save_offline_profile(username).map_err(|error| error.to_string())
}

#[tauri::command]
fn get_microsoft_account() -> Result<Option<launcher_core::auth::MicrosoftAccount>, String> {
    launcher_core::auth::load_microsoft_account().map_err(|error| error.to_string())
}

#[tauri::command]
async fn login_microsoft(
    app: tauri::AppHandle,
    state: tauri::State<'_, AuthTaskState>,
) -> Result<launcher_core::auth::MicrosoftAccount, String> {
    let _ = launcher_core::logs::append_launcher_log("info", "开始 Microsoft 正版登录");
    if state
        .0
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Microsoft 登录已经在进行中".to_string());
    }
    let _reset = AuthTaskReset(Arc::clone(&state.0));
    let session =
        launcher_core::auth::begin_microsoft_login().map_err(|error| error.to_string())?;
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(session.authorization_url(), None::<String>)
        .map_err(|error| format!("无法打开 Microsoft 登录页面：{error}"))?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        launcher_core::auth::complete_microsoft_login(session).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?;
    match &result {
        Ok(account) => {
            let _ = launcher_core::logs::append_launcher_log(
                "info",
                &format!(
                    "Microsoft 正版登录成功，Minecraft 玩家 {}",
                    account.minecraft_name
                ),
            );
        }
        Err(error) => {
            let _ = launcher_core::logs::append_launcher_log(
                "error",
                &format!("Microsoft 正版登录失败：{error}"),
            );
        }
    }
    result
}

#[tauri::command]
fn logout_microsoft() -> Result<(), String> {
    launcher_core::auth::logout_microsoft().map_err(|error| error.to_string())?;
    let _ = launcher_core::logs::append_launcher_log("info", "已退出 Microsoft 正版账号");
    Ok(())
}

#[tauri::command]
async fn launch_game(
    app: tauri::AppHandle,
    state: tauri::State<'_, GameTaskState>,
    request: launcher_core::launch::LaunchGameRequest,
    location: InstanceLocation,
) -> Result<launcher_core::launch::LaunchResult, String> {
    let (storage, _) = location.reserve(&request.instance_id)?;
    let _ = launcher_core::logs::append_launcher_log(
        "info",
        &format!("请求启动实例 {}", request.instance_id),
    );
    {
        let mut running = state
            .0
            .lock()
            .map_err(|_| "游戏进程状态不可用".to_string())?;
        if !running.reserve_launch(&request.instance_id) {
            return Err("该实例已经在运行".to_string());
        }
    }

    let instance_id = request.instance_id.clone();
    let processes = Arc::clone(&state.0);
    tauri::async_runtime::spawn_blocking(move || {
        let launched = match launcher_core::launch::launch_game(request) {
            Ok(launched) => launched,
            Err(error) => {
                let _ = launcher_core::logs::append_launcher_log(
                    "error",
                    &format!("实例 {instance_id} 启动失败：{error}"),
                );
                if let Ok(mut running) = processes.lock() {
                    running.active.remove(&instance_id);
                }
                report_task_failure(&app, launcher_core::logs::FailureKind::Launch);
                return Err(error.to_string());
            }
        };
        let result = launched.result.clone();
        let process_id = result.process_id;
        let started_epoch_ms = result.started_epoch_ms;
        let _ = launcher_core::logs::append_launcher_log(
            "info",
            &format!("实例 {instance_id} 已启动，进程 {}", result.process_id),
        );
        std::thread::spawn(move || {
            let mut child = launched.child;
            let exit_code = child.wait().ok().and_then(|status| status.code());
            let exit = GameExited { instance_id, process_id, started_epoch_ms, exit_code };
            if let Ok(mut running) = processes.lock() {
                running.finish(&exit);
            }
            drop(storage);
            let _ = app.emit("game-exited", &exit);
            let _ = launcher_core::logs::append_launcher_log(
                "info",
                &format!("实例 {} 已退出，退出码 {exit_code:?}", exit.instance_id),
            );
            if exit_code != Some(0) {
                report_task_failure(&app, launcher_core::logs::FailureKind::GameExit);
            }
        });
        Ok(result)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn launch_preflight(
    location: InstanceLocation,
    instance_id: String,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, paths) = location.resolve()?;
        launcher_core::launch::launch_preflight_in(&paths, &instance_id)
            .map_err(|error| error.to_string())
    }).await.map_err(|_| "启动检查任务失败".to_string())?
}

#[tauri::command]
fn is_game_running(
    state: tauri::State<'_, GameTaskState>,
    instance_id: String,
) -> Result<bool, String> {
    let running = state
        .0
        .lock()
        .map_err(|_| "游戏进程状态不可用".to_string())?;
    Ok(running.active.contains(&instance_id))
}

#[tauri::command]
fn game_exit_result(
    state: tauri::State<'_, GameTaskState>,
    instance_id: String,
) -> Result<Option<GameExited>, String> {
    let games = state.0.lock().map_err(|_| "游戏进程状态不可用".to_string())?;
    Ok(games.last_exits.get(&instance_id).cloned())
}

#[tauri::command]
fn bootstrap_app() -> Result<launcher_core::data::AppBootstrap, String> {
    if launcher_core::logs::maintain_launcher_logs().is_err() {
        let _ = launcher_core::logs::append_launcher_log("warn", "启动器日志维护失败，将保留现有日志");
    }
    let _ = launcher_core::logs::append_launcher_log("info", "启动器界面已初始化");
    launcher_core::data::bootstrap_app().map_err(|error| error.to_string())
}

#[tauri::command]
fn set_theme(
    theme: launcher_core::data::Theme,
) -> Result<launcher_core::data::LauncherSettings, String> {
    launcher_core::data::set_theme(theme).map_err(|error| error.to_string())
}

#[tauri::command]
fn update_settings(
    settings: launcher_core::data::LauncherSettings,
) -> Result<launcher_core::data::LauncherSettings, String> {
    launcher_core::data::update_settings(settings).map_err(|error| error.to_string())
}

#[tauri::command]
fn update_download_settings(
    settings: launcher_core::data::DownloadSettings,
) -> Result<launcher_core::data::DownloadSettings, String> {
    launcher_core::data::update_download_settings(settings).map_err(|error| error.to_string())
}

#[tauri::command]
async fn check_launcher_updates(
    state: tauri::State<'_, UpdateCheckState>,
) -> Result<Option<launcher_core::updates::AvailableUpdate>, String> {
    if state.started.swap(true, Ordering::SeqCst) {
        return Ok(None);
    }
    let result = tauri::async_runtime::spawn_blocking(|| {
        let paths = launcher_core::data::AppPaths::resolve().map_err(|error| error.to_string())?;
        let settings = launcher_core::data::load_or_create_settings(&paths).map_err(|error| error.to_string())?;
        launcher_core::updates::check_for_updates(settings.check_updates, env!("CARGO_PKG_VERSION"), &paths.config_dir)
    }).await.map_err(|_| "更新检查任务失败".to_string())??;
    if let Some(update) = &result {
        *state.offered_version.lock().map_err(|_| "更新提示状态不可用".to_string())? = Some(update.version.clone());
    }
    Ok(result)
}

#[tauri::command]
fn acknowledge_launcher_update(
    version: String,
    state: tauri::State<'_, UpdateCheckState>,
) -> Result<(), String> {
    let mut offered = state.offered_version.lock().map_err(|_| "更新提示状态不可用".to_string())?;
    if offered.as_deref() != Some(version.as_str()) {
        return Err("该更新尚未由启动器检查确认".into());
    }
    let paths = launcher_core::data::AppPaths::resolve().map_err(|error| error.to_string())?;
    launcher_core::updates::mark_update_shown(&paths.config_dir, &version)?;
    *offered = None;
    Ok(())
}

#[tauri::command]
fn list_instances(
    location: InstanceLocation,
) -> Result<Vec<launcher_core::instance::InstanceConfig>, String> {
    let (_storage, paths) = location.resolve()?;
    launcher_core::instance::list_instances_in(&paths).map_err(|error| error.to_string())
}

#[tauri::command]
fn create_instance(
    location: InstanceLocation,
    request: launcher_core::instance::CreateInstanceRequest,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let (_storage, paths) = location.resolve()?;
    launcher_core::instance::create_instance_in(&paths, request).map_err(|error| error.to_string())
}

#[tauri::command]
fn select_instance(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::data::LauncherSettings, String> {
    let (_storage, paths) = location.resolve()?;
    launcher_core::instance::select_instance_in(&paths, &instance_id).map_err(|error| error.to_string())
}

#[tauri::command]
fn update_instance(
    location: InstanceLocation,
    instance: launcher_core::instance::InstanceConfig,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let (_storage, paths) = location.reserve(&instance.id)?;
    launcher_core::instance::update_instance_in(&paths, instance).map_err(|error| error.to_string())
}

#[tauri::command]
async fn change_instance_layout(
    games: tauri::State<'_, GameTaskState>,
    installs: tauri::State<'_, InstallTaskState>,
    content: tauri::State<'_, ContentTaskState>,
    location: InstanceLocation,
    instance_id: String,
    rollback: bool,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let (game_guard, content_guard, install_guard) = {
    let mut running = games.0.lock().map_err(|_| "游戏进程状态不可用".to_string())?;
    if running.active.contains(&instance_id) {
        return Err("请先退出游戏".into());
    }
    let install_guard = installs.exclusive("请先结束安装或修复任务")?;
    let content_guard = acquire_content_task(&content, &instance_id, location)?;
    running.active.insert(instance_id.clone());
    let game_guard = LayoutGameGuard { games: Arc::clone(&games.0), id: instance_id };
    (game_guard, content_guard, install_guard)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let result = if rollback {
            launcher_core::instance::rollback_instance(&game_guard.id)
        } else {
            launcher_core::instance::migrate_instance(&game_guard.id)
        };
        drop((game_guard, content_guard, install_guard));
        result.map_err(|error| error.to_string())
    }).await.map_err(|error| error.to_string())?
}

struct LayoutGameGuard {
    games: Arc<Mutex<GameProcesses>>,
    id: String,
}

impl Drop for LayoutGameGuard {
    fn drop(&mut self) {
        if let Ok(mut games) = self.games.lock() {
            games.active.remove(&self.id);
        }
    }
}

#[tauri::command]
fn duplicate_instance(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let (_storage, paths) = location.reserve(&instance_id)?;
    launcher_core::instance::duplicate_instance_in(&paths, &instance_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn delete_instance(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::data::LauncherSettings, String> {
    let (_storage, paths) = location.reserve(&instance_id)?;
    launcher_core::instance::delete_instance_in(&paths, &instance_id).map_err(|error| error.to_string())
}

#[tauri::command]
fn list_deleted_instances(
    location: InstanceLocation,
) -> Result<Vec<launcher_core::instance::InstanceConfig>, String> {
    let (_storage, paths) = location.resolve()?;
    launcher_core::instance::list_deleted_instances_in(&paths).map_err(|error| error.to_string())
}

#[tauri::command]
fn restore_instance(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let (_storage, paths) = location.reserve(&instance_id)?;
    launcher_core::instance::restore_instance_in(&paths, &instance_id).map_err(|error| error.to_string())
}

#[tauri::command]
fn permanently_delete_instance(
    location: InstanceLocation,
    instance_id: String,
) -> Result<(), String> {
    let (_storage, paths) = location.reserve(&instance_id)?;
    launcher_core::instance::permanently_delete_instance_in(&paths, &instance_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_logs() -> Result<Vec<launcher_core::logs::LogFile>, String> {
    launcher_core::logs::list_logs().map_err(|error| error.to_string())
}

#[tauri::command]
fn read_log(name: String) -> Result<launcher_core::logs::LogContent, String> {
    launcher_core::logs::read_log(name).map_err(|error| error.to_string())
}

#[tauri::command]
fn delete_log(name: String) -> Result<(), String> {
    launcher_core::logs::delete_log(name).map_err(|error| error.to_string())
}

#[tauri::command]
fn clear_old_logs(retention_days: u16) -> Result<usize, String> {
    launcher_core::logs::clear_old_logs(retention_days).map_err(|error| error.to_string())
}

#[tauri::command]
fn diagnostics() -> Result<launcher_core::system::DiagnosticReport, String> {
    launcher_core::system::diagnostics().map_err(|error| error.to_string())
}

#[tauri::command]
fn storage_report() -> Result<launcher_core::system::StorageReport, String> {
    launcher_core::system::storage_report().map_err(|error| error.to_string())
}

#[tauri::command]
fn read_storage_path_configuration() -> Result<launcher_core::data::StoragePathConfiguration, String> {
    launcher_core::data::read_storage_path_configuration().map_err(|error| error.to_string())
}

#[tauri::command]
fn update_storage_paths(
    install: tauri::State<'_, InstallTaskState>,
    content: tauri::State<'_, ContentTaskState>,
    games: tauri::State<'_, GameTaskState>,
    settings: launcher_core::data::StoragePathSettings,
    expected: Option<launcher_core::data::StoragePathSettings>,
) -> Result<launcher_core::data::StoragePathConfiguration, String> {
    // Match layout changes: games is always acquired before content.
    let game_tasks = games.0.lock().map_err(|_| "游戏任务状态不可用".to_string())?;
    let content_tasks = content.0.lock().map_err(|_| "内容任务状态不可用".to_string())?;
    if !content_tasks.is_empty() || !game_tasks.active.is_empty() {
        return Err("请先结束游戏和内容任务，再切换目录".into());
    }
    let _reset = install.exclusive("请先结束安装或修复任务，再切换目录")?;
    launcher_core::data::update_storage_paths_if_unchanged(settings, expected).map_err(|error| error.to_string())
}

#[tauri::command]
async fn discover_game_versions() -> Result<launcher_core::game_directory::DiscoveryReport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let paths = launcher_core::data::AppPaths::resolve().map_err(|error| error.to_string())?;
        launcher_core::game_directory::discover(&paths.minecraft_root)
    }).await.map_err(|_| "识别游戏目录任务失败".to_string())?
}

#[tauri::command]
async fn import_game_version(
    install: tauri::State<'_, InstallTaskState>,
    game_root: std::path::PathBuf,
    version_directory: String,
    game_directory_choice: launcher_core::game_directory::GameDirectoryChoice,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let storage = hold_storage_paths()?;
    let guard = install.exclusive("请等待当前安装、修复或目录操作结束")?;
    tauri::async_runtime::spawn_blocking(move || {
        let _storage = storage;
        let _reset = guard;
        let paths = launcher_core::data::AppPaths::resolve().map_err(|error| error.to_string())?;
        let expected_root = game_root.canonicalize().map_err(|_| "原游戏目录已不可用，请重新识别".to_string())?;
        let current_root = paths.minecraft_root.canonicalize().map_err(|_| "当前游戏目录不可用".to_string())?;
        if expected_root != current_root {
            return Err("游戏目录已切换，请重新识别版本后添加".into());
        }
        launcher_core::instance::import_game_version_in(&paths, version_directory, game_directory_choice)
            .map_err(|error| error.to_string())
    }).await.map_err(|_| "添加已有版本任务失败".to_string())?
}

#[tauri::command]
fn memory_report() -> Result<launcher_core::system::MemoryReport, String> {
    launcher_core::system::memory_report().map_err(|error| error.to_string())
}

#[tauri::command]
fn clean_temporary_downloads(state: tauri::State<'_, InstallTaskState>) -> Result<u64, String> {
    let _reset = state.exclusive("安装任务运行期间不能清理临时下载文件")?;
    let _guards = hold_install_paths(None)?;
    launcher_core::system::clean_temporary_downloads().map_err(|error| error.to_string())
}

#[tauri::command]
async fn load_version_catalog(
    force_refresh: bool,
) -> Result<launcher_core::versions::VersionCatalog, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::versions::load_version_catalog(force_refresh)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn search_content(
    request: launcher_core::content::SearchContentRequest,
) -> Result<launcher_core::content::ContentSearchPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::content::search_content(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("社区内容搜索任务失败：{error}"))?
}

#[tauri::command]
async fn list_content_versions(
    project_id: String,
    game_version: String,
    loader: Option<launcher_core::instance::GameLoader>,
    kind: launcher_core::content::ContentKind,
) -> Result<Vec<launcher_core::content::ContentVersion>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::content::list_project_versions(&project_id, &game_version, loader, kind)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("社区内容版本任务失败：{error}"))?
}

#[tauri::command]
async fn list_instance_content(
    location: InstanceLocation,
    instance_id: String,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.resolve()?;
        launcher_core::content::list_instance_content(&instance_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("读取实例内容任务失败：{error}"))?
}

#[tauri::command]
async fn list_instance_worlds(
    location: InstanceLocation,
    instance_id: String,
) -> Result<Vec<launcher_core::content::WorldInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.resolve()?;
        launcher_core::content::list_instance_worlds(&instance_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("读取实例存档任务失败：{error}"))?
}

#[tauri::command]
async fn install_content(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::InstallContentRequest,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::install_content(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("安装实例内容任务失败：{error}"))?
}

#[tauri::command]
async fn import_local_content(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ImportLocalContentRequest,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::import_local_content(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("导入本地内容任务失败：{error}"))?
}

#[tauri::command]
async fn check_content_updates(
    location: InstanceLocation,
    instance_id: String,
) -> Result<Vec<launcher_core::content::ContentUpdate>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.resolve()?;
        launcher_core::content::check_content_updates(&instance_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("检查内容更新任务失败：{error}"))?
}

#[tauri::command]
async fn set_content_enabled(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ContentActionRequest,
    enabled: bool,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::set_content_enabled(request, enabled)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("切换实例内容状态失败：{error}"))?
}

#[tauri::command]
async fn remove_content(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ContentActionRequest,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::remove_content(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("移除实例内容任务失败：{error}"))?
}

#[tauri::command]
async fn set_content_enabled_batch(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ContentBatchActionRequest,
    enabled: bool,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::set_content_enabled_batch(request, enabled)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("批量切换实例内容状态失败：{error}"))?
}

#[tauri::command]
async fn remove_content_batch(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ContentBatchActionRequest,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::remove_content_batch(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("批量移除实例内容失败：{error}"))?
}

#[tauri::command]
async fn update_content_batch(
    location: InstanceLocation,
    state: tauri::State<'_, ContentTaskState>,
    request: launcher_core::content::ContentBatchActionRequest,
) -> Result<Vec<launcher_core::content::ManagedContent>, String> {
    let instance_id = request.instance_id.clone();
    let task = acquire_content_task(&state, &instance_id, location)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reset = task;
        launcher_core::content::update_content_batch(request).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("批量更新实例内容失败：{error}"))?
}

#[tauri::command]
async fn scan_instance_files(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::maintenance::InstanceFileReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.resolve()?;
        launcher_core::maintenance::scan_instance_files(&instance_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("实例文件校验任务失败：{error}"))?
}

#[tauri::command]
async fn repair_instance(
    location: InstanceLocation,
    app: tauri::AppHandle,
    state: tauri::State<'_, InstallTaskState>,
    instance_id: String,
) -> Result<launcher_core::maintenance::RepairInstanceReport, String> {
    let (storage, paths) = location.reserve(&instance_id)?;
    let directories = launcher_core::data::lock_install_directories(&paths)
        .map_err(|error| error.to_string())?;
    let reset = state.begin(None, "", "已有安装或修复任务正在运行")?;
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let _guards = (storage, directories);
        launcher_core::maintenance::repair_instance_controlled(
            &instance_id,
            |progress| {
                let _ = app.emit("install-progress", progress);
            },
            || reset.control(),
        )
        .map_err(|error| error.to_string())
    })
    .await;
    joined.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn analyze_instance_crash(
    location: InstanceLocation,
    instance_id: String,
) -> Result<launcher_core::maintenance::CrashAnalysis, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.resolve()?;
        launcher_core::maintenance::analyze_instance_crash(&instance_id)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("崩溃分析任务失败：{error}"))?
}

#[tauri::command]
async fn export_instance(
    location: InstanceLocation,
    instance_id: String,
    destination: std::path::PathBuf,
) -> Result<launcher_core::maintenance::ExportInstanceReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_storage, _) = location.reserve(&instance_id)?;
        launcher_core::maintenance::export_instance(&instance_id, destination)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("实例导出任务失败：{error}"))?
}

#[tauri::command]
async fn list_loader_versions(
    loader: launcher_core::instance::GameLoader,
    game_version: String,
) -> Result<launcher_core::loaders::LoaderCatalog, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launcher_core::loaders::list_loader_versions(loader, &game_version)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("加载器目录任务失败：{error}"))?
}

#[tauri::command]
async fn install_modpack(
    app: tauri::AppHandle,
    state: tauri::State<'_, InstallTaskState>,
    task_id: Option<String>,
    expected_game_root: Option<std::path::PathBuf>,
    request: launcher_core::content::InstallModpackRequest,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let storage = hold_install_paths(expected_game_root.as_deref())?;
    let reset = state.begin(task_id.clone(), &request.name, "已有安装任务正在运行")?;
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let _storage = storage;
        let result = launcher_core::content::install_modpack_controlled(
            request,
            |progress| {
                reset.record(&progress);
                let _ = app.emit("install-progress", TaskProgress { task_id: task_id.as_deref(), progress });
            },
            || reset.control(),
        )
        .map_err(|error| error.to_string());
        match &result {
            Ok(_) => { notify_task(&app, "安装完成", "Minecraft 实例已安装完成"); }
            Err(_) if !matches!(reset.control(), launcher_core::installer::InstallControl::Cancelled) => { report_task_failure(&app, launcher_core::logs::FailureKind::Install); }
            _ => {}
        }
        result
    })
    .await;
    joined.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_instance(
    app: tauri::AppHandle,
    state: tauri::State<'_, InstallTaskState>,
    task_id: Option<String>,
    expected_game_root: Option<std::path::PathBuf>,
    request: launcher_core::installer::InstallInstanceRequest,
) -> Result<launcher_core::instance::InstanceConfig, String> {
    let storage = hold_install_paths(expected_game_root.as_deref())?;
    let reset = state.begin(task_id.clone(), &request.name, "已有安装任务正在运行")?;
    let joined = tauri::async_runtime::spawn_blocking(move || {
        let _storage = storage;
        let result = launcher_core::installer::install_instance_controlled(
            request,
            |progress| {
                reset.record(&progress);
                let _ = app.emit("install-progress", TaskProgress { task_id: task_id.as_deref(), progress });
            },
            || reset.control(),
        )
        .map_err(|error| error.to_string());
        match &result {
            Ok(_) => { notify_task(&app, "安装完成", "Minecraft 实例已安装完成"); }
            Err(_) if !matches!(reset.control(), launcher_core::installer::InstallControl::Cancelled) => { report_task_failure(&app, launcher_core::logs::FailureKind::Install); }
            _ => {}
        }
        result
    })
    .await;
    joined.map_err(|error| error.to_string())?
}

#[tauri::command]
fn get_install_snapshot(state: tauri::State<'_, InstallTaskState>) -> install_task::Snapshot {
    state.snapshot()
}

#[tauri::command]
fn get_install_status(state: tauri::State<'_, InstallTaskState>) -> &'static str {
    state.status()
}

#[tauri::command]
fn pause_install(state: tauri::State<'_, InstallTaskState>, task_id: Option<String>) -> Result<(), String> {
    state.apply(task_id.as_deref(), Action::Pause)
}

#[tauri::command]
fn resume_install(state: tauri::State<'_, InstallTaskState>, task_id: Option<String>) -> Result<(), String> {
    state.apply(task_id.as_deref(), Action::Resume)
}

#[tauri::command]
fn cancel_install(state: tauri::State<'_, InstallTaskState>, task_id: Option<String>) -> Result<(), String> {
    state.apply(task_id.as_deref(), Action::Cancel)
}

fn notify_task(app: &tauri::AppHandle, title: &str, body: &str) {
    if notifications::notify(app, title, body).is_err() {
        let _ = launcher_core::logs::append_launcher_log("warn", "系统通知发送失败，任务结果不受影响");
    }
}

fn report_task_failure(app: &tauri::AppHandle, kind: launcher_core::logs::FailureKind) {
    let (title, body) = match kind {
        launcher_core::logs::FailureKind::Launch => ("游戏启动失败", "请在 NaCL 中查看启动错误和本地日志"),
        launcher_core::logs::FailureKind::GameExit => ("游戏异常退出", "请在 NaCL 中查看游戏日志"),
        launcher_core::logs::FailureKind::Install => ("安装失败", "请在 NaCL 中查看安装错误"),
    };
    if launcher_core::logs::record_failure_diagnostic(kind).is_err() {
        let _ = launcher_core::logs::append_launcher_log("warn", "自动诊断写入失败，原任务错误保持不变");
    }
    notify_task(app, title, body);
}

#[tauri::command]
fn open_directory(
    target: launcher_core::system::DirectoryTarget,
    instance_id: Option<String>,
    location: Option<InstanceLocation>,
) -> Result<std::path::PathBuf, String> {
    let _guard = match target {
        launcher_core::system::DirectoryTarget::Instance => {
            Some(location.ok_or("缺少实例目录，请重新打开启动器")?.resolve()?)
        }
        _ => None,
    };
    launcher_core::system::open_directory(target, instance_id).map_err(|error| error.to_string())
}

#[tauri::command]
fn complete_startup(
    app: tauri::AppHandle,
    state: tauri::State<'_, StartupState>,
) -> Result<(), String> {
    if state.0.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    reveal_main_window(&app)
}

fn reveal_main_window(app: &tauri::AppHandle) -> Result<(), String> {
    let main = app
        .get_webview_window("main")
        .ok_or_else(|| "主窗口不可用".to_string())?;
    main.show().map_err(|error| error.to_string())?;
    main.set_focus().map_err(|error| error.to_string())?;
    if let Some(splash) = app.get_webview_window("splash") {
        splash.close().map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(InstallTaskState::default())
        .manage(ContentTaskState::default())
        .manage(GameTaskState::default())
        .manage(AuthTaskState::default())
        .manage(StartupState::default())
        .manage(UpdateCheckState::default())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .on_window_event(window_behavior::handle_event)
        .on_page_load(|webview, payload| {
            if webview.label() == "splash"
                && payload.event() == tauri::webview::PageLoadEvent::Finished
                && !webview.state::<StartupState>().0.load(Ordering::SeqCst)
            {
                let _ = webview.window().show();
            }
        })
        .setup(|app| {
            #[cfg(target_os = "windows")]
            if let Some(main) = app.get_webview_window("main") {
                main.with_webview(|webview| {
                    if let Err(error) = configure_edit_menu(&webview) {
                        let _ = launcher_core::logs::append_launcher_log(
                            "warn",
                            &format!("无法配置文本编辑菜单：{error}"),
                        );
                    }
                })?;
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(12));
                let state = handle.state::<StartupState>();
                if !state.0.swap(true, Ordering::SeqCst) {
                    let _ = reveal_main_window(&handle);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap_app,
            check_launcher_updates,
            acknowledge_launcher_update,
            analyze_instance_crash,
            cancel_install,
            check_content_updates,
            clean_temporary_downloads,
            clear_old_logs,
            complete_startup,
            create_instance,
            delete_instance,
            list_deleted_instances,
            restore_instance,
            permanently_delete_instance,
            delete_log,
            detect_java_runtimes,
            diagnostics,
            change_instance_layout,
            duplicate_instance,
            export_instance,
            get_offline_profile,
            get_microsoft_account,
            get_install_status,
            get_install_snapshot,
            inspect_java_runtime,
            install_managed_java,
            install_instance,
            install_modpack,
            install_content,
            import_local_content,
            game_exit_result,
            is_game_running,
            launch_game,
            launch_preflight,
            login_microsoft,
            list_instances,
            list_loader_versions,
            list_content_versions,
            list_instance_content,
            list_instance_worlds,
            list_logs,
            load_version_catalog,
            memory_report,
            open_directory,
            pause_install,
            read_log,
            remove_content,
            remove_content_batch,
            repair_instance,
            resume_install,
            save_offline_profile,
            logout_microsoft,
            select_instance,
            search_content,
            scan_instance_files,
            set_theme,
            set_content_enabled,
            set_content_enabled_batch,
            storage_report,
            update_instance,
            update_content_batch,
            update_download_settings,
            update_storage_paths,
            read_storage_path_configuration,
            discover_game_versions,
            import_game_version,
            update_settings
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
fn configure_edit_menu(webview: &tauri::webview::PlatformWebview) -> windows_core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_11;
    use webview2_com::{take_pwstr, ContextMenuRequestedEventHandler};
    use windows_core::{Interface, PWSTR};

    // Tauri calls this on the thread that owns the WebView2 controller.
    unsafe {
        let core: ICoreWebView2_11 = webview.controller().CoreWebView2()?.cast()?;
        let handler = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let items = args.MenuItems()?;
            let mut count = 0;
            items.Count(&mut count)?;
            for index in (0..count).rev() {
                let item = items.GetValueAtIndex(index)?;
                let mut name = PWSTR::null();
                item.Name(&mut name)?;
                if !matches!(
                    take_pwstr(name).as_str(),
                    "undo" | "redo" | "cut" | "copy" | "paste" | "pasteAndMatchStyle" | "selectAll"
                ) {
                    items.RemoveValueAtIndex(index)?;
                }
            }
            Ok(())
        }));
        core.add_ContextMenuRequested(&handler, &mut 0)?;
    }
    Ok(())
}

use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};



#[derive(Default)]
struct ContentTaskState(Arc<Mutex<HashMap<String, ContentTask>>>);

struct ContentTask {
    root: std::path::PathBuf,
    _lock: std::fs::File,
}

struct ContentTaskReset {
    _storage: instance_location::InstanceLease,
    tasks: Arc<Mutex<HashMap<String, ContentTask>>>,
    instance_id: String,
}

impl Drop for ContentTaskReset {
    fn drop(&mut self) {
        release_content_task(&self.tasks, &self.instance_id);
    }
}

fn hold_storage_paths() -> Result<std::fs::File, String> {
    launcher_core::data::hold_storage_paths().map_err(|error| error.to_string())
}

fn hold_install_paths(expected: Option<&std::path::Path>) -> Result<Vec<std::fs::File>, String> {
    let guard = hold_storage_paths()?;
    let paths = launcher_core::data::AppPaths::resolve().map_err(|error| error.to_string())?;
    if let Some(expected) = expected {
        let actual = paths.minecraft_root.canonicalize().map_err(|error| error.to_string())?;
        if expected.canonicalize().ok().as_ref() != Some(&actual) {
            return Err("活动游戏目录已更改，请重新打开启动器，核对目录后再安装".into());
        }
    }
    let mut guards = launcher_core::data::lock_install_directories(&paths).map_err(|error| error.to_string())?;
    guards.push(guard);
    Ok(guards)
}

fn acquire_content_task(
    state: &ContentTaskState,
    instance_id: &str,
    location: InstanceLocation,
) -> Result<ContentTaskReset, String> {
    let (storage, paths) = location.reserve(instance_id)?;
    let tasks = Arc::clone(&state.0);
    {
        let mut active = tasks.lock().map_err(|_| "内容任务状态不可用".to_string())?;
        let instance = launcher_core::instance::list_instances_in(&paths)
            .map_err(|error| error.to_string())?.into_iter()
            .find(|instance| instance.id == instance_id).ok_or("找不到实例")?;
        let root = instance.game_path(&paths).map_err(|error| error.to_string())?;
        reserve_content_task_locked(&mut active, instance_id, &root)?;
    }
    Ok(ContentTaskReset { tasks, instance_id: instance_id.to_owned(), _storage: storage })
}

#[cfg(test)]
fn reserve_content_task(state: &ContentTaskState, instance_id: &str, root: &std::path::Path) -> Result<Arc<Mutex<HashMap<String, ContentTask>>>, String> {
    let tasks = Arc::clone(&state.0);
    {
        let mut active = tasks.lock().map_err(|_| "内容任务状态不可用".to_string())?;
        reserve_content_task_locked(&mut active, instance_id, root)?;
    }
    Ok(tasks)
}

fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    { metadata.file_type().is_symlink() }
}

fn reserve_content_task_locked(active: &mut HashMap<String, ContentTask>, instance_id: &str, root: &std::path::Path) -> Result<(), String> {
    let root = root.canonicalize().map_err(|error| format!("无法读取游戏目录：{error}"))?;
    if active.contains_key(instance_id) || active.values().any(|task| task.root == root) {
        return Err("该游戏目录已有内容任务正在运行".into());
    }
    let directory = root.join(".nacl");
    match std::fs::create_dir(&directory) {
        Ok(()) => {},
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
        Err(error) => return Err(format!("无法创建内容任务目录：{error}")),
    }
    let metadata = std::fs::symlink_metadata(&directory).map_err(|error| error.to_string())?;
    if !metadata.is_dir() || is_reparse(&metadata) { return Err("内容任务目录不是普通目录".into()); }
    let lock_path = directory.join(".content-task.lock");
    if let Ok(metadata) = std::fs::symlink_metadata(&lock_path) {
        if !metadata.is_file() || is_reparse(&metadata) { return Err("内容任务锁不是普通文件".into()); }
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000).share_mode(0x0000_0001 | 0x0000_0002);
    }
    let lock = options.open(&lock_path).map_err(|error| format!("无法打开内容任务锁：{error}"))?;
    let metadata = lock.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || is_reparse(&metadata) { return Err("内容任务锁不是普通文件".into()); }
    lock.try_lock().map_err(|error| format!("游戏目录正在被其他内容任务使用：{error}"))?;
    active.insert(instance_id.to_string(), ContentTask { root, _lock: lock });
    Ok(())
}

fn release_content_task(tasks: &Arc<Mutex<HashMap<String, ContentTask>>>, instance_id: &str) {
    if let Ok(mut active) = tasks.lock() {
        active.remove(instance_id);
    }
}



#[derive(Default)]
struct GameTaskState(Arc<Mutex<GameProcesses>>);

#[derive(Default)]
struct GameProcesses {
    active: HashSet<String>,
    last_exits: HashMap<String, GameExited>,
}

impl GameProcesses {
    fn reserve_launch(&mut self, id: &str) -> bool {
        if !self.active.insert(id.to_owned()) {
            return false;
        }
        self.last_exits.remove(id);
        true
    }

    fn finish(&mut self, exit: &GameExited) {
        self.active.remove(&exit.instance_id);
        self.last_exits.insert(exit.instance_id.clone(), exit.clone());
    }
}

#[derive(Default)]
struct AuthTaskState(Arc<AtomicBool>);

struct AuthTaskReset(Arc<AtomicBool>);

#[derive(Default)]
struct StartupState(AtomicBool);

#[derive(Default)]
struct UpdateCheckState {
    started: AtomicBool,
    offered_version: Mutex<Option<String>>,
}

impl Drop for AuthTaskReset {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::InstallTaskState;

    #[test]
    fn polling_observes_the_exit_until_the_same_instance_launches_again() {
        let mut games = super::GameProcesses::default();
        assert!(games.reserve_launch("first"));
        assert!(!games.reserve_launch("first"));
        let exit = super::GameExited {
            instance_id: "first".into(),
            process_id: 24,
            started_epoch_ms: 1200,
            exit_code: Some(1),
        };
        games.finish(&exit);
        assert!(games.active.is_empty());
        assert!(games.reserve_launch("other"));
        let recorded = games.last_exits.get("first").unwrap();
        assert_eq!((recorded.process_id, recorded.started_epoch_ms, recorded.exit_code), (24, 1200, Some(1)));
        assert!(games.reserve_launch("first"));
        assert!(!games.last_exits.contains_key("first"));
    }

    #[test]
    fn content_tasks_lock_game_directory_across_instances_and_states() {
        let path = std::env::temp_dir().join(format!("nacl-content-test-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let first = path.join("first");
        let second = path.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let state = super::ContentTaskState::default();
        let other_process = super::ContentTaskState::default();
        let tasks = super::reserve_content_task(&state, "one", &first).unwrap();
        assert!(super::reserve_content_task(&state, "two", &first).is_err());
        assert!(super::reserve_content_task(&other_process, "three", &first).is_err());
        let different = super::reserve_content_task(&state, "two", &second).unwrap();
        super::release_content_task(&different, "two");
        super::release_content_task(&tasks, "one");
        let acquired = super::reserve_content_task(&other_process, "three", &first).unwrap();
        super::release_content_task(&acquired, "three");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn content_task_blocks_root_switch_in_another_process() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        std::fs::write(root.join("nacl-task-fixture"), "isolated storage task test").unwrap();
        run_storage_test_child("task", root);
    }

    fn run_storage_test_child(role: &str, root: &std::path::Path) {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "tests::storage_task_child"])
            .current_dir(root)
            .env("NACL_TEST_ROOT_SWITCH_ROLE", role)
            .env("APPDATA", root.join("roaming")).env("LOCALAPPDATA", root.join("local"))
            .output().unwrap();
        assert!(child.status.success(), "{} {}", String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr));
    }

    #[test]
    #[ignore = "child process for the isolated storage task test"]
    fn storage_task_child() {
        use launcher_core::{data, instance};
        use std::{env, path::PathBuf};

        let root = env::current_dir().unwrap();
        if std::fs::read(root.join("nacl-task-fixture")).as_deref().ok() != Some(b"isolated storage task test") {
            return;
        }
        assert_eq!(PathBuf::from(env::var_os("APPDATA").unwrap()), root.join("roaming"));
        assert_eq!(PathBuf::from(env::var_os("LOCALAPPDATA").unwrap()), root.join("local"));
        let role = env::var("NACL_TEST_ROOT_SWITCH_ROLE").unwrap();
        assert!(matches!(role.as_str(), "task" | "busy" | "idle" | "install-busy"));
        if role == "install-busy" {
            assert!(super::hold_install_paths(None).is_err(), "overlapping installs accepted");
            return;
        }
        let candidate = root.join("second");
        let mut settings = data::read_storage_path_configuration().unwrap().storage_paths;
        if role == "task" {
            let first = root.join("first");
            settings.active_game_directory = Some(first.clone());
            settings.game_directories = vec![data::GameDirectory { path: first, legacy_instances_directory: None }];
            settings.cache_directory = Some(root.join("cache"));
            data::update_storage_paths(settings).unwrap();
            let instance = instance::create_instance(instance::CreateInstanceRequest {
                name: "Content test".into(), game_version: "1.21.1".into(),
            }).unwrap();
            let paths = data::AppPaths::resolve().unwrap();
            let location = || serde_json::from_value(serde_json::json!({
                "minecraftRoot": paths.minecraft_root,
                "instancesDir": paths.instances_dir,
            })).unwrap();
            let state = super::ContentTaskState::default();
            let task = super::acquire_content_task(&state, &instance.id, location()).unwrap();
            run_storage_test_child("busy", &root);
            drop(task);
            run_storage_test_child("idle", &root);
            let stale = super::acquire_content_task(&state, &instance.id, location());
            assert!(matches!(stale, Err(message) if message.contains("目录已更改")));
            assert!(super::hold_install_paths(Some(&root.join("first"))).is_err());
            let install = super::hold_install_paths(Some(&candidate)).unwrap();
            run_storage_test_child("install-busy", &root);
            drop(install);
            assert!(super::hold_install_paths(Some(&candidate)).is_ok());
            return;
        }
        let paths = data::AppPaths::resolve().unwrap();
        let current = instance::list_instances_in(&paths).unwrap().pop().unwrap();
        let record = data::lock_instance_record(&paths, &current.id);
        if role == "busy" {
            assert!(matches!(record, Err(data::DataError::InstanceBusy)));
            let location = serde_json::from_value(serde_json::json!({
                "minecraftRoot": paths.minecraft_root,
                "instancesDir": paths.instances_dir,
            })).unwrap();
            assert!(super::delete_instance(location, current.id).is_err());
            assert_eq!(instance::list_instances_in(&paths).unwrap().len(), 1);
        } else {
            drop(record.expect("instance lock should be released after the task"));
        }
        let original = settings.clone();
        settings.game_directories.push(data::GameDirectory { path: candidate.clone(), legacy_instances_directory: None });
        settings.active_game_directory = Some(candidate.clone());
        let result = data::update_storage_paths_if_unchanged(settings, Some(original.clone()));
        if role == "busy" {
            assert!(result.is_err(), "another process switched roots during a content task");
            assert_eq!(data::read_storage_path_configuration().unwrap().storage_paths, original);
            assert!(!candidate.exists());
        } else {
            assert_eq!(result.unwrap().paths.minecraft_root, candidate);
        }
    }


    #[test]
    fn install_state_resets_after_normal_exit() {
        let state = InstallTaskState::default();
        {
            let _reset = state.begin(None, "", "busy").unwrap();
        }
        assert_eq!(state.status(), "idle");
    }

    #[test]
    fn install_state_resets_during_panic_unwind() {
        let state = InstallTaskState::default();
        let unwind_state = state.clone();
        let _ = std::panic::catch_unwind(move || {
            let _reset = unwind_state.begin(None, "", "busy").unwrap();
            panic!("simulated installer panic");
        });
        assert_eq!(state.status(), "idle");
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct GameExited {
    instance_id: String,
    process_id: u32,
    started_epoch_ms: u128,
    exit_code: Option<i32>,
}
