use crate::address::{Address, Size};
use crate::blocks::{MK2_PATCH_BLOCKS, MK2_SYSTEM_BLOCKS, PatchBlock, SystemBlock};
use crate::patch::{PatchLayout, PatchOffset, Span};
use crate::sysex::SysexHeader;
use crate::verify::LinkedType;

#[derive(Debug, PartialEq, Eq)]
pub struct PatchFormat {
    pub sysex: SysexHeader,
    pub temp_patch: Address,
    pub patch_layout: PatchLayout,
    pub patch_blocks: &'static [PatchBlock],
    pub system_blocks: &'static [SystemBlock],
    pub status_block: &'static str,
    pub linked_types: &'static [LinkedType],
}

impl PatchFormat {
    pub fn patch_block(&self, name: &str) -> Option<&'static PatchBlock> {
        self.patch_blocks.iter().find(|block| block.name == name)
    }
}

pub(crate) const MK2_SYSEX: SysexHeader = SysexHeader::new(0x00, &[0x00, 0x00, 0x00, 0x33]);

const MK2_RETURNED: [Span; 2] = [
    Span::between(PatchOffset::new(0x00, 0x00), PatchOffset::new(0x07, 0x43)),
    Span::between(PatchOffset::new(0x08, 0x00), PatchOffset::new(0x0F, 0x47)),
];

const fn linked(block: &'static str, type_at: PatchOffset, index: u8, select_at: u8) -> LinkedType {
    LinkedType {
        block,
        type_at,
        variants_at: PatchOffset::new(0x06, 0x24 + 3 * index),
        select_at: PatchOffset::new(0x06, select_at),
    }
}

pub(crate) const MK2_LINKED: [LinkedType; 6] = [
    linked("booster", PatchOffset::new(0x00, 0x11), 0, 0x39),
    linked("mod", PatchOffset::new(0x01, 0x01), 1, 0x3A),
    linked("fx", PatchOffset::new(0x03, 0x01), 2, 0x3B),
    linked("delay1", PatchOffset::new(0x05, 0x01), 3, 0x3C),
    linked("reverb", PatchOffset::new(0x05, 0x41), 4, 0x3D),
    linked("delay2", PatchOffset::new(0x05, 0x21), 5, 0x3D),
];

pub static MK2_FORMAT: PatchFormat = PatchFormat {
    sysex: MK2_SYSEX,
    temp_patch: Address::from_parts(0x60, 0x00, 0x00, 0x00),
    patch_layout: PatchLayout::new(Size::from_parts(0x00, 0x00, 0x0F, 0x48), &MK2_RETURNED, 241),
    patch_blocks: &MK2_PATCH_BLOCKS,
    system_blocks: &MK2_SYSTEM_BLOCKS,
    status_block: "Status",
    linked_types: &MK2_LINKED,
};
