use crate::places::Action;
use serde::Deserialize;
use smithay::input::keyboard::{xkb, ModifiersState, XkbConfig};
use std::{
    collections::BTreeMap,
    env, fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(untagged)]
enum Bindings {
    Inline(BTreeMap<String, String>),
    File(PathBuf),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    bindings: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub desktop_mode: crate::tiling::Layout,
    #[serde(default = "enabled")]
    pub focus_follows_mouse: bool,
    #[serde(default)]
    pub wallpaper: String,
    #[serde(default)]
    pub wallpaper_mode: crate::wallpaper::Mode,
    #[serde(skip)]
    pub appearance_path: PathBuf,
    #[serde(default)]
    pub panel: Panel,
    #[serde(default)]
    pub shell: Shell,
    #[serde(default)]
    pub monitors: Monitors,
    #[serde(skip)]
    pub shell_path: PathBuf,
    #[serde(default = "enabled")]
    pub xwayland: bool,
    #[serde(deserialize_with = "color")]
    pub background: [f32; 4],
    #[serde(deserialize_with = "color")]
    pub accent: [f32; 4],
    pub border: i32,
    #[serde(default)]
    pub tile_gap: i32,
    #[serde(default)]
    pub tile_radius: i32,
    #[serde(default)]
    pub snap_distance: i32,
    #[serde(default = "camera_speed")]
    pub camera_speed: f64,
    #[serde(default = "terminal_font_size")]
    pub terminal_font_size: i32,
    #[serde(default = "preview_width")]
    pub preview_width: i32,
    #[serde(default = "preview_height")]
    pub preview_height: i32,
    pub window_width: i32,
    pub window_height: i32,
    pub cascade: i32,
    pub move_step: i32,
    pub pan_percent: i32,
    pub zoom_step: f64,
    pub layout: String,
    pub options: String,
    pub repeat_delay: i32,
    pub repeat_rate: i32,
    pub modifier: String,
    #[serde(deserialize_with = "button")]
    pub move_button: u32,
    #[serde(deserialize_with = "button")]
    pub resize_button: u32,
    #[serde(default = "resize_modifier")]
    pub resize_modifier: String,
    pub autostart: Vec<String>,
    pub commands: BTreeMap<String, Vec<String>>,
    bindings: Bindings,
    #[serde(skip)]
    pub source: PathBuf,
    #[serde(skip)]
    pub(crate) watch: ConfigWatch,
    #[serde(skip)]
    keys: BTreeMap<(u8, u32), Action>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Shell {
    pub enabled: bool,
    pub command: String,
    pub args: Vec<String>,
    pub fallback: bool,
}
impl Default for Shell {
    fn default() -> Self {
        Self {
            enabled: true,
            command: "builtin".into(),
            args: vec![],
            fallback: true,
        }
    }
}

#[derive(Deserialize, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Monitors {
    pub order: Vec<String>,
    pub disabled: Vec<String>,
    pub modes: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Panel {
    pub position: crate::panel::Position,
    pub height: i32,
    #[serde(deserialize_with = "color")]
    pub background: [f32; 4],
    #[serde(deserialize_with = "color")]
    pub text: [f32; 4],
    #[serde(deserialize_with = "color")]
    pub muted: [f32; 4],
    pub font: String,
    pub clock: String,
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            position: Default::default(),
            height: 28,
            background: [0.10, 0.10, 0.10, 1.],
            text: [0.94, 0.94, 0.94, 1.],
            muted: [0.65, 0.65, 0.65, 1.],
            font: "Sans 10".into(),
            clock: "%H:%M".into(),
        }
    }
}
fn camera_speed() -> f64 {
    1.0
}
fn terminal_font_size() -> i32 {
    14
}
fn preview_width() -> i32 {
    1280
}
fn preview_height() -> i32 {
    800
}
fn enabled() -> bool {
    true
}

fn color<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f32; 4], D::Error> {
    let value = String::deserialize(d)?;
    let hex = value
        .strip_prefix('#')
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| serde::de::Error::custom("ожидается цвет #RRGGBB"))?;
    let rgb = u32::from_str_radix(hex, 16).map_err(serde::de::Error::custom)?;
    Ok([
        (rgb >> 16) as f32 / 255.,
        ((rgb >> 8) & 255) as f32 / 255.,
        (rgb & 255) as f32 / 255.,
        1.,
    ])
}

fn button<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    match String::deserialize(d)?.as_str() {
        "left" => Ok(0x110),
        "right" => Ok(0x111),
        "middle" => Ok(0x112),
        _ => Err(serde::de::Error::custom(
            "кнопка мыши — left, right или middle",
        )),
    }
}

