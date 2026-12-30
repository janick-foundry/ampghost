use crate::address::{Address, Size};
use crate::blocks::BackupLayout;
use crate::channel::Channel;
use crate::error::ProtocolError;
use crate::format::{MK2_FORMAT, MK2_LINKED, MK2_SYSEX, PatchFormat};
use crate::identity::Identity;
use crate::patch::{PATCH_NAME, PatchImage, PatchOffset, Span};
use crate::plan::{WriteOrder, plan_full_write, plan_partial_write};
use crate::settings::SettingSpan;
use crate::sysex::{Dt1, Incoming, ROLAND_ID, Rq1, SysexHeader};
use crate::verify::VerifyRules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelRow {
    pub channel: Channel,
    pub row: u8,
    pub reload_from_row: bool,
    pub store_target: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapTempo {
    Delay,
    Delay2,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DeviceProfile {
    pub name: &'static str,
    pub backup_model: &'static str,
    pub format: &'static PatchFormat,
    pub sysex: SysexHeader,
    pub identity_family: [u8; 2],
    pub identity_model: u8,
    pub current_channel: Address,
    pub current_channel_size: Size,
    pub program_change_map: Address,
    pub program_change_map_size: Size,
    pub editor_mode: Address,
    pub patch_write: Address,
    pub delay_tap: Address,
    pub delay2_tap: Address,
    pub temp_clear: Address,
    pub channels: &'static [Channel],
    pub channel_rows: &'static [ChannelRow],
    pub verify_rules: VerifyRules,
    pub store_compare: VerifyRules,
    pub write_order: WriteOrder,
    pub chain_pattern: PatchOffset,
    pub chain_patterns: &'static [[u8; 5]],
    pub backup: BackupLayout,
    pub settings: &'static [SettingSpan],
}

impl DeviceProfile {
    pub fn matches(&self, identity: &Identity) -> bool {
        identity.manufacturer() == ROLAND_ID
            && identity.family() == self.identity_family
            && identity.model() == self.identity_model
    }

    pub fn encode_request(&self, request: &Rq1) -> Vec<u8> {
        request.encode(&self.sysex)
    }

    pub fn encode_write(&self, packet: &Dt1) -> Vec<u8> {
        packet.encode(&self.sysex)
    }

    pub fn decode(&self, message: &[u8]) -> Result<Incoming, ProtocolError> {
        self.sysex.decode(message)
    }

    pub fn read_temp_request(&self) -> Rq1 {
        Rq1::new(self.format.temp_patch, self.format.patch_layout.size())
    }

    pub fn read_current_channel_request(&self) -> Rq1 {
        Rq1::new(self.current_channel, self.current_channel_size)
    }

    pub fn read_program_change_map_request(&self) -> Rq1 {
        Rq1::new(self.program_change_map, self.program_change_map_size)
    }

    pub fn editor_mode_on(&self) -> Result<Dt1, ProtocolError> {
        Dt1::new(self.editor_mode, [EDITOR_MODE_ON])
    }

    pub fn editor_mode_off(&self) -> Result<Dt1, ProtocolError> {
        Dt1::new(self.editor_mode, [EDITOR_MODE_OFF])
    }

    pub fn has_channel(&self, channel: Channel) -> bool {
        self.channels.contains(&channel)
    }

    pub fn reload_row(&self, channel: Channel) -> Option<u8> {
        self.channel_rows
            .iter()
            .find(|entry| entry.channel == channel && entry.reload_from_row)
            .map(|entry| entry.row)
    }

    pub fn store_row(&self, channel: Channel) -> Option<u8> {
        self.channel_rows
            .iter()
            .find(|entry| entry.channel == channel && entry.store_target)
            .map(|entry| entry.row)
    }

    pub fn is_store_row(&self, row: u8) -> bool {
        self.channel_rows
            .iter()
            .any(|entry| entry.row == row && entry.store_target)
    }

    pub fn store_target(&self, channel: Channel) -> Result<u8, ProtocolError> {
        self.store_row(channel)
            .filter(|row| self.backup.stored_patch_rows.contains(row))
            .ok_or(ProtocolError::NotStoreTarget(channel))
    }

    pub fn stored_name_request(&self, channel: Channel) -> Result<Rq1, ProtocolError> {
        let row = self.store_target(channel)?;
        let base = self.backup.stored_patch_base(row)?;
        Ok(Rq1::new(
            PATCH_NAME.start().address(base)?,
            Size::from_linear(PATCH_NAME.len())?,
        ))
    }

    pub fn store_packet(&self, channel: Channel) -> Result<Dt1, ProtocolError> {
        let row = self.store_target(channel)?;
        let packet = Dt1::new(self.patch_write, [STORE_BANK, row])?;
        self.check_write(&packet)?;
        Ok(packet)
    }

    pub fn tap_packet(&self, tap: TapTempo) -> Result<Dt1, ProtocolError> {
        let address = match tap {
            TapTempo::Delay => self.delay_tap,
            TapTempo::Delay2 => self.delay2_tap,
        };
        let packet = Dt1::new(address, [TAP_PRESS])?;
        self.check_write(&packet)?;
        Ok(packet)
    }

    pub fn clear_packet(&self) -> Result<Dt1, ProtocolError> {
        let packet = Dt1::new(self.temp_clear, [TEMP_CLEAR])?;
        self.check_write(&packet)?;
        Ok(packet)
    }

    pub fn full_write_plan(&self, image: &PatchImage) -> Result<Vec<Dt1>, ProtocolError> {
        let packets = plan_full_write(image, self.format.temp_patch, &self.write_order)?;
        self.checked(packets)
    }

    pub fn partial_write_plan(
        &self,
        image: &PatchImage,
        offsets: &[PatchOffset],
    ) -> Result<Vec<Dt1>, ProtocolError> {
        let packets =
            plan_partial_write(image, self.format.temp_patch, offsets, &self.write_order)?;
        self.checked(packets)
    }

    pub fn chain_order(&self, image: &PatchImage) -> Option<Vec<u8>> {
        self.write_order
            .effect_chain
            .offsets()
            .map(|offset| image.get(offset))
            .collect()
    }

    pub fn chain_pattern_of(&self, image: &PatchImage) -> Option<u8> {
        image
            .get(self.chain_pattern)
            .filter(|&pattern| usize::from(pattern) < self.chain_patterns.len())
    }

    pub fn movable_order(&self, image: &PatchImage) -> Option<Vec<u8>> {
        let movable = self.chain_patterns.first()?;
        let mut order = self.chain_order(image)?;
        order.retain(|block| movable.contains(block));
        Some(order)
    }

    pub fn playing_pattern(&self, image: &PatchImage) -> Option<u8> {
        let placed = self.movable_order(image)?;
        self.chain_patterns
            .iter()
            .position(|pattern| pattern.as_slice() == placed.as_slice())
            .and_then(|index| u8::try_from(index).ok())
    }

    pub fn has_complete_chain(&self, image: &PatchImage) -> bool {
        self.chain_order(image).is_some_and(|mut order| {
            order.sort_unstable();
            order
                .iter()
                .enumerate()
                .all(|(position, &block)| usize::from(block) == position)
        })
    }

    pub fn with_chain_pattern(
        &self,
        image: &PatchImage,
        pattern: u8,
    ) -> Result<PatchImage, ProtocolError> {
        if usize::from(pattern) >= self.chain_patterns.len() {
            return Err(ProtocolError::InvalidChainPattern {
                pattern,
                count: self.chain_patterns.len(),
            });
        }
        let mut target = image.clone();
        target.set(self.chain_pattern, pattern)?;
        Ok(target)
    }

    pub fn chain_write_plan(
        &self,
        current: &PatchImage,
        pattern: u8,
    ) -> Result<Vec<Dt1>, ProtocolError> {
        let neighbour = pattern.checked_sub(1).unwrap_or(1);
        let forced_change = (current.get(self.chain_pattern) == Some(pattern)).then_some(neighbour);
        let address = self.chain_pattern.address(self.format.temp_patch)?;
        let packets = forced_change
            .into_iter()
            .chain([pattern])
            .map(|pattern| Dt1::new(address, [pattern]))
            .collect::<Result<_, _>>()?;
        self.checked(packets)
    }

    pub fn check_write(&self, packet: &Dt1) -> Result<(), ProtocolError> {
        let forbidden = || ProtocolError::WriteForbidden {
            address: packet.address(),
            len: packet.data().len(),
        };
        if packet.address() == self.editor_mode {
            return match packet.data() {
                [EDITOR_MODE_OFF | EDITOR_MODE_ON] => Ok(()),
                _ => Err(forbidden()),
            };
        }
        if packet.address() == self.patch_write {
            return match packet.data() {
                [STORE_BANK, row] if self.is_store_row(*row) => Ok(()),
                _ => Err(forbidden()),
            };
        }
        if packet.address() == self.delay_tap || packet.address() == self.delay2_tap {
            return match packet.data() {
                [TAP_PRESS] => Ok(()),
                _ => Err(forbidden()),
            };
        }
        if packet.address() == self.temp_clear {
            return match packet.data() {
                [TEMP_CLEAR] => Ok(()),
                _ => Err(forbidden()),
            };
        }
        if self.setting_maximum(packet.address()).is_some() {
            return self.check_setting_write(packet);
        }
        let start = packet
            .address()
            .distance_from(self.format.temp_patch)
            .ok_or_else(forbidden)?;
        let inside = (start
            ..start + u32::try_from(packet.data().len()).map_err(|_| forbidden())?)
            .all(|position| {
                self.format
                    .patch_layout
                    .contains(PatchOffset::from_linear(position))
            });
        if inside && packet.address().bytes().first() == self.format.temp_patch.bytes().first() {
            Ok(())
        } else {
            Err(forbidden())
        }
    }

    pub fn check_setting_write(&self, packet: &Dt1) -> Result<(), ProtocolError> {
        match (self.setting_maximum(packet.address()), packet.data()) {
            (Some(maximum), &[value]) if value <= maximum => Ok(()),
            _ => Err(ProtocolError::WriteForbidden {
                address: packet.address(),
                len: packet.data().len(),
            }),
        }
    }

    fn setting_maximum(&self, address: Address) -> Option<u8> {
        self.settings.iter().find_map(|span| {
            let position = usize::try_from(address.distance_from(span.first)?).ok()?;
            span.maxima.get(position).copied()
        })
    }

    pub fn chain_recompute_plan(&self, image: &PatchImage) -> Result<Vec<Dt1>, ProtocolError> {
        let pattern = self
            .chain_pattern_of(image)
            .ok_or(ProtocolError::OutsideLayout(self.chain_pattern.linear()))?;
        self.chain_write_plan(image, pattern)
    }

    pub const fn whole_sound_rules(&self) -> VerifyRules {
        VerifyRules {
            amp_derived: self.store_compare.amp_derived,
            linked_types: self.verify_rules.linked_types,
        }
    }

    fn checked(&self, packets: Vec<Dt1>) -> Result<Vec<Dt1>, ProtocolError> {
        for packet in &packets {
            self.check_write(packet)?;
        }
        Ok(packets)
    }
}

const EDITOR_MODE_OFF: u8 = 0x00;
const EDITOR_MODE_ON: u8 = 0x01;
const STORE_BANK: u8 = 0x00;
const TAP_PRESS: u8 = 0x00;
const TEMP_CLEAR: u8 = 0x00;

const MK2_STORED_STATUS: [Span; 1] = [Span::between(
    PatchOffset::new(0x06, 0x50),
    PatchOffset::new(0x06, 0x61),
)];

const MK2_AMP_DERIVED: [Span; 2] = [
    Span::between(PatchOffset::new(0x06, 0x00), PatchOffset::new(0x06, 0x13)),
    Span::between(PatchOffset::new(0x06, 0x50), PatchOffset::new(0x06, 0x61)),
];

const MK2_IDENTITY_FAMILY: [u8; 2] = [0x33, 0x03];
const MK2_CURRENT_CHANNEL: Address = Address::from_parts(0x00, 0x01, 0x00, 0x00);
const MK2_CURRENT_CHANNEL_SIZE: Size = Size::from_parts(0x00, 0x00, 0x00, 0x02);
const MK2_PROGRAM_CHANGE_MAP: Address = Address::from_parts(0x00, 0x02, 0x00, 0x0C);
const MK2_PROGRAM_CHANGE_MAP_SIZE: Size = Size::from_parts(0x00, 0x00, 0x00, 0x09);
const MK2_EDITOR_MODE: Address = Address::from_parts(0x7F, 0x00, 0x00, 0x01);
const MK2_PATCH_WRITE: Address = Address::from_parts(0x7F, 0x00, 0x01, 0x04);
const MK2_DELAY_TAP: Address = Address::from_parts(0x7F, 0x01, 0x01, 0x06);
const MK2_DELAY2_TAP: Address = Address::from_parts(0x7F, 0x01, 0x01, 0x07);
const MK2_TEMP_CLEAR: Address = Address::from_parts(0x7F, 0x01, 0x00, 0x03);
const MK2_CHAIN_PATTERN: PatchOffset = PatchOffset::new(0x06, 0x20);
const MK2_STORED_PATCH_SLOTS: u8 = 9;
const MK2_STORED_PATCH_PAGE: u8 = 0x10;
const MK2_BACKUP_READ_CHUNK: u32 = 128;

const MK2_GLOBAL_EQ_SET: [u8; 24] = [
    1, 3, 17, 40, 27, 5, 40, 27, 5, 40, 40, 14, 40, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
];

const MK2_LINE_OUT_MIC: [u8; 3] = [4, 20, 10];

const MK2_SETTINGS: [SettingSpan; 11] = [
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x01),
        maxima: &[40, 100, 100],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x06),
        maxima: &[1, 100],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x10),
        maxima: &[1],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x29),
        maxima: &[2],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x2E),
        maxima: &[2],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x30),
        maxima: &MK2_GLOBAL_EQ_SET,
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x50),
        maxima: &MK2_GLOBAL_EQ_SET,
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x00, 0x70),
        maxima: &MK2_GLOBAL_EQ_SET,
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x01, 0x10),
        maxima: &[1, 1],
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x01, 0x12),
        maxima: &MK2_LINE_OUT_MIC,
    },
    SettingSpan {
        first: Address::from_parts(0x00, 0x00, 0x01, 0x18),
        maxima: &MK2_LINE_OUT_MIC,
    },
];

