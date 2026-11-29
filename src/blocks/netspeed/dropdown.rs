use std::cell::{Cell, RefCell};
use std::rc::Rc;

use human_bytes::human_bytes;

use crate::datahodler::channel::DualChannel;
use crate::prelude::*;

use super::wifi::{
    connect_wifi, disconnect_wifi, list_wifi_networks, set_wifi_enabled, WifiNetwork, WifiSnapshot,
};
use super::{NetspeedIn, NetspeedOut};

fn spawn_blocking_ui<T, F, C>(alive: Rc<Cell<bool>>, work: F, on_done: C)
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
    C: FnOnce(T) + 'static,
{
    let (tx, rx) = async_channel::bounded::<T>(1);
    std::thread::spawn(move || {
        let result = work();
        let _ = tx.send_blocking(result);
    });
    MainContext::ref_thread_default().spawn_local(async move {
        if let Ok(res) = rx.recv().await {
            if alive.get() {
                on_done(res);
            }
        }
    });
}

struct WifiDropdownCtx {
    alive: Rc<Cell<bool>>,
    busy: Rc<Cell<bool>>,
    updating_switch: Rc<Cell<bool>>,
    wifi_switch: gtk::Switch,
    scan_btn: gtk::Button,
    status_label: gtk::Label,
    list_box: gtk::Box,
    password_box: gtk::Box,
    password_title: gtk::Label,
    password_entry: gtk::Entry,
    pending_ssid: Rc<RefCell<Option<String>>>,
}

impl WifiDropdownCtx {
    fn set_status(&self, msg: &str, is_error: bool) {
        let ctx = self.status_label.style_context();
        if is_error {
            ctx.add_class("wifi-status-error");
        } else {
            ctx.remove_class("wifi-status-error");
        }
        if msg.is_empty() {
            self.status_label.hide();
        } else {
            self.status_label.set_text(msg);
            self.status_label.show();
        }
    }

    fn hide_password_prompt(&self) {
        *self.pending_ssid.borrow_mut() = None;
        self.password_entry.set_text("");
        self.password_box.hide();
    }

    fn show_password_prompt(&self, ssid: &str) {
        *self.pending_ssid.borrow_mut() = Some(ssid.to_string());
        self.password_title
            .set_text(&format!("Enter the password for “{ssid}”"));
        self.password_entry.set_text("");
        self.password_box.show_all();
        self.password_entry.grab_focus();
    }

    fn trigger_scan(self: &Rc<Self>, rescan: bool, show_loading_text: bool) {
        if show_loading_text {
            let status = if rescan {
                "Scanning for Wi-Fi…"
            } else {
                "Loading…"
            };
            self.set_status(status, false);
        }
        self.scan_btn.set_sensitive(false);

        let ctx = self.clone();
        spawn_blocking_ui(
            self.alive.clone(),
            move || list_wifi_networks(rescan),
            move |res| {
                ctx.scan_btn.set_sensitive(true);
                match res {
                    Ok(snapshot) => {
                        if show_loading_text && !ctx.busy.get() {
                            ctx.set_status("", false);
                        }
                        ctx.apply_snapshot(&snapshot);
                    }
                    Err(err) => {
                        ctx.set_status(&err, true);
                    }
                }
            },
        );
    }

    fn apply_snapshot(self: &Rc<Self>, snapshot: &WifiSnapshot) {
        self.updating_switch.set(true);
        self.wifi_switch.set_active(snapshot.enabled);
        self.updating_switch.set(false);

        for child in self.list_box.children() {
            self.list_box.remove(&child);
        }

        if !snapshot.enabled {
            self.hide_password_prompt();
            let lbl = gtk::Label::new(Some("Wi-Fi is off"));
            lbl.set_halign(gtk::Align::Center);
            lbl.style_context().add_class("dropdown-empty-hint");
            self.list_box.pack_start(&lbl, false, false, 12);
            self.list_box.show_all();
            return;
        }

        if snapshot.networks.is_empty() {
            let lbl = gtk::Label::new(Some("No networks found. Scan again."));
            lbl.set_halign(gtk::Align::Center);
            lbl.style_context().add_class("dropdown-empty-hint");
            self.list_box.pack_start(&lbl, false, false, 12);
            self.list_box.show_all();
            return;
        }

        for net in &snapshot.networks {
            let row = self.build_network_row(net);
            self.list_box.pack_start(&row, false, false, 0);
        }
        self.list_box.show_all();
    }

