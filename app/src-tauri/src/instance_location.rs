use launcher_core::data::AppPaths;
use serde::Deserialize;
use std::path::PathBuf;

/// Snapshot of the directories that supplied the visible instance list.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstanceLocation {
    minecraft_root: PathBuf,
    instances_dir: PathBuf,
}

pub(crate) struct InstanceLease {
    _record: std::fs::File,
    _storage: std::fs::File,
}

impl InstanceLocation {
    pub(crate) fn reserve(self, id: &str) -> Result<(InstanceLease, AppPaths), String> {
        let (storage, paths) = self.resolve()?;
        let record = launcher_core::data::lock_instance_record(&paths, id)
            .map_err(|error| error.to_string())?;
        let lease = InstanceLease {
            _record: record,
            _storage: storage,
        };
        Ok((lease, paths))
    }

    pub(crate) fn resolve(self) -> Result<(std::fs::File, AppPaths), String> {
        let storage = super::hold_storage_paths()?;
        let paths = AppPaths::resolve().map_err(|error| error.to_string())?;
        self.check(&paths)?;
        paths.initialize().map_err(|error| error.to_string())?;
        Ok((storage, paths))
    }

    fn check(&self, paths: &AppPaths) -> Result<(), String> {
        if self.minecraft_root != paths.minecraft_root || self.instances_dir != paths.instances_dir {
            return Err("活动游戏目录或实例目录已更改，请重新打开启动器并核对当前实例".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_game_and_record_directories_must_match() {
        let paths = AppPaths::from_roots("roaming".into(), "local".into());
        let mut location = InstanceLocation {
            minecraft_root: paths.minecraft_root.clone(),
            instances_dir: paths.instances_dir.clone(),
        };
        assert!(location.check(&paths).is_ok());
        location.instances_dir.push("other");
        assert!(location.check(&paths).is_err());
        location.instances_dir = paths.instances_dir.clone();
        location.minecraft_root.push("other");
        assert!(location.check(&paths).is_err());
    }

    #[test]
    fn missing_record_directory_does_not_default_to_the_current_one() {
        let partial = serde_json::json!({ "minecraftRoot": "game-a" });
        assert!(serde_json::from_value::<InstanceLocation>(partial).is_err());
    }
}
