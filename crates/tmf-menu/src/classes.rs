//! Class ids of the menu classes and the decryption feedback value per class. Names and parents
//! come from the shared class table in `tmf_gbx::archive::classes`.

pub use tmf_gbx::archive::classes::{is_class_id, is_kind_of, parent};

pub const CMW_NOD: u32 = 0x0100_1000;
pub const CGAME_MENU: u32 = 0x0300_9000;
pub const CGAME_MENU_FRAME: u32 = 0x0300_b000;
pub const CCONTROL_BASE: u32 = 0x0700_1000;
pub const CCONTROL_CONTAINER: u32 = 0x0700_2000;
pub const CCONTROL_LABEL: u32 = 0x0700_6000;
pub const CCONTROL_BUTTON: u32 = 0x0700_7000;
pub const CCONTROL_ENTRY: u32 = 0x0700_9000;
pub const CCONTROL_ENUM: u32 = 0x0700_a000;
pub const CCONTROL_SLIDER: u32 = 0x0700_b000;
pub const CCONTROL_LIST: u32 = 0x0700_f000;
pub const CCONTROL_UI_RANGE: u32 = 0x0701_4000;
pub const CCONTROL_GRID: u32 = 0x0701_5000;
pub const CCONTROL_FRAME: u32 = 0x0701_6000;
pub const CCONTROL_STYLE: u32 = 0x0701_7000;
pub const CCONTROL_URL_LINKS: u32 = 0x0701_9000;
pub const CCONTROL_QUAD: u32 = 0x0701_b000;
pub const CCONTROL_EFFECT_MASTER: u32 = 0x0701_c000;
pub const CCONTROL_FRAME_STYLED: u32 = 0x0702_6000;
pub const CCONTROL_STYLE_SHEET: u32 = 0x0702_7000;
pub const CCONTROL_LIST_MAP: u32 = 0x0702_8000;
pub const CCONTROL_LIST_MAP2: u32 = 0x0702_9000;
pub const CCONTROL_ICON_INDEX: u32 = 0x0702_b000;
pub const CCONTROL_IMAGE: u32 = 0x0702_f000;
pub const CCONTROL_PAGER: u32 = 0x0703_0000;
pub const CCONTROL_TEXT: u32 = 0x0703_1000;
pub const CCONTROL_FRAME_ANIMATED: u32 = 0x0703_2000;
pub const CFUNC_ENUM: u32 = 0x0500_e000;
pub const CPLUG_FONT_BITMAP: u32 = 0x0904_e000;
pub const CPLUG_BITMAP: u32 = 0x0901_1000;
pub const CPLUG_MATERIAL: u32 = 0x0907_9000;
pub const CGAME_CONTROL_CARD: u32 = 0x0309_a000;
pub const CGAME_CONTROL_CARD_GENERIC: u32 = 0x030b_d000;
pub const CGAME_CONTROL_GRID_CARD: u32 = 0x030b_a000;
pub const CCONTROL_UI_DOCKABLE: u32 = 0x0700_e000;
pub const CGAME_CONTROL_CARD_MANAGER: u32 = 0x0309_b000;

pub fn name(class: u32) -> String {
    tmf_gbx::archive::classes::name(class).map_or_else(|| format!("{class:08x}"), str::to_string)
}

/// Feedback value reported when a node of `class` starts: usually the parent class, as for the
/// classes measured in `tmf_gbx::archive::classes`. Only bits 0x55 of each byte matter, so
/// measured values are known up to that equivalence.
pub fn feedback(class: u32) -> Option<u32> {
    match class {
        // CTrackManiaControlMatchSettingsCard reports its parent (0x2408f000); without this the page-wise
        // cipher of TrackManiaUnited.Menu.Gbx breaks at page 26880.
        0x240c_4000 => Some(0x2408_f000),
        c if c != CGAME_CONTROL_CARD && is_kind_of(c, CGAME_CONTROL_CARD) => Some(0x0401_1000),
        CGAME_CONTROL_GRID_CARD => Some(0x0400_4000),
        _ => match parent(class)? {
            // CControlText is not counted: Label, Button, Entry, Enum report CControlBase.
            CCONTROL_TEXT => Some(CCONTROL_BASE),
            p => Some(p),
        },
    }
}

pub fn all_ids() -> impl Iterator<Item = u32> {
    tmf_gbx::archive::classes::all().iter().map(|c| c.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_rules() {
        assert_eq!(feedback(CCONTROL_BUTTON), Some(CCONTROL_BASE));
        assert_eq!(feedback(CCONTROL_FRAME), Some(CCONTROL_CONTAINER));
        assert_eq!(feedback(CGAME_CONTROL_CARD_GENERIC), Some(0x0401_1000));
        assert_eq!(feedback(CGAME_CONTROL_CARD), Some(CCONTROL_FRAME));
        assert!(is_kind_of(CGAME_MENU_FRAME, CCONTROL_CONTAINER));
        assert!(is_kind_of(0x240c_4000, CGAME_CONTROL_CARD));
    }
}
