use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::datahodler::channel::DualChannel;
use crate::prelude::*;

use super::pulse::{
    refresh_all_devices, set_default_device, set_device_mute, set_device_volume_percent,
    snapshot_devices, AudioDeviceSnapshot,
};
use super::{DeviceKind, PulseBM, PulseWM};

struct SectionWidgets {
    kind: DeviceKind,
    active_name: Rc<RefCell<Option<String>>>,
    active_muted: Rc<Cell<bool>>,
    updating_ui: Rc<Cell<bool>>,
    mute_btn: gtk::Button,
    scale: gtk::Scale,
    percent_label: gtk::Label,
    active_device_label: gtk::Label,
    list_box: gtk::Box,
    last_list_sig: RefCell<Vec<(String, String, bool)>>,
}

impl SectionWidgets {
    fn new(kind: DeviceKind, title: &str, max_vol: f64) -> (gtk::Box, Self) {
        let container = gtk::Box::new(Orientation::Vertical, 6);
        container.style_context().add_class("audio-section");

        let header = gtk::Box::new(Orientation::Horizontal, 8);
        let title_label = gtk::Label::new(Some(title));
        title_label.set_halign(gtk::Align::Start);
        title_label
            .style_context()
            .add_class("dropdown-section-title");

        let active_device_label = gtk::Label::new(None);
        active_device_label.set_halign(gtk::Align::End);
        active_device_label.set_ellipsize(EllipsizeMode::End);
        active_device_label.set_max_width_chars(24);
        active_device_label
            .style_context()
            .add_class("audio-active-name");

        header.pack_start(&title_label, false, false, 0);
        header.pack_end(&active_device_label, true, true, 0);
        container.pack_start(&header, false, false, 0);

        // Slider row
        let slider_row = gtk::Box::new(Orientation::Horizontal, 8);
        slider_row.style_context().add_class("audio-slider-row");

        let mute_btn = gtk::Button::with_label(default_icon(kind, false, 50));
        mute_btn.style_context().add_class("audio-mute-btn");

        let scale = gtk::Scale::with_range(Orientation::Horizontal, 0.0, max_vol, 1.0);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.style_context().add_class("audio-scale");
        if max_vol > 100.0 {
            scale.add_mark(100.0, gtk::PositionType::Bottom, None);
        }

        let percent_label = gtk::Label::new(Some("--%"));
        percent_label.set_halign(gtk::Align::End);
        percent_label.style_context().add_class("audio-percent");

        slider_row.pack_start(&mute_btn, false, false, 0);
        slider_row.pack_start(&scale, true, true, 0);
        slider_row.pack_end(&percent_label, false, false, 0);
        container.pack_start(&slider_row, false, false, 0);

        // Device list
        let list_box = gtk::Box::new(Orientation::Vertical, 3);
        list_box.style_context().add_class("audio-device-list");
        container.pack_start(&list_box, false, false, 0);

        let active_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let active_muted = Rc::new(Cell::new(false));
        let updating_ui = Rc::new(Cell::new(false));

        // Mute click
        {
            let active_name_m = active_name.clone();
            let active_muted_m = active_muted.clone();
            mute_btn.connect_clicked(move |_| {
                if let Some(name) = active_name_m.borrow().clone() {
                    let next_mute = !active_muted_m.get();
                    active_muted_m.set(next_mute);
                    let _ = set_device_mute(kind, name, next_mute);
                }
            });
        }

        // Scale drag
        {
            let active_name_s = active_name.clone();
            let updating_s = updating_ui.clone();
            let pct_s = percent_label.clone();
            scale.connect_value_changed(move |sc| {
                if updating_s.get() {
                    return;
                }
                let val = sc.value().round().clamp(0.0, max_vol) as u32;
                pct_s.set_text(&format!("{}%", val));
                if let Some(name) = active_name_s.borrow().clone() {
                    let _ = set_device_volume_percent(kind, name, val);
                }
            });
        }

        let widgets = Self {
            kind,
            active_name,
            active_muted,
            updating_ui,
            mute_btn,
            scale,
            percent_label,
            active_device_label,
            list_box,
            last_list_sig: RefCell::new(Vec::new()),
        };

        (container, widgets)
    }

    fn sync(&self) {
        let devices = snapshot_devices(self.kind);
        let active = devices
            .iter()
            .find(|d| d.is_default)
            .or_else(|| devices.first());

        if let Some(dev) = active {
            *self.active_name.borrow_mut() = Some(dev.name.clone());
            self.active_muted.set(dev.muted);
            self.active_device_label.set_text(&dev.description);
            self.mute_btn
                .set_label(default_icon(self.kind, dev.muted, dev.volume_percent));
            let mute_ctx = self.mute_btn.style_context();
            if dev.muted {
                mute_ctx.add_class("audio-mute-btn-muted");
            } else {
                mute_ctx.remove_class("audio-mute-btn-muted");
            }
            self.percent_label
                .set_text(&format!("{}%", dev.volume_percent));

            self.updating_ui.set(true);
            let current = self.scale.value().round() as u32;
            if current != dev.volume_percent {
                self.scale.set_value(dev.volume_percent as f64);
            }
            self.updating_ui.set(false);
            self.scale.set_sensitive(true);
            self.mute_btn.set_sensitive(true);
        } else {
            *self.active_name.borrow_mut() = None;
            self.active_device_label.set_text("No available device");
            self.percent_label.set_text("--%");
            self.scale.set_sensitive(false);
            self.mute_btn.set_sensitive(false);
        }

        let new_sig: Vec<(String, String, bool)> = devices
            .iter()
            .map(|d| (d.name.clone(), d.description.clone(), d.is_default))
            .collect();

        if *self.last_list_sig.borrow() != new_sig {
            *self.last_list_sig.borrow_mut() = new_sig;
            self.rebuild_list(&devices);
        }
    }

