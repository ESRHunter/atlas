use crate::{config::Shell, Atlas};
use std::process::Child;

#[derive(Default)]
pub struct ShellProcess {
    child: Option<Child>,
    pub builtin: bool,
}
impl Drop for ShellProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Atlas {
    pub fn switch_shell(&mut self, settings: &Shell) -> Result<(), String> {
        let mut next = ShellProcess::default();
        if settings.enabled {
            if settings.command == "builtin" {
                next.builtin = true;
            } else {
                let mut args = vec![settings.command.clone()];
                args.extend(settings.args.iter().cloned());
                next.child = Some(
                    self.command(&args)
                        .and_then(|mut cmd| cmd.spawn())
                        .map_err(|e| format!("{}: {e}", settings.command))?,
                );
            }
        }
        self.shell = next;
        self.panel.clear();
        Ok(())
    }

    pub fn shell_missing(&self) -> bool {
        self.shell.child.is_none()
    }

    pub fn check_shell(&mut self) {
        if let Some(child) = self.shell.child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                eprintln!("{} завершилась ({status})", self.config.shell.command);
                self.shell.child = None;
                self.shell.builtin = self.config.shell.fallback;
            }
        }
    }
}
