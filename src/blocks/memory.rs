use std::str::FromStr;
use std::cell::RefCell;
use std::rc::Rc;

use crate::prelude::*;
use chin_tools::AResult;

use human_bytes::human_bytes;

use crate::window::WidgetShareInfo;
use crate::util::gtk_icon_loader::StatusName;
use crate::util::{fileutil, gtk_icon_loader};
use crate::widgets::chart::{Chart, Column, OverlayBackdrop};

use super::Block;

#[derive(Clone)]
pub enum MemoryOut {
    MemoryUsage {
        used: usize,
        total: usize,
        swap_used: usize,
        swap_total: usize,
    },
}

#[derive(Clone)]
pub enum MemoryIn {}

pub struct MemoryBlock {
    dualchannel: DualChannel<MemoryOut, MemoryIn>,
}

impl MemoryBlock {
    pub fn new() -> Self {
        MemoryBlock {
            dualchannel: DualChannel::new(100),
        }
    }
}

impl Block for MemoryBlock {
    type Out = MemoryOut;

    type In = MemoryIn;

    fn run(&mut self) -> AResult<()> {
        let sender = self.dualchannel.get_out_sender();

        timeout_add_seconds_local(1, move || {
            let mem_state = Memstate::new().unwrap();

            let mem_total = mem_state.mem_total * 1024;
            let mem_used = mem_total.saturating_sub(mem_state.mem_available * 1024);

            let swap_total = mem_state.swap_total * 1024;
            let swap_free = mem_state.swap_free * 1024;
            let swap_cached = mem_state.swap_cached * 1024;
            let swap_used = swap_total.saturating_sub(swap_free + swap_cached);

            sender
                .send(MemoryOut::MemoryUsage {
                    used: mem_used,
                    total: mem_total,
                    swap_used,
                    swap_total,
                })
                .unwrap();

            ControlFlow::Continue
        });

        Ok(())
    }

    fn widget(&self, _share_info: &WidgetShareInfo) -> gtk::Widget {
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .hexpand(false)
            .build();

        let icon = gtk_icon_loader::load_fixed_status_image(StatusName::RAM);

        let mut receiver = self.dualchannel.get_out_receiver();

        let mem_columns = Column::new("mem", 100.0, 30, RGBA::new(0.22, 0.36, 0.52, 0.52));
        let chart = Chart::builder()
            .with_width(42)
            .with_line_width(1.0)
            .with_class("mem-chart")
            .with_overlay_backdrop(OverlayBackdrop::Pill)
            .with_columns(mem_columns.clone());
        chart.draw_in_seconds(1);

        holder.pack_start(&icon, false, false, 0);
        holder.pack_end(&chart.drawing_box, false, false, 0);

        let tooltip_used = Rc::new(RefCell::new((0usize, 0usize, 0usize, 0usize)));
        let tooltip_used_clone = tooltip_used.clone();
        holder.set_has_tooltip(true);
        holder.connect_query_tooltip(move |_widget, _x, _y, _keyboard, tooltip| {
            let (used, total, swap_used, swap_total) = *tooltip_used_clone.borrow();
            let mem_pct = if total > 0 { used * 100 / total } else { 0 };
            let mut text = format!(
                "MEM: {} / {} ({}%)",
                human_bytes(used as f64),
                human_bytes(total as f64),
                mem_pct,
            );
            if swap_total > 0 {
                let swap_pct = swap_used * 100 / swap_total;
                text.push_str(&format!(
                    "\nSWAP: {} / {} ({}%)",
                    human_bytes(swap_used as f64),
                    human_bytes(swap_total as f64),
                    swap_pct,
                ));
            }
            tooltip.set_text(Some(&text));
            true
        });

        MainContext::ref_thread_default().spawn_local(async move {
            loop {
                if let Ok(msg) = receiver.recv().await {
                    match msg {
                        MemoryOut::MemoryUsage {
                            used,
                            total,
                            swap_used,
                            swap_total,
                        } => {
                            let mem_pct = if total > 0 {
                                (used as f64 * 100.0) / total as f64
                            } else {
                                0.0
                            };
                            mem_columns.add_value(mem_pct);
                            chart.set_overlay_text(Some(format!("{:.0}%", mem_pct)));
                            *tooltip_used.borrow_mut() = (used, total, swap_used, swap_total);
                        }
                    }
                }
            }
        });

        holder.upcast()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Memstate {
    mem_total: usize,
    mem_free: usize,
    mem_available: usize,
    buffers: usize,
    pagecache: usize,
    s_reclaimable: usize,
    shmem: usize,
    swap_total: usize,
    swap_free: usize,
    swap_cached: usize,
    zfs_arc_cache: usize,
    zfs_arc_min: usize,
}

impl Memstate {
    fn new() -> AResult<Self> {
        // Reference: https://www.kernel.org/doc/Documentation/filesystems/proc.txt

        let mut mem_state = Memstate::default();

        fileutil::read_lines("/proc/meminfo")
            .expect("unable to open /proc/meminfo ?")
            .for_each(|line| {
                let line = line.unwrap_or("".to_string());

                let mut words = line.split_whitespace();

                let name = match words.next() {
                    Some(name) => name,
                    None => {
                        return;
                    }
                };
                let val = words
                    .next()
                    .and_then(|x| usize::from_str(x).ok())
                    .expect("failed to parse /proc/meminfo");

                match name {
                    "MemTotal:" => {
                        mem_state.mem_total = val;
                    }
                    "MemFree:" => {
                        mem_state.mem_free = val;
                    }
                    "MemAvailable:" => {
                        mem_state.mem_available = val;
                    }
                    "Buffers:" => {
                        mem_state.buffers = val;
                    }
                    "Cached:" => {
                        mem_state.pagecache = val;
                    }
                    "SReclaimable:" => {
                        mem_state.s_reclaimable = val;
                    }
                    "Shmem:" => {
                        mem_state.shmem = val;
                    }
                    "SwapTotal:" => {
                        mem_state.swap_total = val;
                    }
                    "SwapFree:" => {
                        mem_state.swap_free = val;
                    }
                    "SwapCached:" => {
                        mem_state.swap_cached = val;
                    }
                    _ => (),
                }
            });
        Ok(mem_state)
    }
}
