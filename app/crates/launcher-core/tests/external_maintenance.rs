use launcher_core::{data::AppPaths, game_directory::GameDirectoryChoice, instance, maintenance};

fn external_fixture(layout: GameDirectoryChoice) -> (tempfile::TempDir, AppPaths, instance::InstanceConfig) {
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_installation_roots(root.path().join("roaming"), root.path().join("local"), root.path().join("app"));
    paths.initialize().unwrap();
    let version = paths.minecraft_root.join("versions").join("Existing");
    std::fs::create_dir_all(&version).unwrap();
    std::fs::write(version.join("Existing.json"), serde_json::to_vec(&serde_json::json!({
        "id": "1.21.1", "mainClass": "net.minecraft.client.main.Main", "libraries": [],
        "assetIndex": {"id":"fixture", "url":"https://example.invalid/assets", "size":0, "sha1":""},
        "minecraftArguments": "--username ${auth_player_name}",
        "downloads": {"client": {"url":"https://example.invalid/client", "size":0, "sha1":""}}
    })).unwrap()).unwrap();
    std::fs::write(version.join("Existing.jar"), b"synthetic client fixture, not a real game").unwrap();
    let instance = instance::import_game_version_in(&paths, "Existing".into(), layout).unwrap();
    (root, paths, instance)
}

#[test]
fn shared_external_directory_cannot_export_other_versions_and_shared_data() {
    let (root, paths, instance) = external_fixture(GameDirectoryChoice::Root);
    let output = root.path().join("export.zip");
    let error = maintenance::export_instance_in(&paths, &instance.id, output.clone()).unwrap_err();
    assert!(error.to_string().contains("共享游戏目录"));
    assert!(!output.exists());
    assert!(paths.minecraft_root.join("versions/Existing/Existing.json").is_file());
}

#[test]
fn external_shared_scan_reads_metadata_from_the_version_directory() {
    let (_root, paths, instance) = external_fixture(GameDirectoryChoice::Root);
    let report = maintenance::scan_instance_files_in(&paths, &instance).unwrap();
    assert!(!report.issues.iter().any(|issue| issue.category == "metadata"));
    assert!(report.issues.iter().any(|issue| issue.category == "asset-index" && issue.state == "missing"));
}

#[test]
fn concurrent_exports_preserve_the_first_completed_archive() {
    let (root, paths, instance) = external_fixture(GameDirectoryChoice::Version);
    let output = root.path().join("shared.zip");
    let start = std::sync::Barrier::new(4);
    let results = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4).map(|_| scope.spawn(|| {
            start.wait();
            maintenance::export_instance_in(&paths, &instance.id, output.clone())
        })).collect();
        workers.into_iter().map(|worker| worker.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    for error in results.into_iter().filter_map(Result::err) {
        assert!(matches!(error, maintenance::MaintenanceError::DestinationExists(path) if path == output));
    }
    let before = std::fs::read(&output).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&before)).unwrap();
    assert!(archive.by_name("export-manifest.json").is_ok());
    assert!(maintenance::export_instance_in(&paths, &instance.id, output.clone()).is_err());
    assert_eq!(std::fs::read(output).unwrap(), before);
}
