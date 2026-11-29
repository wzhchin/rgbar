use chin_tools::AResult;

use crate::widgets::dropdown::DropdownFactory;
use crate::window::WidgetShareInfo;

mod audio;
#[allow(dead_code)]
pub mod battery;
#[allow(dead_code)]
pub mod cpu;
pub mod manager;
#[allow(dead_code)]
pub mod memory;
pub mod netspeed;

pub mod temp;
pub mod time;
pub mod wayland;

pub trait Block {
    type Out;
    type In;

    fn run(&mut self) -> AResult<()>;

    fn widget(&self, share_info: &WidgetShareInfo) -> gtk::Widget;

    fn dropdown(&self, _share_info: &WidgetShareInfo) -> Option<DropdownFactory> {
        None
    }
}