    fn build_network_row(self: &Rc<Self>, net: &WifiNetwork) -> gtk::Widget {
        if net.in_use {
            let row = gtk::Box::new(Orientation::Horizontal, 8);
            row.style_context().add_class("dropdown-list-item");
            row.style_context().add_class("dropdown-item-active");

            let icon = gtk::Label::new(Some(net.signal_icon()));
            icon.style_context().add_class("dropdown-item-icon");

            let ssid_lbl = gtk::Label::new(Some(&net.ssid));
            ssid_lbl.set_halign(gtk::Align::Start);
            ssid_lbl.set_ellipsize(EllipsizeMode::End);
            ssid_lbl.set_max_width_chars(22);
            ssid_lbl.style_context().add_class("dropdown-item-label");

            let badge = gtk::Label::new(Some("Connected"));
            badge.style_context().add_class("wifi-connected-badge");

            let sig_lbl = gtk::Label::new(Some(&format!("{}%", net.signal)));
            sig_lbl.style_context().add_class("wifi-signal-pct");

            let disconn_btn = gtk::Button::with_label("Disconnect");
            disconn_btn.style_context().add_class("wifi-disconnect-btn");

            let ctx = self.clone();
            let ssid = net.ssid.clone();
            disconn_btn.connect_clicked(move |_| {
                ctx.do_disconnect(ssid.clone());
            });

            row.pack_start(&icon, false, false, 0);
            row.pack_start(&ssid_lbl, true, true, 0);
            row.pack_end(&disconn_btn, false, false, 0);
            row.pack_end(&sig_lbl, false, false, 0);
            row.pack_end(&badge, false, false, 0);
            return row.upcast();
        }

        let btn = gtk::Button::new();
        btn.style_context().add_class("dropdown-list-item");

        let row = gtk::Box::new(Orientation::Horizontal, 8);

        let icon = gtk::Label::new(Some(net.signal_icon()));
        icon.style_context().add_class("dropdown-item-icon");

        let ssid_lbl = gtk::Label::new(Some(&net.ssid));
        ssid_lbl.set_halign(gtk::Align::Start);
        ssid_lbl.set_ellipsize(EllipsizeMode::End);
        ssid_lbl.set_max_width_chars(24);
        ssid_lbl.style_context().add_class("dropdown-item-label");

        let sig_lbl = gtk::Label::new(Some(&format!("{}%", net.signal)));
        sig_lbl.style_context().add_class("wifi-signal-pct");

        row.pack_start(&icon, false, false, 0);
        row.pack_start(&ssid_lbl, true, true, 0);
        row.pack_end(&sig_lbl, false, false, 0);

        if net.is_secured() {
            let lock_lbl = gtk::Label::new(Some("󰌾"));
            lock_lbl.style_context().add_class("wifi-lock-icon");
            row.pack_end(&lock_lbl, false, false, 0);
        }

        if net.is_saved {
            let saved_lbl = gtk::Label::new(Some("Saved"));
            saved_lbl.style_context().add_class("wifi-saved-tag");
            row.pack_end(&saved_lbl, false, false, 0);
        }

        btn.add(&row);

        let ctx = self.clone();
        let ssid = net.ssid.clone();
        let is_saved = net.is_saved;
        let is_secured = net.is_secured();
        btn.connect_clicked(move |_| {
            if is_saved || !is_secured {
                ctx.hide_password_prompt();
                ctx.do_connect(ssid.clone(), None, is_saved);
            } else {
                ctx.show_password_prompt(&ssid);
            }
        });

        btn.upcast()
    }

    fn do_connect(self: &Rc<Self>, ssid: String, password: Option<String>, is_saved: bool) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.set_status(&format!("Connecting to {ssid}…"), false);

