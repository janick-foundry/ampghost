use serde::{Deserialize, Serialize};

use crate::error::StoreError;
use crate::preset::{PRESET_FORMAT, PRESET_VERSION, preset_version};

const TITLE_AND_PATCH_NAME_VERSION: u32 = 1;
const NAME_AND_NOTE_VERSION: u32 = 2;

struct Step {
    from: u32,
    run: fn(&str) -> Result<String, StoreError>,
}

const STEPS: &[Step] = &[Step {
    from: TITLE_AND_PATCH_NAME_VERSION,
    run: title_to_note,
}];

pub fn migrate_preset(text: &str) -> Result<String, StoreError> {
    let mut migrated = text.to_owned();
    for step in STEPS {
        if preset_version(&migrated)? == step.from {
            migrated = (step.run)(&migrated)?;
        }
    }
    let version = preset_version(&migrated)?;
    if version != PRESET_VERSION {
        return Err(StoreError::Format {
            format: PRESET_FORMAT.to_owned(),
            version,
        });
    }
    Ok(migrated)
}

#[derive(Debug, Serialize, Deserialize)]
struct Packet {
    address: String,
    data: String,
}

#[derive(Debug, Deserialize)]
struct TitledPreset {
    name: String,
    model: String,
    created: String,
    patch_name: String,
    #[serde(default)]
    note: Option<String>,
    base: String,
    data_bytes: usize,
    packets: Vec<Packet>,
}

#[derive(Debug, Serialize)]
struct NotedPreset {
    format: &'static str,
    version: u32,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    model: String,
    created: String,
    base: String,
    data_bytes: usize,
    packets: Vec<Packet>,
}

fn title_to_note(text: &str) -> Result<String, StoreError> {
    let titled: TitledPreset = serde_json::from_str(text)?;
    let name = titled.patch_name.trim_end().to_owned();
    let title = titled.name.trim();
    let note = titled
        .note
        .or_else(|| (title != name).then(|| title.to_owned()))
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty());
    let noted = NotedPreset {
        format: PRESET_FORMAT,
        version: NAME_AND_NOTE_VERSION,
        name,
        note,
        model: titled.model,
        created: titled.created,
        base: titled.base,
        data_bytes: titled.data_bytes,
        packets: titled.packets,
    };
    Ok(serde_json::to_string_pretty(&noted)?)
}
