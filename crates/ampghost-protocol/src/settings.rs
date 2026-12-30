use std::collections::BTreeMap;

use crate::address::{Address, Size};
use crate::error::ProtocolError;
use crate::profile::DeviceProfile;
use crate::sysex::{Dt1, Rq1};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingSpan {
    pub first: Address,
    pub maxima: &'static [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsImage {
    values: BTreeMap<Address, u8>,
}

impl SettingsImage {
    pub fn read_with<E: From<ProtocolError>>(
        profile: &DeviceProfile,
        mut read: impl FnMut(Rq1) -> Result<Vec<u8>, E>,
    ) -> Result<Self, E> {
        let mut values = BTreeMap::new();
        for span in profile.settings {
            let size = u32::try_from(span.maxima.len())
                .map_err(|_| ProtocolError::LinearOverflow(u32::MAX))?;
            let bytes = read(Rq1::new(span.first, Size::from_linear(size)?))?;
            for (distance, value) in (0..size).zip(bytes) {
                values.insert(span.first.offset(distance)?, value);
            }
        }
        Ok(Self { values })
    }

    pub fn get(&self, address: Address) -> Option<u8> {
        self.values.get(&address).copied()
    }

    pub fn apply(&mut self, packet: &Dt1) -> bool {
        let mut changed = false;
        for (address, held) in &mut self.values {
            let incoming = address
                .distance_from(packet.address())
                .and_then(|distance| usize::try_from(distance).ok())
                .and_then(|distance| packet.data().get(distance));
            if let Some(&value) = incoming
                && *held != value
            {
                *held = value;
                changed = true;
            }
        }
        changed
    }
}
