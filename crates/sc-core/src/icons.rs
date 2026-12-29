//! The programs' icons (drawn for them, in `assets/icons`): SC All-In-One's
//! own, and one for each module.

use crate::modules::ModuleId;

pub struct Icon {
    pub name: &'static str,
    /// 256 x 256.
    pub png: &'static [u8],
}

macro_rules! icon {
    ($name:literal) => {
        Icon { name: $name, png: include_bytes!(concat!("../../../assets/icons/", $name, ".png")) }
    };
}

pub static APP: Icon = icon!("sc-aio");
static SC_WATCH: Icon = icon!("sc-watch");
static MINING_OVERLAY: Icon = icon!("mining-overlay");
static MFD: Icon = icon!("sc-watch-mfd");

pub fn module(id: ModuleId) -> &'static Icon {
    match id {
        ModuleId::ScWatch => &SC_WATCH,
        ModuleId::MiningOverlay => &MINING_OVERLAY,
        ModuleId::Mfd => &MFD,
    }
}
