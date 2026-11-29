use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::gdk;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::prelude::*;

const DROPDOWN_TOP_GAP: i32 = 6;
const DROPDOWN_EDGE_MARGIN: i32 = 8;

pub type DropdownFactory = Rc<dyn Fn() -> gtk::Widget>;

thread_local! {
    static ALL_HOSTS: RefCell<Vec<Weak<DropdownHostInner>>> = const { RefCell::new(Vec::new()) };
}

struct ActiveDropdown {
    id: usize,
    styled_widget: gtk::Widget,
    anchor_x: i32,
    anchor_w: i32,
    placed_x: i32,
}

struct DropdownHostInner {
    bar_window: gtk::ApplicationWindow,
    popup_window: gtk::Window,
    fixed: gtk::Fixed,
    card_event_box: gtk::EventBox,
    card_container: gtk::Box,
    active: RefCell<Option<ActiveDropdown>>,
    next_id: Cell<usize>,
}

#[derive(Clone)]
pub struct DropdownHost {
    inner: Rc<DropdownHostInner>,
}

impl DropdownHost {
    pub fn new(bar_window: &gtk::ApplicationWindow, monitor: &gdk::Monitor) -> Self {
        let popup_window = gtk::Window::new(gtk::WindowType::Toplevel);
        popup_window.init_layer_shell();
        popup_window.set_monitor(monitor);
        popup_window.set_layer(Layer::Overlay);
        popup_window.set_namespace("rgbar-dropdown");
        popup_window.set_exclusive_zone(0);
        popup_window.set_anchor(Edge::Top, true);
        popup_window.set_anchor(Edge::Bottom, true);
        popup_window.set_anchor(Edge::Left, true);
        popup_window.set_anchor(Edge::Right, true);
        popup_window.set_keyboard_mode(KeyboardMode::None);
        popup_window.set_decorated(false);
        popup_window.set_skip_taskbar_hint(true);
        popup_window.set_skip_pager_hint(true);
        popup_window.set_app_paintable(true);

        if let Some(visual) =
            GtkWindowExt::screen(&popup_window).and_then(|s| s.rgba_visual())
        {
            popup_window.set_visual(Some(&visual));
        }
        popup_window.style_context().add_class("dropdown-backdrop");

        popup_window.connect_draw(|_, cr| {
            let _ = cr.save();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            cr.set_operator(gtk::cairo::Operator::Source);
            let _ = cr.paint();
            let _ = cr.restore();
            Propagation::Proceed
        });

        popup_window.connect_delete_event(|_, _| Propagation::Stop);

        let backdrop_event_box = EventBox::new();
        backdrop_event_box.set_visible_window(false);
        backdrop_event_box.add_events(EventMask::BUTTON_PRESS_MASK);

        let fixed = gtk::Fixed::new();

        let card_event_box = EventBox::new();
        card_event_box.set_visible_window(true);
        card_event_box.style_context().add_class("dropdown-trigger");
        card_event_box.add_events(EventMask::BUTTON_PRESS_MASK);
        card_event_box.connect_button_press_event(|_, _| Propagation::Stop);

        let card_container = gtk::Box::new(Orientation::Vertical, 0);
        card_container.style_context().add_class("dropdown-card");

        card_event_box.add(&card_container);
        fixed.put(&card_event_box, DROPDOWN_EDGE_MARGIN, DROPDOWN_TOP_GAP);
        backdrop_event_box.add(&fixed);
        popup_window.add(&backdrop_event_box);

        let inner = Rc::new(DropdownHostInner {
            bar_window: bar_window.clone(),
            popup_window: popup_window.clone(),
            fixed: fixed.clone(),
            card_event_box: card_event_box.clone(),
            card_container,
            active: RefCell::new(None),
            next_id: Cell::new(1),
        });

        let host = Self {
            inner: inner.clone(),
        };

        ALL_HOSTS.with(|hosts| {
            let mut list = hosts.borrow_mut();
            list.retain(|w| w.strong_count() > 0);
            list.push(Rc::downgrade(&inner));
        });

        {
            let host_close = host.clone();
            backdrop_event_box.connect_button_press_event(move |_, _| {
                host_close.close();
                Propagation::Stop
            });
        }

        {
            let host_key = host.clone();
            popup_window.connect_key_press_event(move |_, ev| {
                if ev.keyval() == gdk::keys::constants::Escape {
                    host_key.close();
                    Propagation::Stop
                } else {
                    Propagation::Proceed
                }
            });
        }

        {
            let host_alloc = host.clone();
            card_event_box.connect_size_allocate(move |_, alloc| {
                host_alloc.reclamp_position(alloc.width());
            });
        }

        {
            let host_bar_click = host.clone();
            bar_window.add_events(EventMask::BUTTON_PRESS_MASK);
            bar_window.connect_button_press_event(move |_, _| {
                if host_bar_click.is_open() {
                    host_bar_click.close();
                }
                Propagation::Proceed
            });
        }

        {
            let host_destroy = host.clone();
            bar_window.connect_destroy(move |_| {
                host_destroy.destroy();
            });
        }

        host
    }

