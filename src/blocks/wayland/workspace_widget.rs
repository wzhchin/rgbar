use std::{borrow::Cow, collections::HashMap};

use chin_tools::AResult;
use chin_wayland_utils::{WLWorkspace, WLWorkspaceBehaiver, WLWorkspaceId};
pub use gtk::traits::{BoxExt, LabelExt, StyleContextExt, WidgetExt};

#[derive(Debug, PartialEq)]
pub struct WorkspaceWidget {
    workspace: WLWorkspace,
}

impl WorkspaceWidget {
    pub fn new(workspace: WLWorkspace) -> WorkspaceWidget {
        WorkspaceWidget { workspace }
    }
}

#[derive(Debug)]
pub struct WorkspaceContainer {
    pub workspace_widget_map: HashMap<WLWorkspaceId, WorkspaceWidget>,
    pub holder: gtk::Box,
    indicator: gtk::Label,
    output_name: String,
    current_workspace_id: Option<WLWorkspaceId>,
    dirty: bool,
}

impl WorkspaceContainer {
    pub fn new(output_name: String) -> AResult<Self> {
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .build();
        let indicator = gtk::Label::builder().build();
        indicator.style_context().add_class("ws");

        holder.style_context().add_class("wss");
        holder.pack_start(&indicator, false, true, 0);

        Ok(Self {
            workspace_widget_map: Default::default(),
            holder,
            output_name,
            current_workspace_id: Default::default(),
            indicator,
            dirty: true,
        })
    }

    pub fn on_workspace_overwrite(&mut self, workspace: &WLWorkspace) {
        let id = *workspace.get_id();
        let on_this = workspace
            .get_monitor_id()
            .is_some_and(|n| n == &self.output_name);

        if !on_this {
            if self.workspace_widget_map.remove(&id).is_some() {
                if self.current_workspace_id == Some(id) {
                    self.current_workspace_id = None;
                }
                self.dirty = true;
            }
            return;
        }

        if workspace.is_active() {
            self.current_workspace_id = Some(id);
        }
        self.workspace_widget_map
            .insert(id, WorkspaceWidget::new(workspace.clone()));
        self.dirty = true;
    }

    pub fn on_workspace_delete(&mut self, id: &WLWorkspaceId) {
        self.workspace_widget_map.remove(id);
        if self.current_workspace_id.as_ref() == Some(id) {
            self.current_workspace_id = None;
        }
        self.dirty = true;
    }

    pub fn on_workspaces_replace(&mut self, workspaces: &[WLWorkspace]) {
        self.workspace_widget_map.clear();
        self.current_workspace_id = None;
        for workspace in workspaces {
            self.on_workspace_overwrite(workspace);
        }
    }

    pub fn update_view(&mut self) {
        let indicator = self
            .current_workspace_id
            .and_then(|e| {
                self.workspace_widget_map.get(&e).and_then(|e| {
                    if e.workspace.output.as_ref() == Some(&self.output_name) {
                        Some(e)
                    } else {
                        None
                    }
                })
            })
            .map(|w| w.workspace.get_name())
            .unwrap_or(Cow::Borrowed("?"));
        self.indicator.set_label(
            format!(
                "{} / {}",
                indicator,
                self.workspace_widget_map
                    .iter()
                    .filter(|(_, ws)| ws.workspace.output.as_ref() == Some(&self.output_name))
                    .count()
            )
            .as_str(),
        );
        self.dirty = false;
    }
}
