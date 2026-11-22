//! Install state machine: NotInstalled -> Installing -> Installed /
//! Failed(msg). The UI reads this per crate card; install/uninstall
//! transitions go through here so the GUI can never show an Install
//! button for an installed app or a Launch button for a missing one.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallState {
    NotInstalled,
    Installing { progress: String },
    Installed,
    Failed { message: String },
}

impl InstallState {
    pub fn is_installed(&self) -> bool {
        matches!(self, InstallState::Installed)
    }

    pub fn is_installing(&self) -> bool {
        matches!(self, InstallState::Installing { .. })
    }

    pub fn start_install(&mut self) -> Result<(), String> {
        match self {
            InstallState::NotInstalled | InstallState::Failed { .. } => {
                *self = InstallState::Installing { progress: "Starting install…".into() };
                Ok(())
            }
            InstallState::Installing { .. } => Err("already installing".into()),
            InstallState::Installed => Err("already installed".into()),
        }
    }

    pub fn report_progress(&mut self, line: &str) {
        if let InstallState::Installing { progress } = self {
            *progress = line.to_string();
        }
    }

    pub fn finish_install(&mut self) -> Result<(), String> {
        match self {
            InstallState::Installing { .. } => {
                *self = InstallState::Installed;
                Ok(())
            }
            other => Err(format!("cannot finish install from state {other:?}")),
        }
    }

    pub fn fail_install(&mut self, message: String) -> Result<(), String> {
        match self {
            InstallState::Installing { .. } => {
                *self = InstallState::Failed { message };
                Ok(())
            }
            other => Err(format!("cannot fail install from state {other:?}")),
        }
    }

    pub fn mark_uninstalled(&mut self) {
        *self = InstallState::NotInstalled;
    }

    pub fn failure_message(&self) -> Option<&str> {
        match self {
            InstallState::Failed { message } => Some(message),
            _ => None,
        }
    }
}

impl Default for InstallState {
    fn default() -> Self {
        InstallState::NotInstalled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_transitions() {
        let mut s = InstallState::default();
        assert!(!s.is_installed());
        s.start_install().unwrap();
        assert!(s.is_installing());
        s.report_progress("building…");
        assert_eq!(s, InstallState::Installing { progress: "building…".into() });
        s.finish_install().unwrap();
        assert!(s.is_installed());
    }

    #[test]
    fn failure_path_transitions() {
        let mut s = InstallState::default();
        s.start_install().unwrap();
        s.fail_install("cargo build failed".into()).unwrap();
        assert_eq!(s.failure_message(), Some("cargo build failed"));
        assert!(!s.is_installed());
        // Retry from Failed is allowed.
        s.start_install().unwrap();
        assert!(s.is_installing());
        s.finish_install().unwrap();
        assert!(s.is_installed());
    }

    #[test]
    fn cannot_start_when_installed_or_installing() {
        let mut s = InstallState::Installed;
        assert!(s.start_install().is_err());
        let mut s = InstallState::Installing { progress: "x".into() };
        assert!(s.start_install().is_err());
    }

    #[test]
    fn cannot_finish_or_fail_from_wrong_state() {
        let mut s = InstallState::NotInstalled;
        assert!(s.finish_install().is_err());
        assert!(s.fail_install("x".into()).is_err());
        let mut s = InstallState::Installed;
        assert!(s.finish_install().is_err());
        assert!(s.fail_install("x".into()).is_err());
    }

    #[test]
    fn mark_uninstalled_resets() {
        let mut s = InstallState::Installed;
        s.mark_uninstalled();
        assert_eq!(s, InstallState::NotInstalled);
        let mut s = InstallState::Failed { message: "boom".into() };
        s.mark_uninstalled();
        assert_eq!(s, InstallState::NotInstalled);
    }

    #[test]
    fn progress_only_affects_installing() {
        let mut s = InstallState::NotInstalled;
        s.report_progress("ignored");
        assert_eq!(s, InstallState::NotInstalled);
    }
}