pub fn path() -> PathBuf {
    if let Some(path) = env::var_os("ATLAS_CONFIG") {
        return path.into();
    }
    let dir = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    if let Some(path) = dir
        .map(|dir| dir.join("atlas/atlas.toml"))
        .filter(|p| p.exists())
    {
        return path;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("atlas.toml")
}

fn resize_modifier() -> String {
    "Super+Alt".into()
}

fn modifier(name: &str) -> Result<u8, String> {
    match name {
        "Alt" => Ok(1),
        "Ctrl" => Ok(2),
        "Super" => Ok(4),
        "Shift" => Ok(8),
        _ => Err(format!("неизвестный модификатор {name}")),
    }
}

fn mask(m: &ModifiersState) -> u8 {
    m.alt as u8 | (m.ctrl as u8) << 1 | (m.logo as u8) << 2 | (m.shift as u8) << 3
}

// Follow paths rather than open files: editors often replace the inode on save.
#[derive(PartialEq, Eq)]
struct Stamp {
    inode: u64,
    modified: (i64, i64),
    size: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some(Stamp {
        inode: m.ino(),
        modified: (m.mtime(), m.mtime_nsec()),
        size: m.len(),
    })
}

#[derive(Default)]
pub(crate) struct ConfigWatch {
    files: BTreeMap<PathBuf, Option<Stamp>>,
    pending: bool,
}

impl ConfigWatch {
    fn read(&mut self, path: &Path) -> Result<String, String> {
        self.files.insert(path.to_owned(), stamp(path));
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
    }

    // Wait for one quiet tick after the last write, including multi-file saves.
    pub fn ready(&mut self) -> bool {
        let mut changed = false;
        for (path, previous) in &mut self.files {
            let current = stamp(path);
            if current != *previous {
                *previous = current;
                changed = true;
            }
        }
        let ready = self.pending && !changed;
        self.pending = changed;
        ready
    }

    pub fn load(&mut self, file: PathBuf) -> Result<Config, String> {
        *self = Self::default();
        let text = self.read(&file)?;
        Config::parse_files(&text, file, self)
    }
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let mut watch = ConfigWatch::default();
        let mut cfg = watch.load(path())?;
        cfg.watch = watch;
        Ok(cfg)
    }

    #[cfg(test)]
    fn parse(text: &str, file: PathBuf) -> Result<Self, String> {
        Self::parse_files(text, file, &mut ConfigWatch::default())
    }

    fn parse_files(text: &str, file: PathBuf, watch: &mut ConfigWatch) -> Result<Self, String> {
        let mut table: toml::Table =
            toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut shell_path = file.clone();
        let mut appearance_path = file.clone();
        if let Some(include) = table.remove("include") {
            let paths: Vec<String> = include.try_into().map_err(|e| format!("include: {e}"))?;
            for name in paths {
                let path = file.with_file_name(name);
                let text = watch.read(path.as_path())?;
                let part: toml::Table =
                    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                for (key, value) in part {
                    if key == "wallpaper"
                        || (key == "background" && !table.contains_key("wallpaper"))
                    {
                        appearance_path = path.clone();
                    }
                    if key == "shell" {
                        shell_path = path.clone();
                    }
                    if table.insert(key.clone(), value).is_some() {
                        return Err(format!("{}: повтор параметра {key}", path.display()));
                    }
                }
            }
        }
        let mut cfg: Self = table
            .try_into()
            .map_err(|e| format!("{}: {e}", file.display()))?;
        cfg.shell_path = shell_path;
        cfg.appearance_path = appearance_path;
        if cfg.shell.command.trim().is_empty()
            || cfg.panel.font.contains('\0')
            || cfg.panel.clock.contains('\0')
        {
            return Err("Проверьте shell.command, panel.font и panel.clock".into());
        }
        for mode in cfg.monitors.modes.values() {
            if !mode
                .split_once('x')
                .is_some_and(|(w, h)| [w, h].iter().all(|v| v.parse::<u16>().is_ok_and(|n| n > 0)))
            {
                return Err(format!("Некорректный режим {mode}"));
            }
        }
        cfg.source = file;
        for (name, value, min, max) in [
            ("panel.height", cfg.panel.height, 20, 72),
            ("border", cfg.border, 0, 32),
            ("tile_gap", cfg.tile_gap, 0, 128),
            ("tile_radius", cfg.tile_radius, 0, 128),
            ("snap_distance", cfg.snap_distance, 0, 200),
            ("terminal_font_size", cfg.terminal_font_size, 6, 96),
            ("preview_width", cfg.preview_width, 80, 16384),
            ("preview_height", cfg.preview_height, 60, 16384),
            ("window_width", cfg.window_width, 80, 16384),
            ("window_height", cfg.window_height, 60, 16384),
            ("cascade", cfg.cascade, 0, 4096),
            ("move_step", cfg.move_step, 1, 4096),
            ("pan_percent", cfg.pan_percent, 1, 100),
            ("repeat_delay", cfg.repeat_delay, 1, 5000),
            ("repeat_rate", cfg.repeat_rate, 0, 200),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("{name} должно быть от {min} до {max}"));
            }
        }
        if !(0.05..=20.).contains(&cfg.camera_speed) {
            return Err("camera_speed должен быть от 0.05 до 20".into());
        }
        if !(1.01..=3.).contains(&cfg.zoom_step) {
            return Err("zoom_step должен быть от 1.01 до 3".into());
        }
        let resize_mask = cfg.resize_mask()?;
        if cfg.move_button == cfg.resize_button && modifier(&cfg.modifier)? == resize_mask {
            return Err(
                "Выберите разные сочетания для перемещения окна и изменения размера".into(),
            );
        }
        if cfg.layout.contains('\0') || cfg.options.contains('\0') {
            return Err("Недопустимый символ в настройках клавиатуры".into());
        }
        modifier(&cfg.modifier)?;
        if cfg
            .commands
            .values()
            .any(|args| args.first().is_none_or(|s| s.trim().is_empty()))
        {
            return Err("Пустая команда".into());
        }
        for name in &cfg.autostart {
            if !cfg.commands.contains_key(name) {
                return Err(format!("Неизвестная команда {name}"));
            }
        }
        let bindings = match &mut cfg.bindings {
            Bindings::Inline(map) => std::mem::take(map),
            Bindings::File(path) => {
                *path = cfg.source.with_file_name(&*path);
                let text = watch.read(path.as_path())?;
                let keys: KeyFile =
                    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                keys.bindings
            }
        };
        for (binding, command) in bindings {
            if binding.ends_with("1..9") {
                for number in 1..=9 {
                    cfg.bind(
                        &binding.replace("1..9", &number.to_string()),
                        &format!("{command} {number}"),
                    )?;
                }
            } else {
                cfg.bind(&binding, &command)?;
            }
        }
        Ok(cfg)
    }

    pub fn bindings_path(&self) -> &std::path::Path {
        match &self.bindings {
            Bindings::Inline(_) => &self.source,
            Bindings::File(path) => path,
        }
    }

    fn bind(&mut self, binding: &str, command: &str) -> Result<(), String> {
        let mut parts = binding.split('+');
        let name = parts.next_back().unwrap();
        let mut mods = 0;
        for part in parts {
            mods |= modifier(if part == "Mod" { &self.modifier } else { part })?;
        }
        if name.contains('\0') {
            return Err("Недопустимое имя клавиши".into());
        }
        let key = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS).raw();
        if key == 0 {
            return Err(format!("Неизвестная клавиша {name}"));
        }
        let action = match command.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["run", name] if self.commands.contains_key(*name) => Action::Run(name.to_string()),
            ["language"] => Action::Language,
            ["screenshot"] => Action::Screenshot,
            ["send_next"] => Action::Send(1),
            ["send_previous"] => Action::Send(-1),
            ["minimize"] => Action::Minimize,
            ["maximize"] => Action::Maximize,
            ["fullscreen"] => Action::Fullscreen,
            ["restore"] => Action::Restore,
            ["previous_desktop"] => Action::PreviousDesktop,
            ["close"] => Action::Close,
            ["next"] => Action::Next,
            ["column", "left"] => Action::Column(-1),
            ["column", "right"] => Action::Column(1),
            ["reload"] => Action::Reload,
            ["quit"] => Action::Quit,
            ["back"] => Action::Back,
            ["overview"] => Action::Overview,
            ["zoom_in"] => Action::Zoom(1),
            ["zoom_out"] => Action::Zoom(-1),
            ["reset_zoom"] => Action::Zoom(0),
            [op @ ("visit" | "toggle"), n] => {
                let slot = n
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=9).contains(n))
                    .ok_or("Номер места от 1 до 9")?
                    - 1;
                if *op == "visit" {
                    Action::Visit(slot)
                } else {
                    Action::Toggle(slot)
                }
            }
            [op @ ("move" | "pan"), direction] => {
                let (x, y) = match *direction {
                    "left" => (-1, 0),
                    "right" => (1, 0),
                    "up" => (0, -1),
                    "down" => (0, 1),
                    _ => return Err(format!("Неизвестное направление {direction}")),
                };
                if *op == "move" {
                    Action::Move(x, y)
                } else {
                    Action::Pan(x, y)
                }
            }
            _ => return Err(format!("Неизвестное действие {command}")),
        };
        if self.keys.insert((mods, key), action).is_some() {
            return Err(format!("Повтор клавиш {binding}"));
        }
        Ok(())
    }

    pub fn shortcut(&self, mods: &ModifiersState, key: u32) -> Option<Action> {
        self.keys.get(&(mask(mods), key)).cloned()
    }

    fn resize_mask(&self) -> Result<u8, String> {
        self.resize_modifier
            .split('+')
            .try_fold(0, |bits, name| Ok(bits | modifier(name.trim())?))
    }

    pub fn resize_shortcut(&self, mods: &ModifiersState, button: u32) -> bool {
        button == self.resize_button && self.resize_mask() == Ok(mask(mods))
    }

    pub fn mouse_modifier(&self, mods: &ModifiersState) -> bool {
        Some(mask(mods)) == modifier(&self.modifier).ok()
    }

    pub fn keyboard(&self) -> XkbConfig<'_> {
        XkbConfig {
            layout: &self.layout,
            options: Some(self.options.clone()),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r##"
        background = "#292929"
        accent = "#D8D8D8"
        border = 3
        window_width = 640
        window_height = 420
        cascade = 38
        move_step = 80
        pan_percent = 33
        zoom_step = 1.15
        layout = "us"
        options = ""
        repeat_delay = 300
        repeat_rate = 30
        modifier = "Alt"
        move_button = "left"
        resize_button = "right"
        autostart = []
        [commands]
        terminal = ["alacritty"]
        [bindings]
        "Mod+Return" = "run terminal"
        "Mod+1..9" = "visit"
        "Mod+Shift+1..9" = "toggle"
    "##;
    #[test]
    fn split_config() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("atlas.toml");
        let text = fs::read_to_string(&path).unwrap();
        let cfg = Config::parse(&text, path.clone()).unwrap();
        assert_eq!(cfg.shell_path, path.with_file_name("shell.toml"));
        assert_eq!(cfg.bindings_path(), path.with_file_name("keybindings.toml"));
        assert!(Config::parse(&format!("border = 1\n{text}"), path).is_err());
    }
    #[test]
    fn old_config_defaults_and_validation() {
        let parse = |extra: &str| Config::parse(&format!("{SAMPLE}\n{extra}"), "atlas.toml".into());
        assert_eq!(parse("").unwrap().shell, Shell::default());
        assert!(parse("").unwrap().focus_follows_mouse);
        let mut mods = ModifiersState {
            alt: true,
            ..Default::default()
        };
        let cfg = parse("").unwrap();
        assert!(!cfg.resize_shortcut(&mods, cfg.resize_button));
        assert!(cfg.mouse_modifier(&mods));
        mods.logo = true;
        assert!(cfg.resize_shortcut(&mods, cfg.resize_button));
        assert!(!cfg.mouse_modifier(&mods));
        assert!(Config::parse(
            &format!(
                "resize_modifier = 'Alt'\n{}",
                SAMPLE.replace("resize_button = \"right\"", "resize_button = \"left\"")
            ),
            "atlas.toml".into()
        )
        .is_err());
        let cfg = parse("").unwrap();
        assert_eq!(
            (
                cfg.camera_speed,
                cfg.terminal_font_size,
                cfg.preview_width,
                cfg.preview_height
            ),
            (1., 14, 1280, 800)
        );
        for setting in [
            "camera_speed = nan",
            "camera_speed = 0",
            "terminal_font_size = -2",
            "preview_width = 0",
            "preview_height = 20000",
        ] {
            assert!(Config::parse(&format!("{setting}\n{SAMPLE}"), "atlas.toml".into()).is_err());
        }
        assert_eq!(
            parse("").unwrap().desktop_mode,
            crate::tiling::Layout::Floating
        );
        assert!(parse("[panel]\nposition = 'middle'").is_err());
        assert!(Config::parse(
            &format!("desktop_mode = 'unknown'\n{SAMPLE}"),
            "atlas.toml".into()
        )
        .is_err());
        assert!(parse("[panel]\nheight = 0").is_err());
        assert!(parse("[shell]\ncommand = ''").is_err());
        assert!(parse("[monitors.modes]\nDP-1 = '0x1200'").is_err());
        assert!(!parse("[shell]\nenabled = false").unwrap().shell.enabled);
    }
    #[test]
    fn config_and_shortcuts() {
        let cfg = Config::parse(SAMPLE, "atlas.toml".into()).unwrap();
        let mut mods = ModifiersState {
            alt: true,
            ..Default::default()
        };
        assert!(matches!(cfg.shortcut(&mods, 49), Some(Action::Visit(0))));
        mods.shift = true;
        assert!(matches!(cfg.shortcut(&mods, 57), Some(Action::Toggle(8))));
        assert!(Config::parse(
            &SAMPLE.replace("zoom_step = 1.15", "zoom_step = nan"),
            "atlas.toml".into()
        )
        .is_err());
        assert!(Config::parse(
            &SAMPLE.replace("run terminal", "run missing"),
            "atlas.toml".into()
        )
        .is_err());
    }
}
