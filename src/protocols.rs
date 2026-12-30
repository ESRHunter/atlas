use crate::{places::Action, Atlas};
use smithay::{
    desktop::Window,
    output::Output,
    reexports::{
        wayland_protocols_wlr::foreign_toplevel::v1::server::{
            zwlr_foreign_toplevel_handle_v1::{
                self as task, ZwlrForeignToplevelHandleV1 as Handle,
            },
            zwlr_foreign_toplevel_manager_v1::{
                self as manager, ZwlrForeignToplevelManagerV1 as Manager,
            },
        },
        wayland_server::{
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    wayland::{
        compositor::with_states, foreign_toplevel_list::*, fractional_scale::*,
        shell::xdg::XdgToplevelSurfaceData, viewporter::ViewporterState,
    },
};
use wayland_protocols::ext::workspace::v1::server::{
    ext_workspace_group_handle_v1::{self as group, ExtWorkspaceGroupHandleV1 as Group},
    ext_workspace_handle_v1::{self as place, ExtWorkspaceHandleV1 as Place},
    ext_workspace_manager_v1::{self as workspace, ExtWorkspaceManagerV1 as WorkspaceManager},
};

pub struct Task {
    pub id: u32,
    pub window: Window,
    pub title: String,
    pub app: String,
    pub focused: bool,
    pub mode: crate::windows::Mode,
    pub desktop: usize,
    outputs: Vec<Output>,
    ext: ForeignToplevelHandle,
    handles: Vec<Handle>,
}

fn metadata(window: &Window) -> (String, String) {
    if let Some(x) = window.x11_surface() {
        return (x.title(), x.class());
    }
    with_states(window.toplevel().unwrap().wl_surface(), |states| {
        let attrs = states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .unwrap()
            .lock()
            .unwrap();
        (
            attrs.title.clone().unwrap_or_default(),
            attrs.app_id.clone().unwrap_or_default(),
        )
    })
}

impl Task {
    fn advertise(&mut self, dh: &DisplayHandle, manager: &Manager) {
        let Some(client) = manager.client() else {
            return;
        };
        let Ok(handle) = client.create_resource::<Handle, _, Atlas>(dh, manager.version(), self.id)
        else {
            return;
        };
        manager.toplevel(&handle);
        self.send(&handle, &[]);
        self.handles.push(handle);
    }

    fn send(&self, handle: &Handle, old: &[Output]) {
        let Some(client) = handle.client() else {
            return;
        };
        handle.title(self.title.clone());
        handle.app_id(self.app.clone());
        for o in old.iter().filter(|o| !self.outputs.contains(o)) {
            for wl in o.client_outputs(&client) {
                handle.output_leave(&wl);
            }
        }
        for o in self.outputs.iter().filter(|o| !old.contains(o)) {
            for wl in o.client_outputs(&client) {
                handle.output_enter(&wl);
            }
        }
        let flags = [
            (self.focused, task::State::Activated),
            (self.mode.minimized, task::State::Minimized),
            (self.mode.fullscreen, task::State::Fullscreen),
            (self.mode.maximized, task::State::Maximized),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .flat_map(|(_, v)| (v as u32).to_ne_bytes())
        .collect();
        handle.state(flags);
        handle.done();
    }
}

struct WorkspaceClient {
    manager: WorkspaceManager,
    group: Group,
    places: Vec<Place>,
    active: Option<usize>,
    pending: Option<usize>,
}
impl WorkspaceClient {
    fn update(&mut self, active: Option<usize>) {
        for (i, p) in self.places.iter().enumerate() {
            if p.is_alive() {
                p.state(if Some(i) == active {
                    place::State::Active
                } else {
                    place::State::empty()
                });
            }
        }
        self.active = active;
        self.manager.done();
    }
}

pub struct Protocols {
    pub tasks: Vec<Task>,
    next_id: u32,
    list: ForeignToplevelListState,
    managers: Vec<Manager>,
    workspaces: Vec<WorkspaceClient>,
}

impl Protocols {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Atlas, Manager, _>(3, ());
        dh.create_global::<Atlas, WorkspaceManager, _>(1, ());
        ViewporterState::new::<Atlas>(dh);
        FractionalScaleManagerState::new::<Atlas>(dh);
        Self {
            tasks: vec![],
            next_id: 1,
            list: ForeignToplevelListState::new::<Atlas>(dh),
            managers: vec![],
            workspaces: vec![],
        }
    }
    pub fn output_bound(&self, output: Output, wl: WlOutput) {
        for ws in &self.workspaces {
            if ws.group.is_alive() && ws.group.id().same_client_as(&wl.id()) {
                ws.group.output_enter(&wl);
                ws.manager.done();
            }
        }
        for t in self.tasks.iter().filter(|t| t.outputs.contains(&output)) {
            for h in &t.handles {
                if h.is_alive() && h.id().same_client_as(&wl.id()) {
                    h.output_enter(&wl);
                    h.done();
                }
            }
        }
    }
}

impl Atlas {
    pub fn update_protocols(&mut self) {
        let focused = self.focused_window();
        let proto = &mut self.protocols;
        proto.managers.retain(Resource::is_alive);
        proto.workspaces.retain(|ws| ws.manager.is_alive());
        for ws in &mut proto.workspaces {
            if ws.active != self.places.active {
                ws.update(self.places.active);
            }
        }
        proto.tasks.retain(|task| {
            if self
                .places
                .groups
                .iter()
                .flatten()
                .any(|w| *w == task.window)
            {
                return true;
            }
            for handle in &task.handles {
                if handle.is_alive() {
                    handle.closed();
                }
            }
            proto.list.remove_toplevel(&task.ext);
            false
        });
        for (desktop, window) in self
            .places
            .groups
            .iter()
            .enumerate()
            .flat_map(|(i, g)| g.iter().map(move |w| (i, w)))
        {
            let mode = self.places.modes.get(window).copied().unwrap_or_default();
            if window
                .x11_surface()
                .is_some_and(|x| x.is_override_redirect())
            {
                continue;
            }
            let (title, app) = metadata(window);
            let active = focused.as_ref() == Some(window);
            let outputs = self.space.outputs_for_element(window);
            if let Some(t) = proto.tasks.iter_mut().find(|t| t.window == *window) {
                t.handles.retain(Resource::is_alive);
                if mode != t.mode
                    || desktop != t.desktop
                    || (t.title != title)
                    || (t.app != app)
                    || (t.focused != active)
                    || t.outputs != outputs
                {
                    if t.title != title || t.app != app {
                        t.ext.send_title(&title);
                        t.ext.send_app_id(&app);
                        t.ext.send_done();
                    }
                    t.mode = mode;
                    t.desktop = desktop;
                    t.title = title;
                    t.app = app;
                    t.focused = active;
                    let old = std::mem::replace(&mut t.outputs, outputs);
                    for handle in &t.handles {
                        t.send(handle, &old);
                    }
                }
            } else {
                let ext = proto.list.new_toplevel::<Self>(&title, &app);
                let mut task = Task {
                    id: proto.next_id,
                    window: window.clone(),
                    title,
                    app,
                    focused: active,
                    mode,
                    desktop,
                    ext,
                    outputs,
                    handles: vec![],
                };
                proto.next_id += 1;
                for manager in &proto.managers {
                    task.advertise(&self.display_handle, manager);
                }
                proto.tasks.push(task);
            }
        }
    }
    pub fn task_action(&mut self, id: u32, close: bool) {
        if self.locked() {
            return;
        }
        let Some(t) = self.protocols.tasks.iter().find(|t| t.id == id) else {
            return;
        };
        if close {
            if let Some(x) = t.window.x11_surface() {
                let _ = x.close();
            } else if let Some(top) = t.window.toplevel() {
                top.send_close();
            }
        } else {
            self.activate(&t.window.clone());
        }
    }
}

impl ForeignToplevelListHandler for Atlas {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.protocols.list
    }
}
impl FractionalScaleHandler for Atlas {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        with_states(&surface, |s| {
            with_fractional_scale(s, |f| f.set_preferred_scale(1.))
        });
    }
}
smithay::delegate_viewporter!(Atlas);
smithay::delegate_fractional_scale!(Atlas);
smithay::delegate_foreign_toplevel_list!(Atlas);