const MK2_VERIFY_RULES: VerifyRules = VerifyRules {
    amp_derived: &MK2_AMP_DERIVED,
    linked_types: &MK2_LINKED,
};

const MK2_STORE_COMPARE: VerifyRules = VerifyRules {
    amp_derived: &MK2_STORED_STATUS,
    linked_types: &[],
};

const MK2_WRITE_ORDER: WriteOrder = WriteOrder {
    type_selects: Span::between(PatchOffset::new(0x06, 0x24), PatchOffset::new(0x06, 0x3D)),
    late_page: 0x06,
    effect_chain: Span::between(PatchOffset::new(0x06, 0x00), PatchOffset::new(0x06, 0x13)),
    max_packet: 128,
};

const MK2_CHAIN_PATTERNS: [[u8; 5]; 7] = [
    [15, 2, 5, 6, 7],
    [15, 5, 2, 6, 7],
    [15, 5, 6, 2, 7],
    [15, 5, 6, 7, 2],
    [5, 15, 2, 6, 7],
    [5, 15, 6, 2, 7],
    [5, 15, 6, 7, 2],
];

const MK2_50_CHANNEL_ROWS: [ChannelRow; 5] = [
    ChannelRow {
        channel: Channel::Panel,
        row: 0,
        reload_from_row: false,
        store_target: false,
    },
    ChannelRow {
        channel: Channel::A1,
        row: 1,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::A2,
        row: 2,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B1,
        row: 5,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B2,
        row: 6,
        reload_from_row: true,
        store_target: true,
    },
];