        let ctx = self.clone();
        let ssid_bg = ssid.clone();
        spawn_blocking_ui(
            self.alive.clone(),
            move || connect_wifi(&ssid_bg, password.as_deref(), is_saved),
            move |res| {
                ctx.busy.set(false);
                match res {
                    Ok(()) => {
                        ctx.hide_password_prompt();
                        ctx.set_status(&format!("Connected to {ssid}"), false);
                        ctx.trigger_scan(false, false);
                    }
                    Err(err) => {
                        ctx.set_status(&format!("Could not connect. {err}"), true);
                        // If a saved connection failed (e.g. password changed), offer password entry
                        if is_saved {
                            ctx.show_password_prompt(&ssid);
                        }
                    }
                }
            },
        );
    }

    fn do_disconnect(self: &Rc<Self>, ssid: String) {
        if self.busy.get() {
            return;
        }
        self.busy.set(true);
        self.set_status(&format!("Disconnecting from {ssid}…"), false);

        let ctx = self.clone();
        let ssid_bg = ssid.clone();
        spawn_blocking_ui(
            self.alive.clone(),
            move || disconnect_wifi(&ssid_bg),
            move |res| {
                ctx.busy.set(false);
                match res {
                    Ok(()) => {
                        ctx.set_status(&format!("Disconnected from {ssid}"), false);
                        ctx.trigger_scan(false, false);
                    }
                    Err(err) => {
                        ctx.set_status(&format!("Could not disconnect. {err}"), true);
                    }
                }
            },
        );
    }
}