impl GlobalDispatch<Manager, ()> for Atlas {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        _: &Client,
        new: New<Manager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let manager = init.init(new, ());
        for task in &mut state.protocols.tasks {
            task.advertise(dh, &manager);
        }
        state.protocols.managers.push(manager);
    }
}
impl Dispatch<Manager, ()> for Atlas {
    fn request(
        state: &mut Self,
        _: &Client,
        m: &Manager,
        req: manager::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let manager::Request::Stop = req {
            state.protocols.managers.retain(|other| other != m);
            m.finished();
        }
    }
}
impl Dispatch<Handle, u32> for Atlas {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Handle,
        req: task::Request,
        id: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use crate::windows::Change::*;
        if state.locked() {
            return;
        }
        let Some(w) = state
            .protocols
            .tasks
            .iter()
            .find(|t| t.id == *id)
            .map(|t| t.window.clone())
        else {
            return;
        };
        match req {
            task::Request::Activate { .. } | task::Request::UnsetMinimized => state.activate(&w),
            task::Request::Close => state.task_action(*id, true),
            task::Request::SetMinimized => state.change(&w, Minimize(true), None),
            task::Request::SetMaximized => state.change(&w, Maximize(true), None),
            task::Request::UnsetMaximized => state.change(&w, Maximize(false), None),
            task::Request::SetFullscreen { output } => state.change(
                &w,
                Fullscreen(true),
                output.as_ref().and_then(Output::from_resource),
            ),
            task::Request::UnsetFullscreen => state.change(&w, Fullscreen(false), None),
            _ => {}
        }
    }
}

