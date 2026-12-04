use ampghost_protocol::{Address, Dt1, PatchFormat, PatchImage};
use serde::{Deserialize, Serialize};

use crate::error::StoreError;

pub const PRESET_FORMAT: &str = "ampghost-preset";
pub const PRESET_VERSION: u32 = 1;

const NAME_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub model: String,
    pub created: String,
    pub image: PatchImage,
    pub note: Option<String>,
}

impl Preset {
    pub fn new(
        name: impl Into<String>,
        model: impl Into<String>,
        created: impl Into<String>,
        image: PatchImage,
    ) -> Result<Self, StoreError> {
        let name = name.into();
        let valid = !name.trim().is_empty()
            && name.chars().count() <= NAME_LIMIT
            && name.chars().all(|character| !character.is_control());
        if !valid {
            return Err(StoreError::InvalidName);
        }
        Ok(Self {
            name,
            model: model.into(),
            created: created.into(),
            image,
            note: None,
        })
    }

    #[must_use]
    pub fn with_note(self, note: Option<String>) -> Self {
        Self { note, ..self }
    }

    pub fn shown_note(&self) -> Option<String> {
        shown_note(&self.name, &self.image.name(), self.note.as_deref())
    }
}

impl PresetSummary {
    pub fn shown_note(&self) -> Option<String> {
        shown_note(&self.name, &self.patch_name, self.note.as_deref())
    }
}

fn shown_note(name: &str, patch_name: &str, note: Option<&str>) -> Option<String> {
    if let Some(note) = note {
        let note = note.trim();
        return (!note.is_empty()).then(|| note.to_owned());
    }
    let name = name.trim();
    (!name.is_empty() && name != patch_name.trim_end()).then(|| name.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetSummary {
    pub name: String,
    pub model: String,
    pub created: String,
    pub patch_name: String,
    pub note: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: u32,
    name: String,
    model: String,
    created: String,
    patch_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    base: String,
    data_bytes: usize,
    packets: Vec<PacketFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PacketFile {
    address: String,
    data: String,
}

pub fn encode_preset(preset: &Preset, format: &PatchFormat) -> Result<String, StoreError> {
    let base = format.temp_patch;
    let packets = preset
        .image
        .to_packets(base)?
        .iter()
        .map(|packet| PacketFile {
            address: hex(&packet.address().bytes()),
            data: hex(packet.data()),
        })
        .collect();
    let file = PresetFile {
        format: PRESET_FORMAT.to_owned(),
        version: PRESET_VERSION,
        name: preset.name.clone(),
        model: preset.model.clone(),
        created: preset.created.clone(),
        patch_name: preset.image.name(),
        note: preset.note.clone(),
        base: hex(&base.bytes()),
        data_bytes: preset.image.data().len(),
        packets,
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

pub fn decode_preset(text: &str, format: &'static PatchFormat) -> Result<Preset, StoreError> {
    let file: PresetFile = serde_json::from_str(text)?;
    if file.format != PRESET_FORMAT || file.version != PRESET_VERSION {
        return Err(StoreError::Format {
            format: file.format,
            version: file.version,
        });
    }
    let packets = file
        .packets
        .iter()
        .map(|packet| {
            let address = Address::from_bytes(&unhex(&packet.address)?)?;
            Ok(Dt1::new(address, unhex(&packet.data)?)?)
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    let image = PatchImage::from_packets(&format.patch_layout, format.temp_patch, &packets)?;
    Ok(Preset::new(file.name, file.model, file.created, image)?.with_note(file.note))
}

pub fn read_preset_summary(text: &str) -> Result<PresetSummary, StoreError> {
    let file: PresetFile = serde_json::from_str(text)?;
    if file.format != PRESET_FORMAT || file.version != PRESET_VERSION {
        return Err(StoreError::Format {
            format: file.format,
            version: file.version,
        });
    }
    Ok(PresetSummary {
        name: file.name,
        model: file.model,
        created: file.created,
        patch_name: file.patch_name,
        note: file.note,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn unhex(text: &str) -> Result<Vec<u8>, StoreError> {
    text.split_ascii_whitespace()
        .map(|token| {
            u8::from_str_radix(token, 16).map_err(|source| StoreError::Hex {
                token: token.to_owned(),
                source,
            })
        })
        .collect()
}
