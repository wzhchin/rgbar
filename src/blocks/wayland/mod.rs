pub mod window_widget;
pub mod workspace_widget;

use std::time::Duration;

use chin_wayland_utils::{WLCompositor, WLCompositorBehavier, WLEvent, WLWindow, WLWorkspace};

use crate::blocks::wayland::window_widget::WindowContainer;
use crate::blocks::wayland::workspace_widget::WorkspaceContainer;
use crate::datahodler::channel::DualChannel;
use crate::datahodler::channel::MSender;
use crate::window::WidgetShareInfo;

use super::Block;

use crate::prelude::*;

use log::error;

fn emit_wl_events(sender: &MSender<OutEvent>, comp: &WLCompositor, events: Vec<WLEvent>) {
    let mut dropped = false;
    for ele in events {
        match sender.send(OutEvent::WLEvent(ele)) {
            Ok(Some(_)) => dropped = true,
            Ok(None) => {}
            Err(e) => {
                log::error!("unable to send wl event: {e}");
                dropped = true;
            }
        }
    }
    if dropped {
        log::warn!("wayland event overflow; sending compositor snapshot");
        send_snapshot(sender, comp);
    }
}

fn send_snapshot(sender: &MSender<OutEvent>, comp: &WLCompositor) {
    match (comp.fetch_all_workspaces(), comp.fetch_all_windows()) {
        (Ok(workspaces), Ok(windows)) => {
            if let Err(e) = sender.send(OutEvent::Snapshot {
                workspaces,
                windows,
            }) {
                log::error!("unable to send snapshot: {e}");
            }
        }
        (Err(e), _) | (_, Err(e)) => {
            log::error!("unable to read compositor snapshot: {e}");
        }
    }
}

#[derive(Clone)]
pub enum OutEvent {
    WLEvent(WLEvent),
    Snapshot {
        workspaces: Vec<WLWorkspace>,
        windows: Vec<WLWindow>,
    },
}

#[derive(Clone)]
pub enum InEvent {}

pub struct WaylandBlock {
    dualchannel: DualChannel<OutEvent, InEvent>,
}

impl Block for WaylandBlock {
    type Out = OutEvent;
    type In = InEvent;

    fn run(&mut self) -> AResult<()> {
        let sender = self.dualchannel.get_out_sender();

        std::thread::spawn(move || loop {
            let mut comp = match WLCompositor::new() {
                Ok(c) => c,
                Err(e) => {
                    log::error!("niri compositor init failed: {e}");
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            };

            let result = chin_wayland_utils::niri::event_stream::handle_event_stream(|event| {
                if let Some(events) = comp.handle_event(event) {
                    emit_wl_events(&sender, &comp, events);
                }
            });
            match result {
                Ok(()) => log::warn!("niri event-stream ended"),
                Err(e) => log::error!("niri event-stream: {e}"),
            }
            std::thread::sleep(Duration::from_secs(2));
        });

        let in_receiver = self.dualchannel.get_in_receiver();
        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                if let Ok(msg) = in_receiver.recv().await {
                    match msg {}
                }
            }
        });

        Ok(())
    }

    fn widget(&self, share_info: &WidgetShareInfo) -> Widget {
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .build();
        holder.style_context().add_class("wm");

        let Some(output_name) = share_info.plug_name.clone() else {
            log::error!("no monitor plug name; skipping wayland workspace/window widgets");
            return holder.upcast();
        };

        let mut workspace_container = WorkspaceContainer::new(output_name.clone()).unwrap();

        let mut window_container = WindowContainer::new(output_name.clone());

        holder.pack_start(&workspace_container.holder, false, false, 0);

        holder.pack_start(&window_container.holder, false, false, 0);

        let mut receiver = self.dualchannel.get_out_receiver().clone();

        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                match receiver.recv().await {
                    Ok(msg) => {
                        match msg {
                            OutEvent::Snapshot {
                                workspaces,
                                windows,
                            } => {
                                workspace_container.on_workspaces_replace(&workspaces);
                                for workspace in &workspaces {
                                    window_container.on_workspace_change(workspace);
                                }
                                window_container.on_windows_replace(&windows);
                            }
                            OutEvent::WLEvent(event) => {
                                log::debug!("Receive wm event: {:?}", event);

                                match event {
                                    WLEvent::WorkspaceDelete(id) => {
                                        workspace_container.on_workspace_delete(&id);
                                    }
                                    WLEvent::WorkspaceOverwrite(workspace) => {
                                        workspace_container.on_workspace_overwrite(&workspace);
                                        window_container.on_workspace_change(&workspace);
                                    }
                                    WLEvent::WindowDelete(id) => {
                                        window_container.on_window_delete(&id);
                                    }
                                    WLEvent::WindowOverwrite(window) => {
                                        window_container.on_window_overwrite(&window);
                                    }
                                    WLEvent::MonitorDelete(_) => {}
                                    WLEvent::MonitorOverwrite(_) => {}
                                }
                            }
                        }
                        window_container.update_view();
                        workspace_container.update_view();
                    }
                    Err(err) => {
                        error!("unable to receive message: {}", err)
                    }
                }
            }
        });

        holder.clone().upcast()
    }
}

impl WaylandBlock {
    pub fn new() -> Self {
        Self {
            dualchannel: DualChannel::new(256),
        }
    }
}
