#![allow(irrefutable_let_patterns)]
mod lock;
mod rounded;
mod tiling;
mod wallpaper;
mod windows;

mod capture;
mod config;
mod drawing;
mod handlers;
mod ipc;
mod native;
mod panel;
mod protocols;
mod radios;
mod session;
mod shell;
mod snap;

mod grabs;
mod input;
mod layers;
mod outputs;
mod places;
mod state;
mod winit;
mod x11;

use smithay::reexports::{calloop::EventLoop, wayland_server::Display};
pub use state::Atlas;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Ok(env_filter) = tracing_subscriber::EnvFilter::try_from_default_env() {
        tracing_subscriber::fmt().with_env_filter(env_filter).init();
    } else {
        tracing_subscriber::fmt().init();
    }

    if std::env::args().nth(1).as_deref() == Some("ctl") {
        return ipc::client();
    }
    let config = config::Config::load()?;
    println!("Конфиг — {}", config.source.display());
    println!("Горячие клавиши — {}", config.bindings_path().display());
    let mut args = std::env::args().skip(1);
    let first = args.next();
    let native = first.as_deref() == Some("--session");
    let command = match (if native { args.next() } else { first }).as_deref() {
        Some("wallpaper") if !native && args.len() == 2 => {
            return wallpaper::save(&config, &args.next().unwrap(), &args.next().unwrap())
        }
        Some("--check") => {
            wallpaper::validate(&config)?;
            use smithay::input::keyboard::xkb;
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let cfg = config.keyboard();
            xkb::Keymap::new_from_names(
                &context,
                cfg.rules,
                cfg.model,
                cfg.layout,
                cfg.variant,
                cfg.options,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
            .ok_or("Ошибка в настройках клавиатуры")?;
            println!("Настройки корректны");
            return Ok(());
        }
        Some("-c" | "--command") if args.len() > 0 => Some(args.collect::<Vec<_>>()),
        None => None,
        _ => return Err("atlas [--session] [--check | -c программа [аргументы...]]".into()),
    };
    let mut event_loop: EventLoop<Atlas> = EventLoop::try_new()?;

    let display: Display<Atlas> = Display::new()?;
    let mut data = Atlas::new(&mut event_loop, display, config)?;

    if native {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some() {
            return Err("Для --session используйте SDDM или свободную TTY".into());
        }
        native::init(&mut event_loop, &mut data)?;
    } else {
        winit::init_winit(&mut event_loop, &mut data)?;
    }

    if data.config.xwayland {
        if let Err(err) = data.start_xwayland() {
            eprintln!("XWayland: {err}");
        }
    }
    data.start_ipc()?;
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    let interval = std::time::Duration::from_millis(100);
    data.handle
        .insert_source(Timer::from_duration(interval), move |_, _, state| {
            if state.config.watch.ready() {
                let _ = state.reload();
            }
            TimeoutAction::ToDuration(interval)
        })?;
    if std::env::var_os("ATLAS_PRIVATE_BUS").is_some() && !native {
        let args = [
            "dbus-update-activation-environment",
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            "ATLAS_SOCKET",
            "PATH",
        ]
        .map(String::from);
        if let Ok(mut cmd) = data.command(&args) {
            if data.xdisplay.is_none() {
                cmd.env("DISPLAY", "");
            }
            let _ = cmd.status();
        }
    }
    let shell = data.config.shell.clone();
    if let Err(err) = data.switch_shell(&shell) {
        eprintln!("{err}");
        data.shell.builtin = shell.fallback;
    }
    println!("Atlas {}", env!("CARGO_PKG_VERSION"));
    println!("WAYLAND_DISPLAY={}", data.socket_name.to_string_lossy());
    if let Some(args) = command {
        data.spawn(&args)?;
    } else {
        for name in data.config.autostart.clone() {
            data.launch(&name);
        }
    }

    event_loop.run(None, &mut data, |data| {
        let _ = data.display_handle.flush_clients();
    })?;
    Ok(())
}
