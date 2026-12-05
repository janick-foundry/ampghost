use ampghost_protocol::{Address, Dt1, PatchFormat, PatchImage};
use serde::{Deserialize, Serialize};

use crate::error::StoreError;

pub const PRESET_FORMAT: &str = "ampghost-preset";
pub const PRESET_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub model: String,
    pub created: String,
    pub image: PatchImage,
    pub note: Option<String>,
}

impl Preset {
    pub fn new(model: impl Into<String>, created: impl Into<String>, image: PatchImage) -> Self {
        Self {
            model: model.into(),
            created: created.into(),
            image,
            note: None,
        }
    }

    #[must_use]
    pub fn with_note(self, note: Option<String>) -> Self {
        Self {
            note: written_note(note),
            ..self
        }
    }

    pub fn name(&self) -> String {
        self.image.name()
    }
}

pub(crate) fn written_note(note: Option<String>) -> Option<String> {
    note.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetSummary {
    pub name: String,
    pub model: String,
    pub created: String,
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FileHeader {
    format: String,
    version: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: u32,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    model: String,
    created: String,
    base: String,
    data_bytes: usize,
    packets: Vec<PacketFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PacketFile {
    address: String,
    data: String,
}

pub fn preset_version(text: &str) -> Result<u32, StoreError> {
    let header: FileHeader = serde_json::from_str(text)?;
    if header.format != PRESET_FORMAT {
        return Err(StoreError::Format {
            format: header.format,
            version: header.version,
        });
    }
    Ok(header.version)
}

fn read_file(text: &str) -> Result<PresetFile, StoreError> {
    let version = preset_version(text)?;
    if version != PRESET_VERSION {
        return Err(StoreError::Format {
            format: PRESET_FORMAT.to_owned(),
            version,
        });
    }
    Ok(serde_json::from_str(text)?)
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
        name: preset.name(),
        note: written_note(preset.note.clone()),
        model: preset.model.clone(),
        created: preset.created.clone(),
        base: hex(&base.bytes()),
        data_bytes: preset.image.data().len(),
        packets,
    };
    Ok(serde_json::to_string_pretty(&file)?)
}

pub fn decode_preset(text: &str, format: &'static PatchFormat) -> Result<Preset, StoreError> {
    let file = read_file(text)?;
    let packets = file
        .packets
        .iter()
        .map(|packet| {
            let address = Address::from_bytes(&unhex(&packet.address)?)?;
            Ok(Dt1::new(address, unhex(&packet.data)?)?)
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    let image = PatchImage::from_packets(&format.patch_layout, format.temp_patch, &packets)?;
    Ok(Preset::new(file.model, file.created, image).with_note(file.note))
}

pub fn read_preset_summary(text: &str) -> Result<PresetSummary, StoreError> {
    let file = read_file(text)?;
    Ok(PresetSummary {
        name: file.name,
        model: file.model,
        created: file.created,
        note: written_note(file.note),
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