    pub fn bind_trigger(&self, styled_widget: gtk::Widget, factory: DropdownFactory) -> gtk::Widget {
        let id = self.inner.next_id.get();
        self.inner.next_id.set(id + 1);

        styled_widget
            .style_context()
            .add_class("block-has-dropdown");

        let trigger_box = EventBox::new();
        trigger_box.set_visible_window(true);
        trigger_box.style_context().add_class("dropdown-trigger");
        trigger_box.add_events(EventMask::BUTTON_PRESS_MASK);
        trigger_box.add(&styled_widget);

        let host = self.clone();
        let styled_clone = styled_widget.clone();
        trigger_box.connect_button_press_event(move |_, ev| {
            if ev.button() == 3 {
                host.toggle(id, &styled_clone, &factory);
                Propagation::Stop
            } else {
                Propagation::Proceed
            }
        });

        trigger_box.upcast()
    }

    pub fn is_open(&self) -> bool {
        self.inner.active.borrow().is_some()
    }

    pub fn toggle(&self, id: usize, styled_widget: &gtk::Widget, factory: &DropdownFactory) {
        let is_same = self
            .inner
            .active
            .borrow()
            .as_ref()
            .is_some_and(|a| a.id == id);

        if is_same {
            self.close();
        } else {
            self.open(id, styled_widget, factory);
        }
    }

    fn open(&self, id: usize, styled_widget: &gtk::Widget, factory: &DropdownFactory) {
        Self::close_all_other(&self.inner);
        self.close();

        let content = factory();
        self.inner.card_container.pack_start(&content, true, true, 0);
        self.inner.card_container.show_all();

        let (anchor_x, _) = styled_widget
            .translate_coordinates(&self.inner.bar_window, 0, 0)
            .unwrap_or((0, 0));
        let anchor_w = styled_widget.allocated_width();
        let (_, natural_w) = self.inner.card_event_box.preferred_width();
        let card_w = if natural_w > 0 { natural_w } else { 420 };
        let placed_x = self.compute_clamped_x(anchor_x, anchor_w, card_w);

        self.inner
            .fixed
            .move_(&self.inner.card_event_box, placed_x, DROPDOWN_TOP_GAP);

        styled_widget
            .style_context()
            .add_class("block-dropdown-open");

        *self.inner.active.borrow_mut() = Some(ActiveDropdown {
            id,
            styled_widget: styled_widget.clone(),
            anchor_x,
            anchor_w,
            placed_x,
        });

        self.inner
            .popup_window
            .set_keyboard_mode(KeyboardMode::Exclusive);
        self.inner.popup_window.show_all();
    }

    pub fn close(&self) {
        let prev = self.inner.active.borrow_mut().take();
        if let Some(active) = prev {
            active
                .styled_widget
                .style_context()
                .remove_class("block-dropdown-open");
        }

        self.inner
            .popup_window
            .set_keyboard_mode(KeyboardMode::None);
        self.inner.popup_window.hide();

        for child in self.inner.card_container.children() {
            self.inner.card_container.remove(&child);
        }
    }

    fn destroy(&self) {
        self.close();
        unsafe {
            self.inner.popup_window.destroy();
        }
    }

    fn compute_clamped_x(&self, anchor_x: i32, anchor_w: i32, card_w: i32) -> i32 {
        let bar_w = self.inner.bar_window.allocated_width();
        if bar_w <= 0 {
            return DROPDOWN_EDGE_MARGIN;
        }
        let centered = anchor_x + (anchor_w - card_w) / 2;
        let max_x = (bar_w - card_w - DROPDOWN_EDGE_MARGIN).max(DROPDOWN_EDGE_MARGIN);
        centered.clamp(DROPDOWN_EDGE_MARGIN, max_x)
    }

    fn reclamp_position(&self, actual_card_w: i32) {
        if actual_card_w <= 0 {
            return;
        }
        let mut active_guard = self.inner.active.borrow_mut();
        if let Some(ref mut active) = *active_guard {
            let new_x = self.compute_clamped_x(active.anchor_x, active.anchor_w, actual_card_w);
            if (new_x - active.placed_x).abs() > 1 {
                active.placed_x = new_x;
                self.inner
                    .fixed
                    .move_(&self.inner.card_event_box, new_x, DROPDOWN_TOP_GAP);
            }
        }
    }

    fn close_all_other(current: &Rc<DropdownHostInner>) {
        let others: Vec<DropdownHost> = ALL_HOSTS.with(|hosts| {
            let mut list = hosts.borrow_mut();
            list.retain(|w| w.strong_count() > 0);
            list.iter()
                .filter_map(|w| w.upgrade())
                .filter(|h| !Rc::ptr_eq(h, current))
                .map(|inner| DropdownHost { inner })
                .collect()
        });
        for other in others {
            if other.is_open() {
                other.close();
            }
        }
    }
}