const MK2_EIGHT_CHANNELS: [Channel; 9] = [
    Channel::Panel,
    Channel::A1,
    Channel::A2,
    Channel::A3,
    Channel::A4,
    Channel::B1,
    Channel::B2,
    Channel::B3,
    Channel::B4,
];

const MK2_EIGHT_CHANNEL_STORED_ROWS: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8];

const MK2_EIGHT_CHANNEL_ROWS: [ChannelRow; 9] = [
    ChannelRow {
        channel: Channel::Panel,
        row: 0,
        reload_from_row: false,
        store_target: false,
    },
    ChannelRow {
        channel: Channel::A1,
        row: 1,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::A2,
        row: 2,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::A3,
        row: 3,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::A4,
        row: 4,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B1,
        row: 5,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B2,
        row: 6,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B3,
        row: 7,
        reload_from_row: true,
        store_target: true,
    },
    ChannelRow {
        channel: Channel::B4,
        row: 8,
        reload_from_row: true,
        store_target: true,
    },
];

pub static KATANA_50_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana 50 MK II",
    backup_model: "KATANA-50 Mk II",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x05,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &[
        Channel::Panel,
        Channel::A1,
        Channel::A2,
        Channel::B1,
        Channel::B2,
    ],
    channel_rows: &MK2_50_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &[0, 1, 2, 5, 6],
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_HEAD_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana HEAD MK II",
    backup_model: "KATANA-HEAD Mk II",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x08,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_100_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana 100 MK II",
    backup_model: "KATANA-100 Mk II",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x06,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_100_212_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana 100/212 MK II",
    backup_model: "KATANA-100/212 Mk II",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x07,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_ARTIST_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana Artist MK II",
    backup_model: "KATANA Artist Mk II",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x09,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_50_EX_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana 50 MK II EX",
    backup_model: "KATANA-50 Mk II EX",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x0A,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static KATANA_ARTIST_HEAD_MK2: DeviceProfile = DeviceProfile {
    name: "BOSS Katana Artist HEAD MK II",
    backup_model: "KATANA Artist Mk II HEAD",
    format: &MK2_FORMAT,
    sysex: MK2_SYSEX,
    identity_family: MK2_IDENTITY_FAMILY,
    identity_model: 0x0B,
    current_channel: MK2_CURRENT_CHANNEL,
    current_channel_size: MK2_CURRENT_CHANNEL_SIZE,
    program_change_map: MK2_PROGRAM_CHANGE_MAP,
    program_change_map_size: MK2_PROGRAM_CHANGE_MAP_SIZE,
    editor_mode: MK2_EDITOR_MODE,
    patch_write: MK2_PATCH_WRITE,
    delay_tap: MK2_DELAY_TAP,
    delay2_tap: MK2_DELAY2_TAP,
    temp_clear: MK2_TEMP_CLEAR,
    channels: &MK2_EIGHT_CHANNELS,
    channel_rows: &MK2_EIGHT_CHANNEL_ROWS,
    verify_rules: MK2_VERIFY_RULES,
    store_compare: MK2_STORE_COMPARE,
    write_order: MK2_WRITE_ORDER,
    chain_pattern: MK2_CHAIN_PATTERN,
    chain_patterns: &MK2_CHAIN_PATTERNS,
    backup: BackupLayout {
        stored_patch_rows: &MK2_EIGHT_CHANNEL_STORED_ROWS,
        stored_patch_slots: MK2_STORED_PATCH_SLOTS,
        stored_patch_page: MK2_STORED_PATCH_PAGE,
        read_chunk: MK2_BACKUP_READ_CHUNK,
    },
    settings: &MK2_SETTINGS,
};

pub static PROFILES: [&DeviceProfile; 7] = [
    &KATANA_50_MK2,
    &KATANA_100_MK2,
    &KATANA_100_212_MK2,
    &KATANA_HEAD_MK2,
    &KATANA_ARTIST_MK2,
    &KATANA_50_EX_MK2,
    &KATANA_ARTIST_HEAD_MK2,
];

pub fn profile_for(identity: &Identity) -> Option<&'static DeviceProfile> {
    PROFILES
        .iter()
        .copied()
        .find(|profile| profile.matches(identity))
}
