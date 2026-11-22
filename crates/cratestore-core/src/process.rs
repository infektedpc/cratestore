//! Process manager: launch installed apps via `rustpack run`,
//! track the child PID, and kill the whole process group on Close.
//!
//! Children are spawned in their own process group (`setsid`), so
//! killing the group kills the app and anything it spawned.

use std::collections::HashMap;
use std::process::{Child, Command};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

/// Tracks running apps by app id.
pub struct ProcessManager {
    children: HashMap<String, Child>,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessManager {
    pub fn new() -> Self {
        Self { children: HashMap::new() }
    }

    /// Is this app currently running (child not yet exited)?
    pub fn is_running(&mut self, app_id: &str) -> bool {
        match self.children.get_mut(app_id) {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                _ => {
                    self.children.remove(app_id);
                    false
                }
            },
            None => false,
        }
    }

    /// Launch an app via `rustpack run <app-id>`. Returns the child PID.
    /// The child runs in its own process group.
    pub fn launch(
        &mut self,
        rustpack_binary: &std::path::Path,
        app_id: &str,
    ) -> Result<u32, String> {
        if self.is_running(app_id) {
            return Err(format!("{app_id} is already running"));
        }
        let mut cmd = Command::new(rustpack_binary);
        cmd.arg("run").arg(app_id);
        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                // New session + process group; the child becomes its leader.
                libc::setsid();
                Ok(())
            });
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("cannot launch {app_id}: {e}"))?;
        let pid = child.id();
        self.children.insert(app_id.to_string(), child);
        Ok(pid)
    }

    /// Kill the whole process group for a running app, then reap the
    /// child. Returns true if a process was killed.
    pub fn kill(&mut self, app_id: &str) -> bool {
        let Some(mut child) = self.children.remove(app_id) else {
            return false;
        };
        let pid = child.id() as i32;
        #[cfg(unix)]
        unsafe {
            // Negative pid = whole process group (child is its leader).
            libc::killpg(pid, libc::SIGKILL);
        }
        // Reap; ignore errors (already dead is fine).
        let _ = child.wait();
        // Also try a plain kill in case killpg was unavailable.
        let _ = child.kill();
        let _ = child.wait();
        true
    }

    /// Kill every tracked app.
    pub fn kill_all(&mut self) {
        let ids: Vec<String> = self.children.keys().cloned().collect();
        for id in ids {
            self.kill(&id);
        }
    }

    pub fn running_count(&self) -> usize {
        self.children.len()
    }
}

impl Drop for ProcessManager {
    fn drop(&mut self) {
        self.kill_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_sleep_then_kill_confirms_gone() {
        let mut pm = ProcessManager::new();
        // Spawn `sleep 30` directly through a shim: launch() goes via
        // rustpack, so here we exercise the group-kill path with a raw
        // child by inserting it through launch-like mechanics.
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let child = cmd.spawn().unwrap();
        let pid = child.id();
        pm.children.insert("test-sleep".to_string(), child);
        assert!(pm.is_running("test-sleep"));
        assert!(pm.kill("test-sleep"));
        assert!(!pm.is_running("test-sleep"));
        // The process must really be gone.
        let gone = unsafe { libc::kill(pid as i32, 0) != 0 };
        assert!(gone, "sleep process {pid} should be dead after kill");
    }

    #[test]
    fn kill_unknown_app_is_noop() {
        let mut pm = ProcessManager::new();
        assert!(!pm.kill("io.crates.nope"));
        assert!(!pm.is_running("io.crates.nope"));
    }

    #[test]
    fn exited_child_is_not_running() {
        let mut pm = ProcessManager::new();
        let child = Command::new("true").spawn().unwrap();
        pm.children.insert("test-true".to_string(), child);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!pm.is_running("test-true"));
    }

    #[test]
    fn launch_missing_binary_fails_cleanly() {
        let mut pm = ProcessManager::new();
        let res = pm.launch(std::path::Path::new("/nonexistent/rustpack"), "io.crates.x");
        assert!(res.is_err());
        assert!(res.unwrap_err().contains("cannot launch"));
    }

    #[test]
    fn kill_all_empties() {
        let mut pm = ProcessManager::new();
        for name in ["a", "b"] {
            let child = Command::new("sleep").arg("30").spawn().unwrap();
            pm.children.insert(name.to_string(), child);
        }
        assert_eq!(pm.running_count(), 2);
        pm.kill_all();
        assert_eq!(pm.running_count(), 0);
    }
}