    fn rebuild_list(&self, devices: &[AudioDeviceSnapshot]) {
        for child in self.list_box.children() {
            self.list_box.remove(&child);
        }

        if devices.is_empty() {
            let empty = gtk::Label::new(Some("No devices found"));
            empty.set_halign(gtk::Align::Start);
            empty.style_context().add_class("dropdown-empty-hint");
            self.list_box.pack_start(&empty, false, false, 0);
            self.list_box.show_all();
            return;
        }

        for dev in devices {
            let row_btn = gtk::Button::new();
            row_btn.style_context().add_class("dropdown-list-item");
            if dev.is_default {
                row_btn.style_context().add_class("dropdown-item-active");
            }

            let row_box = gtk::Box::new(Orientation::Horizontal, 8);
            let icon_lbl = gtk::Label::new(Some(device_icon(dev)));
            icon_lbl.style_context().add_class("dropdown-item-icon");

            let desc_lbl = gtk::Label::new(Some(&dev.description));
            desc_lbl.set_halign(gtk::Align::Start);
            desc_lbl.set_ellipsize(EllipsizeMode::End);
            desc_lbl.set_max_width_chars(30);
            desc_lbl.style_context().add_class("dropdown-item-label");

            row_box.pack_start(&icon_lbl, false, false, 0);
            row_box.pack_start(&desc_lbl, true, true, 0);

            if dev.is_default {
                let check = gtk::Label::new(Some("✓"));
                check.style_context().add_class("dropdown-item-check");
                row_box.pack_end(&check, false, false, 0);
            }

            row_btn.add(&row_box);

            let kind = dev.kind;
            let name = dev.name.clone();
            row_btn.connect_clicked(move |_| {
                let _ = set_default_device(kind, name.clone());
            });

            self.list_box.pack_start(&row_btn, false, false, 0);
        }

        self.list_box.show_all();
    }
}

fn default_icon(kind: DeviceKind, muted: bool, vol: u32) -> &'static str {
    match kind {
        DeviceKind::Sink => {
            if muted {
                "󰖁"
            } else if vol == 0 {
                "󰕿"
            } else if vol <= 50 {
                "󰖀"
            } else {
                "󰕾"
            }
        }
        DeviceKind::Source => {
            if muted {
                "󰍭"
            } else {
                "󰍬"
            }
        }
    }
}

fn device_icon(dev: &AudioDeviceSnapshot) -> &'static str {
    match dev.kind {
        DeviceKind::Source => "󰍬",
        DeviceKind::Sink => {
            let ff = dev.form_factor.as_deref().unwrap_or("");
            let port = dev.active_port.as_deref().unwrap_or("");
            if ff.contains("headset") || port.contains("headset") {
                "󰋎"
            } else if ff.contains("headphone") || port.contains("headphone") {
                "󰋋"
            } else if port.contains("hdmi") {
                "󰡁"
            } else {
                "󰓃"
            }
        }
    }
}

pub fn build_audio_dropdown(dualchannel: DualChannel<PulseWM, PulseBM>) -> gtk::Widget {
    let _ = refresh_all_devices();

    let root = gtk::Box::new(Orientation::Vertical, 10);
    root.set_width_request(340);
    root.style_context().add_class("audio-dropdown");

    let (out_box, out_widgets) = SectionWidgets::new(DeviceKind::Sink, "Output Devices", 150.0);
    let sep = gtk::Separator::new(Orientation::Horizontal);
    sep.style_context().add_class("dropdown-separator");
    let (in_box, in_widgets) = SectionWidgets::new(DeviceKind::Source, "Input Devices", 100.0);

    root.pack_start(&out_box, false, false, 0);
    root.pack_start(&sep, false, false, 0);
    root.pack_start(&in_box, false, false, 0);

    let out_widgets = Rc::new(out_widgets);
    let in_widgets = Rc::new(in_widgets);

    out_widgets.sync();
    in_widgets.sync();

    let alive = Rc::new(Cell::new(true));
    {
        let alive_destroy = alive.clone();
        root.connect_destroy(move |_| {
            alive_destroy.set(false);
        });
    }

    // Live updates from PulseAudio events while open
    {
        let mut receiver = dualchannel.out_sender.new_receiver();
        let out_live = out_widgets.clone();
        let in_live = in_widgets.clone();
        let alive_live = alive.clone();

        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                match receiver.recv().await {
                    Ok(_) => {}
                    Err(async_broadcast::RecvError::Overflowed(_)) => {}
                    Err(async_broadcast::RecvError::Closed) => break,
                }
                if !alive_live.get() {
                    break;
                }
                out_live.sync();
                in_live.sync();
            }
        });
    }

    // One-shot refresh shortly after open in case async ListAllDevices completes
    {
        let out_init = out_widgets.clone();
        let in_init = in_widgets.clone();
        let alive_init = alive.clone();
        timeout_add_local(std::time::Duration::from_millis(120), move || {
            if alive_init.get() {
                out_init.sync();
                in_init.sync();
            }
            ControlFlow::Break
        });
    }

    root.upcast()
}
