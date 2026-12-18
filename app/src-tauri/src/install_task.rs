use launcher_core::installer::{InstallControl, InstallProgress};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc, Mutex,
};

const RUNNING: u8 = 1;
const PAUSED: u8 = 2;
const CANCELLING: u8 = 3;
const EXCLUSIVE: u8 = 4;

#[derive(Default, Clone)]
pub(super) struct InstallTaskState(Arc<Mutex<Option<ActiveTask>>>);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    pub status: &'static str,
    pub task_id: Option<String>,
    pub name: String,
    pub progress: Option<InstallProgress>,
}

struct ActiveTask {
    name: String,
    progress: Option<InstallProgress>,
    id: Option<String>,
    status: Arc<AtomicU8>,
}

pub(super) struct InstallTaskReset {
    owner: InstallTaskState,
    status: Arc<AtomicU8>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TaskProgress<'a> {
    pub task_id: Option<&'a str>,
    #[serde(flatten)]
    pub progress: InstallProgress,
}

pub(super) enum Action {
    Pause,
    Resume,
    Cancel,
}

impl InstallTaskState {
    pub fn begin(
        &self,
        id: Option<String>,
        name: &str,
        busy: &str,
    ) -> Result<InstallTaskReset, String> {
        self.reserve(id, name, RUNNING, busy)
    }

    pub fn exclusive(&self, busy: &str) -> Result<InstallTaskReset, String> {
        self.reserve(None, "", EXCLUSIVE, busy)
    }

    fn reserve(
        &self,
        id: Option<String>,
        name: &str,
        initial: u8,
        busy: &str,
    ) -> Result<InstallTaskReset, String> {
        let mut slot = self.0.lock().map_err(|_| "安装任务状态不可用")?;
        if slot.is_some() {
            return Err(busy.to_owned());
        }
        let status = Arc::new(AtomicU8::new(initial));
        *slot = Some(ActiveTask {
            id,
            name: name.to_owned(),
            progress: None,
            status: Arc::clone(&status),
        });
        Ok(InstallTaskReset {
            owner: self.clone(),
            status,
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        let slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let status = match slot.as_ref().map(|task| task.status.load(Ordering::SeqCst)) {
            Some(RUNNING) => "installing",
            Some(PAUSED) => "paused",
            Some(CANCELLING) => "cancelling",
            _ => "idle",
        };
        Snapshot {
            status,
            name: slot
                .as_ref()
                .map(|task| task.name.clone())
                .unwrap_or_default(),
            progress: slot.as_ref().and_then(|task| task.progress.clone()),
            task_id: slot.as_ref().and_then(|task| task.id.clone()),
        }
    }

    pub fn status(&self) -> &'static str {
        self.snapshot().status
    }

    // Validate ownership and change state under the same lock as completion.
    // The download loop only needs a cheap atomic read on its own task.
    pub fn apply(&self, id: Option<&str>, action: Action) -> Result<(), String> {
        let slot = self.0.lock().map_err(|_| "安装任务状态不可用")?;
        let task = slot
            .as_ref()
            .filter(|task| task.id.as_deref() == id)
            .ok_or("原安装任务已结束，请刷新任务列表")?;
        let current = task.status.load(Ordering::SeqCst);
        let next = match (action, current) {
            (Action::Pause, RUNNING) => PAUSED,
            (Action::Resume, PAUSED) => RUNNING,
            (Action::Cancel, RUNNING | PAUSED) => CANCELLING,
            (Action::Pause, _) => return Err("当前安装任务无法暂停".into()),
            (Action::Resume, _) => return Err("当前安装任务没有暂停".into()),
            (Action::Cancel, _) => return Err("当前没有可取消的安装任务".into()),
        };
        task.status.store(next, Ordering::SeqCst);
        Ok(())
    }
}

impl InstallTaskReset {
    pub fn record(&self, progress: &InstallProgress) {
        let mut slot = self.owner.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(task) = slot.as_mut() {
            task.progress = Some(progress.clone());
        }
    }

    pub fn control(&self) -> InstallControl {
        match self.status.load(Ordering::SeqCst) {
            PAUSED => InstallControl::Paused,
            CANCELLING => InstallControl::Cancelled,
            _ => InstallControl::Running,
        }
    }
}

impl Drop for InstallTaskReset {
    fn drop(&mut self) {
        *self.owner.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_controls_cannot_cancel_or_pause_the_next_install() {
        let state = InstallTaskState::default();
        let first = state.begin(Some("a".into()), "test", "busy").unwrap();
        assert!(state.exclusive("busy").is_err());
        state.apply(Some("a"), Action::Pause).unwrap();
        assert!(matches!(first.control(), InstallControl::Paused));
        state.apply(Some("a"), Action::Resume).unwrap();
        drop(first);
        assert!(state.apply(Some("a"), Action::Cancel).is_err());
        assert_eq!(state.status(), "idle");
        let next = state.begin(Some("b".into()), "test", "busy").unwrap();
        assert_eq!(state.snapshot().task_id.as_deref(), Some("b"));
        for action in [Action::Pause, Action::Resume, Action::Cancel] {
            assert!(state.apply(Some("a"), action).is_err());
        }
        assert!(state.apply(None, Action::Cancel).is_err());
        assert!(matches!(next.control(), InstallControl::Running));
        state.apply(Some("b"), Action::Pause).unwrap();
        state.apply(Some("b"), Action::Cancel).unwrap();
        assert!(state.apply(Some("b"), Action::Resume).is_err());
        assert!(matches!(next.control(), InstallControl::Cancelled));
        assert!(state.begin(None, "test", "busy").is_err());
    }

    #[test]
    fn maintenance_reservation_excludes_install_and_controls() {
        let state = InstallTaskState::default();
        let guard = state.exclusive("busy").unwrap();
        assert!(state.begin(None, "test", "busy").is_err());
        assert!(state.apply(None, Action::Cancel).is_err());
        drop(guard);
        let _next = state.begin(None, "test", "busy").unwrap();
        state.apply(None, Action::Cancel).unwrap();
        assert_eq!(state.status(), "cancelling");
    }
}
