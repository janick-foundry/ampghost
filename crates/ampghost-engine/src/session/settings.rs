use std::collections::BTreeMap;

use ampghost_protocol::{Dt1, SettingsImage};

use super::Session;
use crate::command::{Event, ParamWrite, Stage};
use crate::error::EngineError;

struct SettingWrite {
    id: String,
    packet: Dt1,
}

impl Session {
    pub(crate) fn read_settings(&mut self) -> Result<SettingsImage, EngineError> {
        let profile = self.profile()?;
        SettingsImage::read_with(profile, |request| {
            let bytes = self.read_exact(request)?;
            self.discard_superseded(request);
            Ok(bytes)
        })
    }

    pub(crate) fn write_settings(
        &mut self,
        writes: &[ParamWrite],
        sink: &mut dyn FnMut(Event),
    ) -> Result<SettingsImage, EngineError> {
        let ordered = self.setting_writes(writes)?;
        self.editor_mode_on(sink)?;
        let packets: Vec<Dt1> = ordered.iter().map(|write| write.packet.clone()).collect();
        sink(Event::Progress(Stage::Writing {
            packets: packets.len(),
        }));
        let image = self.send_settings(&packets, 1, sink)?;
        let differing = differing_settings(&ordered, &image);
        if differing.is_empty() {
            return Ok(image);
        }
        tracing::warn!(
            settings = %ids(&differing),
            "verify mismatch, writing once more"
        );
        sink(Event::Progress(Stage::Rewriting {
            bytes: differing.len(),
        }));
        let retry: Vec<Dt1> = differing.iter().map(|write| write.packet.clone()).collect();
        let image = self.send_settings(&retry, 2, sink)?;
        let differing = differing_settings(&ordered, &image);
        if differing.is_empty() {
            Ok(image)
        } else {
            tracing::warn!(settings = %ids(&differing), "the amp kept its previous settings");
            Err(EngineError::SettingsKept)
        }
    }

    fn setting_writes(&self, writes: &[ParamWrite]) -> Result<Vec<SettingWrite>, EngineError> {
        let profile = self.profile()?;
        let table = ampghost_params::table()?;
        let mut ordered = BTreeMap::new();
        for write in writes {
            let param = table.get(&write.id)?;
            let address = param.address();
            let packet = Dt1::new(address, param.encode(write.value)?)?;
            profile.check_setting_write(&packet)?;
            tracing::info!(id = %write.id, value = write.value, %address, "setting");
            let id = write.id.clone();
            ordered.insert(address, SettingWrite { id, packet });
        }
        Ok(ordered.into_values().collect())
    }

    fn send_settings(
        &mut self,
        packets: &[Dt1],
        attempt: u8,
        sink: &mut dyn FnMut(Event),
    ) -> Result<SettingsImage, EngineError> {
        self.send_packets(packets, None)?;
        self.drain(self.timings.settle)?;
        sink(Event::Progress(Stage::Verifying { attempt }));
        self.read_settings()
    }
}

fn differing_settings<'a>(
    writes: &'a [SettingWrite],
    image: &SettingsImage,
) -> Vec<&'a SettingWrite> {
    writes
        .iter()
        .filter(|write| image.get(write.packet.address()) != write.packet.data().first().copied())
        .collect()
}

fn ids(writes: &[&SettingWrite]) -> String {
    writes
        .iter()
        .map(|write| write.id.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