impl GlobalDispatch<WorkspaceManager, ()> for Atlas {
    fn bind(
        state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        new: New<WorkspaceManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let manager = init.init(new, ());
        let Ok(group) = client.create_resource::<Group, _, Self>(dh, 1, ()) else {
            return;
        };
        manager.workspace_group(&group);
        group.capabilities(group::GroupCapabilities::empty());
        for output in state.space.outputs() {
            for wl in output.client_outputs(client) {
                group.output_enter(&wl);
            }
        }
        let mut places = vec![];
        for i in 0..9usize {
            let Ok(p) = client.create_resource::<Place, _, Self>(dh, 1, (manager.clone(), i))
            else {
                return;
            };
            manager.workspace(&p);
            p.id(format!("atlas-{}", i + 1));
            p.name((i + 1).to_string());
            p.coordinates((i as u32).to_ne_bytes().to_vec());
            p.capabilities(place::WorkspaceCapabilities::Activate);
            group.workspace_enter(&p);
            places.push(p);
        }
        let mut ws = WorkspaceClient {
            manager,
            group,
            places,
            active: None,
            pending: None,
        };
        ws.update(state.places.active);
        state.protocols.workspaces.push(ws);
    }
}
impl Dispatch<WorkspaceManager, ()> for Atlas {
    fn request(
        state: &mut Self,
        _: &Client,
        m: &WorkspaceManager,
        req: workspace::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match req {
            workspace::Request::Stop => {
                state.protocols.workspaces.retain(|ws| ws.manager != *m);
                m.finished();
            }
            workspace::Request::Commit => {
                if let Some(index) = state
                    .protocols
                    .workspaces
                    .iter_mut()
                    .find(|ws| ws.manager == *m)
                    .and_then(|ws| ws.pending.take())
                {
                    state.navigate(
                        Action::Visit(index),
                        state.start_time.elapsed().as_millis() as u32,
                    );
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<Group, ()> for Atlas {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &Group,
        _: group::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
impl Dispatch<Place, (WorkspaceManager, usize)> for Atlas {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Place,
        req: place::Request,
        (manager, index): &(WorkspaceManager, usize),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let place::Request::Activate = req {
            if let Some(ws) = state
                .protocols
                .workspaces
                .iter_mut()
                .find(|ws| ws.manager == *manager)
            {
                ws.pending = Some(*index);
            }
        }
    }
}
