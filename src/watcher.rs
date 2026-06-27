use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEvent {
    None,
    Changed,
    Unchanged,
}

pub struct FileWatch {
    enabled: bool,
    last_mtime: SystemTime,
    debounce_until: Option<Instant>,
    pending_mtime: Option<SystemTime>,
    /// Mtime we reported via `Changed` but the consumer has not acknowledged yet.
    notified_mtime: Option<SystemTime>,
}

impl FileWatch {
    pub fn new(path: &Path, enabled: bool) -> Self {
        Self {
            enabled,
            last_mtime: file_mtime(path),
            debounce_until: None,
            pending_mtime: None,
            notified_mtime: None,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.debounce_until = None;
        self.pending_mtime = None;
        self.notified_mtime = None;
    }

    pub fn has_unacknowledged_change(&self) -> bool {
        self.notified_mtime.is_some()
    }

    pub fn note_write(&mut self, path: &Path) {
        self.last_mtime = file_mtime(path);
        self.debounce_until = None;
        self.pending_mtime = None;
        self.notified_mtime = None;
    }

    pub fn poll(&mut self, path: &Path) -> WatchEvent {
        if !self.enabled {
            return WatchEvent::None;
        }

        let mtime = file_mtime(path);
        if self.notified_mtime == Some(mtime) {
            return WatchEvent::Unchanged;
        }

        if mtime <= self.last_mtime {
            self.debounce_until = None;
            self.pending_mtime = None;
            return WatchEvent::Unchanged;
        }

        let now = Instant::now();
        if self.pending_mtime != Some(mtime) {
            self.pending_mtime = Some(mtime);
            self.debounce_until = Some(now + DEBOUNCE);
            return WatchEvent::Unchanged;
        }

        if let Some(deadline) = self.debounce_until
            && now < deadline {
                return WatchEvent::Unchanged;
            }

        self.notified_mtime = Some(mtime);
        self.debounce_until = None;
        self.pending_mtime = None;
        WatchEvent::Changed
    }
}

fn file_mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::thread;

    fn temp_yaml(name: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(name);
        path
    }

    /// Linux CI filesystems may use 1s mtime resolution.
    fn wait_for_mtime_tick() {
        thread::sleep(Duration::from_secs(1));
    }

    #[test]
    fn disabled_watcher_never_reports_changed() {
        let path = temp_yaml("rtime_watch_disabled.yaml");
        fs::write(&path, "notes: []\n").unwrap();

        let mut watch = FileWatch::new(&path, false);
        fs::write(&path, "notes: [\"updated\"]\n").unwrap();
        assert_eq!(watch.poll(&path), WatchEvent::None);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn note_write_prevents_immediate_changed() {
        let path = temp_yaml("rtime_watch_note_write.yaml");
        fs::write(&path, "notes: []\n").unwrap();

        let mut watch = FileWatch::new(&path, true);
        fs::write(&path, "notes: [\"first\"]\n").unwrap();
        watch.note_write(&path);

        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn debounce_emits_single_changed_after_stable_mtime() {
        let path = temp_yaml("rtime_watch_debounce.yaml");
        fs::write(&path, "notes: []\n").unwrap();
        wait_for_mtime_tick();

        let mut watch = FileWatch::new(&path, true);
        fs::write(&path, "notes: [\"v1\"]\n").unwrap();
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        fs::write(&path, "notes: [\"v2\"]\n").unwrap();
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        thread::sleep(DEBOUNCE + Duration::from_millis(50));
        assert_eq!(watch.poll(&path), WatchEvent::Changed);
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn detects_external_change_after_debounce() {
        let path = temp_yaml("rtime_watch_external.yaml");
        fs::write(&path, "notes: []\n").unwrap();
        wait_for_mtime_tick();

        let mut watch = FileWatch::new(&path, true);
        fs::write(&path, "notes: [\"external\"]\n").unwrap();
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        thread::sleep(DEBOUNCE + Duration::from_millis(50));
        assert_eq!(watch.poll(&path), WatchEvent::Changed);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn changed_is_not_acknowledged_until_note_write() {
        let path = temp_yaml("rtime_watch_ack.yaml");
        fs::write(&path, "notes: []\n").unwrap();
        wait_for_mtime_tick();

        let mut watch = FileWatch::new(&path, true);
        fs::write(&path, "notes: [\"pending\"]\n").unwrap();
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        thread::sleep(DEBOUNCE + Duration::from_millis(50));
        assert_eq!(watch.poll(&path), WatchEvent::Changed);
        assert!(watch.has_unacknowledged_change());
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        watch.note_write(&path);
        assert!(!watch.has_unacknowledged_change());
        assert_eq!(watch.poll(&path), WatchEvent::Unchanged);

        let _ = fs::remove_file(&path);
    }
}