pub fn build_wifi_dropdown(dualchannel: DualChannel<NetspeedOut, NetspeedIn>) -> gtk::Widget {
    let root = gtk::Box::new(Orientation::Vertical, 10);
    root.set_width_request(360);
    root.style_context().add_class("wifi-dropdown");

    // ── Header ───────────────────────────────────────────────────
    let header = gtk::Box::new(Orientation::Horizontal, 8);

    let title_col = gtk::Box::new(Orientation::Vertical, 1);
    let title_lbl = gtk::Label::new(Some("Wi-Fi Networks"));
    title_lbl.set_halign(gtk::Align::Start);
    title_lbl.style_context().add_class("dropdown-section-title");

    let speed_lbl = gtk::Label::new(Some("↑ 0 B/s  ·  ↓ 0 B/s"));
    speed_lbl.set_halign(gtk::Align::Start);
    speed_lbl.style_context().add_class("wifi-speed-sub");

    title_col.pack_start(&title_lbl, false, false, 0);
    title_col.pack_start(&speed_lbl, false, false, 0);

    let scan_btn = gtk::Button::with_label("󰑐 Scan");
    scan_btn.set_valign(gtk::Align::Center);
    scan_btn.style_context().add_class("wifi-scan-btn");

    let wifi_switch = gtk::Switch::new();
    wifi_switch.set_valign(gtk::Align::Center);
    wifi_switch.set_active(true);

    header.pack_start(&title_col, true, true, 0);
    header.pack_end(&wifi_switch, false, false, 0);
    header.pack_end(&scan_btn, false, false, 0);
    root.pack_start(&header, false, false, 0);

    // ── Status Banner ────────────────────────────────────────────
    let status_label = gtk::Label::new(None);
    status_label.set_halign(gtk::Align::Start);
    status_label.set_line_wrap(true);
    status_label.set_max_width_chars(42);
    status_label.set_no_show_all(true);
    status_label.style_context().add_class("wifi-status-banner");
    root.pack_start(&status_label, false, false, 0);

    // ── Inline Password Entry Box (hidden until needed) ──────────
    let password_box = gtk::Box::new(Orientation::Vertical, 6);
    password_box.style_context().add_class("wifi-password-box");
    password_box.set_no_show_all(true);

    let password_title = gtk::Label::new(None);
    password_title.set_halign(gtk::Align::Start);
    password_title
        .style_context()
        .add_class("wifi-password-title");

    let pwd_row = gtk::Box::new(Orientation::Horizontal, 6);
    let password_entry = gtk::Entry::new();
    password_entry.set_visibility(false);
    password_entry.set_placeholder_text(Some("Wi-Fi password"));
    password_entry.set_hexpand(true);
    password_entry
        .style_context()
        .add_class("wifi-password-entry");

    let connect_btn = gtk::Button::with_label("Connect");
    connect_btn.style_context().add_class("wifi-connect-btn");

    let cancel_btn = gtk::Button::with_label("Cancel");
    cancel_btn.style_context().add_class("wifi-cancel-btn");

    pwd_row.pack_start(&password_entry, true, true, 0);
    pwd_row.pack_start(&connect_btn, false, false, 0);
    pwd_row.pack_start(&cancel_btn, false, false, 0);

    password_box.pack_start(&password_title, false, false, 0);
    password_box.pack_start(&pwd_row, false, false, 0);
    root.pack_start(&password_box, false, false, 0);

    let sep = gtk::Separator::new(Orientation::Horizontal);
    sep.style_context().add_class("dropdown-separator");
    root.pack_start(&sep, false, false, 0);

    // ── Scrollable Wi-Fi List ────────────────────────────────────
    let scrolled = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scrolled.set_propagate_natural_height(true);
    scrolled.set_max_content_height(280);
    scrolled.set_min_content_height(100);
    scrolled.style_context().add_class("wifi-scroll");

    let list_box = gtk::Box::new(Orientation::Vertical, 3);
    list_box.style_context().add_class("wifi-list");
    scrolled.add(&list_box);
    root.pack_start(&scrolled, true, true, 0);

    let alive = Rc::new(Cell::new(true));
    {
        let alive_destroy = alive.clone();
        root.connect_destroy(move |_| {
            alive_destroy.set(false);
        });
    }

    let ctx = Rc::new(WifiDropdownCtx {
        alive: alive.clone(),
        busy: Rc::new(Cell::new(false)),
        updating_switch: Rc::new(Cell::new(false)),
        wifi_switch: wifi_switch.clone(),
        scan_btn: scan_btn.clone(),
        status_label,
        list_box,
        password_box,
        password_title,
        password_entry: password_entry.clone(),
        pending_ssid: Rc::new(RefCell::new(None)),
    });

    // Scan button
    {
        let ctx_scan = ctx.clone();
        scan_btn.connect_clicked(move |_| {
            ctx_scan.trigger_scan(true, true);
        });
    }

    // Wi-Fi radio switch
    {
        let ctx_sw = ctx.clone();
        wifi_switch.connect_state_set(move |_, enabled| {
            if ctx_sw.updating_switch.get() {
                return Propagation::Proceed;
            }
            let status = if enabled {
                "Turning Wi-Fi on…"
            } else {
                "Turning Wi-Fi off…"
            };
            ctx_sw.set_status(status, false);
            let ctx_done = ctx_sw.clone();
            spawn_blocking_ui(
                ctx_sw.alive.clone(),
                move || set_wifi_enabled(enabled),
                move |res| match res {
                    Ok(()) => {
                        ctx_done.set_status("", false);
                        ctx_done.trigger_scan(enabled, enabled);
                    }
                    Err(err) => {
                        ctx_done.set_status(&err, true);
                        ctx_done.trigger_scan(false, false);
                    }
                },
            );
            Propagation::Proceed
        });
    }

    // Password submit & cancel
    {
        let ctx_submit = ctx.clone();
        let submit = Rc::new(move || {
            let ssid = ctx_submit.pending_ssid.borrow().clone();
            if let Some(ssid) = ssid {
                let pwd = ctx_submit.password_entry.text().to_string();
                if pwd.is_empty() {
                    ctx_submit.set_status("Enter a password", true);
                    return;
                }
                ctx_submit.do_connect(ssid, Some(pwd), false);
            }
        });

        let submit_btn = submit.clone();
        connect_btn.connect_clicked(move |_| submit_btn());

        let submit_enter = submit.clone();
        password_entry.connect_activate(move |_| submit_enter());
    }

    {
        let ctx_cancel = ctx.clone();
        cancel_btn.connect_clicked(move |_| {
            ctx_cancel.hide_password_prompt();
            ctx_cancel.set_status("", false);
        });
    }

    // Live network speed readout while open
    {
        let mut receiver = dualchannel.out_sender.new_receiver();
        let alive_live = alive.clone();
        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                let msg = match receiver.recv().await {
                    Ok(msg) => msg,
                    Err(async_broadcast::RecvError::Overflowed(_)) => continue,
                    Err(async_broadcast::RecvError::Closed) => break,
                };
                if !alive_live.get() {
                    break;
                }
                let NetspeedOut::NetspeedDiff(up, down) = msg;
                speed_lbl.set_text(&format!(
                    "↑ {}/s  ·  ↓ {}/s",
                    human_bytes(up),
                    human_bytes(down)
                ));
            }
        });
    }

    // Immediately load cached Wi-Fi list, then trigger a background rescan
    ctx.trigger_scan(false, true);
    {
        let ctx_rescan = ctx.clone();
        timeout_add_local(std::time::Duration::from_millis(200), move || {
            if ctx_rescan.alive.get() && !ctx_rescan.busy.get() && ctx_rescan.wifi_switch.is_active()
            {
                ctx_rescan.trigger_scan(true, false);
            }
            ControlFlow::Break
        });
    }

    root.upcast()
}
