use crate::application::MonitorInfo;
use crate::blocks::manager::BlockManager;
use crate::blocks::Block;
use crate::prelude::*;
use crate::widgets::dropdown::DropdownHost;
use gtk_layer_shell::Edge;
use gtk_layer_shell::LayerShell;

#[derive(Clone, Default)]
pub struct WidgetShareInfo {
    pub plug_name: Option<String>,
}

pub struct RGBWindow {
    window: ApplicationWindow,
    monitor_info: MonitorInfo,
    share_info: WidgetShareInfo,
    dropdown_host: DropdownHost,
}

impl RGBWindow {
    pub(crate) fn new(application: &Application, monitor_info: &MonitorInfo) -> AResult<Self> {
        let window = ApplicationWindow::new(application);

        window.init_layer_shell();
        window.set_layer(gtk_layer_shell::Layer::Top);
        window.auto_exclusive_zone_enable();

        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.set_anchor(Edge::Bottom, false);
        window.set_namespace("gtk-layer-shell");

        window.set_monitor(&monitor_info.monitor);
        window.set_app_paintable(true);

        let share_info = WidgetShareInfo {
            plug_name: monitor_info.plug_name.clone(),
        };

        let dropdown_host = DropdownHost::new(&window, &monitor_info.monitor);

        let mi = monitor_info.clone();
        window.connect_destroy(move |_| {
            log::info!("window is destroied {:?}", mi);
        });

        Ok(Self {
            window,
            share_info,
            monitor_info: monitor_info.clone(),
            dropdown_host,
        })
    }

    fn pack_block<B: Block>(&self, bar: &gtk::Box, block: &B) {
        let widget = block.widget(&self.share_info);
        widget.style_context().add_class("block");
        let mounted = if let Some(factory) = block.dropdown(&self.share_info) {
            self.dropdown_host.bind_trigger(widget, factory)
        } else {
            widget
        };
        bar.pack_end(&mounted, false, false, 0);
    }

    pub(crate) fn inject_widgets(&self, bm: &BlockManager) {
        let share_info = &self.share_info;
        log::info!(
            "create bar window for monitor-{} {:?}",
            self.monitor_info.num,
            share_info.plug_name
        );

        let bar = gtk::Box::new(Orientation::Horizontal, 10);

        bar.style_context().add_class("bar");

        self.pack_block(&bar, &bm.time_block);

        if let Some(ref battery_block) = bm.battery_block {
            self.pack_block(&bar, battery_block);
        }

        self.pack_block(&bar, &bm.vol_block);
        self.pack_block(&bar, &bm.cpu_block);
        self.pack_block(&bar, &bm.memory_block);
        self.pack_block(&bar, &bm.net_block);
        self.pack_block(&bar, &bm.temp_block);

        let wayland = bm.wayland_block.widget(share_info);
        let wayland = if let Some(factory) = bm.wayland_block.dropdown(share_info) {
            self.dropdown_host.bind_trigger(wayland, factory)
        } else {
            wayland
        };
        bar.pack_start(&wayland, false, false, 0);

        self.window.add(&bar);
        bar.show_all();

        let window = self.window.clone();
        idle_add_local_once(move || {
            window.show();
        });
    }
}
