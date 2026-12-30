use crate::{places::Action, Atlas};
use serde_json::{json, Value};
use smithay::reexports::calloop::{generic::Generic, Interest, Mode, PostAction};
use std::{env, io, os::unix::net::UnixDatagram, path::PathBuf, time::Duration};

struct SocketPath(PathBuf);
impl Drop for SocketPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Atlas {
    pub fn ipc_path(&self) -> PathBuf {
        PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap())
            .join(format!("atlas-{}.sock", self.socket_name.to_string_lossy()))
    }

    pub fn start_ipc(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let path = self.ipc_path();
        // The Wayland listener already holds the exclusive lock for this display.
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let socket = UnixDatagram::bind(&path)?;
        socket.set_nonblocking(true)?;
        println!("ATLAS_SOCKET={}", path.display());
        let guard = SocketPath(path);
        self.handle.insert_source(
            Generic::new(socket, Interest::READ, Mode::Level),
            move |_, socket, state| {
                let _guard = &guard;
                let mut buf = [0; 512];
                if let Ok((len, addr)) = socket.recv_from(&mut buf) {
                    if let Some(reply) = addr.as_pathname() {
                        let result =
                            state.control(std::str::from_utf8(&buf[..len]).unwrap_or_default());
                        let _ = socket.send_to(result.to_string().as_bytes(), reply);
                    }
                }
                Ok(PostAction::Continue)
            },
        )?;
        Ok(())
    }

    fn control(&mut self, query: &str) -> Value {
        if self.locked() {
            return json!({"error":"Сеанс заблокирован"});
        }
        self.places.prune();
        self.update_protocols();
        let args = query.split_whitespace().collect::<Vec<_>>();
        let time = self.start_time.elapsed().as_millis() as u32;
        match args.as_slice() {
            [name @ ("apps" | "lock" | "terminal")] => match self.try_launch(name) {
                Ok(())=>json!({"requested":true}),
                Err(e)=>json!({"error":e}),
            },
            [dir @ ("previous" | "next")] => {
                let delta = if *dir == "next" { 1 } else { 8 };
                self.switch_desktop((self.places.active.unwrap()+delta)%9);
                json!({"ok":true})
            }
            ["windows"] => Value::Array(self.protocols.tasks.iter().map(|t| {
                let g=self.geometry(&t.window).unwrap_or_default();
                json!({
                    "desktop":t.desktop+1, "minimized":t.mode.minimized,
                    "maximized":t.mode.maximized, "fullscreen":t.mode.fullscreen,
                    "x":g.loc.x, "y":g.loc.y, "width":g.size.w, "height":g.size.h,
                    "id":t.id, "app_id":t.app, "title":t.title, "focused":t.focused
                })
            }).collect()),
            ["places"] => Value::Array(self.places.groups.iter().enumerate().map(|(i,g)| {
                json!({"number":i+1,"mode":self.layout().name(), "active":self.places.active==Some(i), "windows":g.len()})
            }).collect()),
            ["outputs"] => Value::Array(self.space.outputs().map(|o| {
                let view = self.space.output_geometry(o).unwrap();
                json!({"name":o.name(), "width":view.size.w, "height":view.size.h,
                    "x":view.loc.x, "y":view.loc.y})
            }).collect()),
            ["shell"] => json!({
                "command":self.config.shell.command,
                "builtin":self.shell.builtin,
                "enabled":self.config.shell.enabled
            }),
            [cmd @ ("maximize" | "minimize" | "fullscreen" | "restore" | "focus" | "close"), number] => {
                use crate::windows::Change::*;
                let id = number.parse().ok();
                let Some(task) = self.protocols.tasks.iter().find(|t|Some(t.id)==id) else {
                    return json!({"error":"Нет такого окна"});
                };
                let window = task.window.clone();
                match *cmd {
                    "maximize" => self.change(&window, Maximize(true), None),
                    "minimize" => self.change(&window, Minimize(true), None),
                    "fullscreen" => self.change(&window, Fullscreen(true), None),
                    "restore" => self.change(&window, Restore, None),
                    _ => self.task_action(task.id, *cmd == "close"),
                }
                json!({"ok":true})
            }
            [command @ ("visit" | "toggle"), number] => {
                let Some(slot) = number.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) else {
                    return json!({"error":"Номер стола от 1 до 9"});
                };
                let action = if *command == "toggle" {
                    if self.focused_window().is_none() {
                        return json!({"error":"Нет активного окна"});
                    }
                    Action::Toggle(slot-1)
                } else {
                    Action::Visit(slot-1)
                };
                self.navigate(action, time);
                json!({"ok":true})
            }
            ["screenshot"] => {
                self.screenshot = Some(self.active_output().clone());
                json!({"ok":true})
            }
            ["reload"] => match self.reload(){
                Ok(()) => json!({"ok":true}),
                Err(e) => json!({"error":e}),
            },
            _ => json!({"error":concat!("atlas ctl windows | places | outputs | shell | ",
                "focus ID | close ID | minimize ID | maximize ID | fullscreen ID | restore ID | visit N | toggle N | next | previous | apps | terminal | lock | screenshot | reload")}),
        }
    }
}

pub fn client() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(
        env::var_os("ATLAS_SOCKET")
            .ok_or("Запустите atlas ctl из терминала Atlas или задайте ATLAS_SOCKET")?,
    );
    let response = path.with_file_name(format!("atlas-client-{}.sock", std::process::id()));
    let socket = UnixDatagram::bind(&response)?;
    let _guard = SocketPath(response);
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.connect(path)?;
    socket.send(env::args().skip(2).collect::<Vec<_>>().join(" ").as_bytes())?;
    let mut buf = vec![0; 212992];
    let len = socket.recv(&mut buf)?;
    let result: Value = serde_json::from_slice(&buf[..len])?;
    if let Some(err) = result["error"].as_str() {
        return Err(io::Error::other(err.to_owned()).into());
    }
    println!("{result}");
    Ok(())
}
