use crate::Atlas;
use std::process::Command;

impl Atlas {
    pub fn command(&self, args: &[String]) -> std::io::Result<Command> {
        let local = std::env::current_exe()?.with_file_name("alacritty");
        let local = if local.is_file() {
            local
        } else {
            local.with_file_name("../tools/bin/alacritty")
        };
        let preview = std::env::var_os("ATLAS_PRIVATE_BUS").is_some() && self.session.is_none();
        // Preserve the original Gentoo binding on systems using other Firefox names.
        let program = if args[0] == "firefox-bin" {
            let path = std::env::var_os("PATH").unwrap_or_default();
            ["firefox-bin", "firefox", "firefox-esr"]
                .into_iter()
                .find(|name| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
                .unwrap_or("firefox-bin")
        } else {
            args[0].as_str()
        };
        let mut command = if preview
            && matches!(
                program,
                "firefox-esr" | "firefox-bin" | "firefox" | "chromium" | "google-chrome"
            ) {
            let mut cmd = Command::new("atlas-preview-launch");
            cmd.arg(program);
            cmd
        } else if args[0] == "alacritty" && local.is_file() {
            Command::new(local)
        } else {
            Command::new(program)
        };
        if preview && args[0] == "fuzzel" && !args.iter().any(|a| a.starts_with("--launch-prefix"))
        {
            command.arg("--launch-prefix=atlas-preview-launch");
        }
        command.env_remove("ATLAS_PRIVATE_BUS");
        if args[0] == "foot"
            && !args[1..]
                .iter()
                .take_while(|a| a.as_str() != "-e")
                .any(|a| {
                    a == "-f" || a == "--font" || a.starts_with("--font=") || a.starts_with("font=")
                })
        {
            command.arg(format!(
                "--font=monospace:size={}",
                self.config.terminal_font_size
            ));
        }
        // Locally staged tools also work with cargo run. Prefer system packages.
        if self.session.is_none() {
            if let Some(path) = std::env::var_os("PATH") {
                let mut dirs: Vec<_> = std::env::split_paths(&path).collect();
                let tools = std::env::current_exe()?.with_file_name("../desktop/bin");
                if tools.is_dir() && !dirs.contains(&tools) {
                    dirs.push(tools);
                    if let Ok(path) = std::env::join_paths(dirs) {
                        command.env("PATH", path);
                    }
                }
            }
        }
        if args.iter().any(|a| a == "wallpaper") {
            command.env(
                "ATLAS_WALLPAPER_MODE",
                match self.config.wallpaper_mode {
                    crate::wallpaper::Mode::Cover => "cover",
                    crate::wallpaper::Mode::Fit => "fit",
                    crate::wallpaper::Mode::Stretch => "stretch",
                },
            );
        }
        for arg in &args[1..] {
            if matches!(arg.as_str(), "{waybar}" | "{waybar_css}") {
                let name = if arg == "{waybar}" {
                    "waybar.jsonc"
                } else {
                    "waybar.css"
                };
                let local = std::env::current_exe()?.with_file_name(name);
                command.arg(if local.is_file() {
                    local
                } else {
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("session")
                        .join(name)
                });
            } else if arg.contains("{terminal_font_size}") {
                command.arg(arg.replace(
                    "{terminal_font_size}",
                    &self.config.terminal_font_size.to_string(),
                ));
            } else if arg == "{tools}" {
                let script = std::env::current_exe()?.with_file_name("atlas-tools.py");
                if script.is_file() {
                    command.arg(script);
                } else {
                    command.arg(
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                            .join("session/atlas-tools.py"),
                    );
                }
            } else if arg == "{shell}" {
                command.arg(&self.config.shell_path);
            } else if arg == "{config}" {
                command.arg(&self.config.source);
            } else if arg == "{bindings}" {
                command.arg(self.config.bindings_path());
            } else {
                command.arg(arg);
            }
        }
        for key in [
            "ALACRITTY_SOCKET",
            "KITTY_LISTEN_ON",
            "KITTY_PID",
            "KITTY_WINDOW_ID",
            "XDG_ACTIVATION_TOKEN",
            "DESKTOP_STARTUP_ID",
            "SWAYSOCK",
            "HYPRLAND_INSTANCE_SIGNATURE",
            "NIRI_SOCKET",
            "UMBRIEL_SOCKET",
            "WAYFIRE_SOCKET",
            "I3SOCK",
        ] {
            command.env_remove(key);
        }
        command
            .env("XDG_CURRENT_DESKTOP", "Atlas")
            .env("XDG_SESSION_TYPE", "wayland");
        if let Some(number) = self.xdisplay {
            command.env("DISPLAY", format!(":{number}"));
        } else {
            command.env_remove("DISPLAY");
        }
        command
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env_remove("WAYLAND_SOCKET")
            .env("ATLAS_SOCKET", self.ipc_path())
            .env("ATLAS_CONFIG", &self.config.source)
            .env("ATLAS_BIN", std::env::current_exe()?);
        Ok(command)
    }

    pub fn spawn(&mut self, args: &[String]) -> std::io::Result<()> {
        let child = self.command(args)?.spawn()?;
        self.children.push(child);
        Ok(())
    }

    pub fn launch(&mut self, name: &str) {
        if let Err(e) = self.try_launch(name) {
            if name == "lock" {
                let _ = self.spawn(&[
                    "notify-send".into(),
                    "-u".into(),
                    "critical".into(),
                    "Atlas — экран не заблокирован".into(),
                    e.clone(),
                ]);
            }
            self.notify(e);
        }
    }
    pub fn try_launch(&mut self, name: &str) -> Result<(), String> {
        let Some(args) = self.config.commands.get(name).cloned() else {
            return Err(format!("Неизвестная команда {name}"));
        };
        if args[0] == "swaylock"
            && ![
                "/etc/pam.d/swaylock",
                "/usr/lib/pam.d/swaylock",
                "/usr/lib64/pam.d/swaylock",
            ]
            .iter()
            .any(|p| std::path::Path::new(p).is_file())
        {
            return Err("Установите swaylock с системным профилем PAM.".into());
        }
        self.spawn(&args).map_err(|e| format!("{} — {e}", args[0]))
    }

    pub fn notify(&mut self, message: String) {
        eprintln!("{message}");
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let loaded = self.config.watch.load(self.config.source.clone());
        let result = loaded.and_then(|mut cfg| {
            let keyboard = self.seat.get_keyboard().unwrap();
            let keymap_changed =
                cfg.layout != self.config.layout || cfg.options != self.config.options;
            if keymap_changed {
                keyboard
                    .set_xkb_config(self, cfg.keyboard())
                    .map_err(|e| e.to_string())?;
            }
            if cfg.shell != self.config.shell
                || (cfg.shell.enabled && cfg.shell.command != "builtin" && self.shell_missing())
            {
                if let Err(e) = self.switch_shell(&cfg.shell) {
                    let layout = self.config.layout.clone();
                    let old = smithay::input::keyboard::XkbConfig {
                        layout: &layout,
                        options: Some(self.config.options.clone()),
                        ..Default::default()
                    };
                    if keymap_changed {
                        let _ = keyboard.set_xkb_config(self, old);
                    }
                    return Err(e);
                }
            }
            if cfg.monitors != self.config.monitors || cfg.xwayland != self.config.xwayland {
                eprintln!("Изменения мониторов и XWayland вступают в силу при следующем запуске");
            }
            self.wallpaper.reload(&cfg);
            self.panel.clear();
            keyboard.change_repeat_info(cfg.repeat_rate, cfg.repeat_delay);
            let old = self.layout();
            cfg.watch = std::mem::take(&mut self.config.watch);
            self.config = cfg;
            self.apply_layout(old);
            Ok(())
        });
        match &result {
            Ok(()) => self.notify("Настройки применены".into()),
            Err(e) => self.notify(format!("Ошибка настроек — {e}")),
        }
        result
    }
}
