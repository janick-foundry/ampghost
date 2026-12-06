use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::blocks::NamedBlock;
use crate::error::StoreError;
use crate::ordered::{OrderedBlocks, named_blocks};

pub const ALB_FORMAT_REV: &str = "0003";
pub const ALB_DEVICE: &str = "KATANA MkII";
pub const ALB_ROWS: usize = 9;
const LEGACY_PATCH_1_LEN: usize = 0x32;
const LEGACY_PATCH_2_START: usize = 0x60;
const LEGACY_SYS_EQ_START: usize = 17;
const LEGACY_SYS_EQ_LEN: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullBackup {
    pub model: Option<String>,
    pub system: Vec<NamedBlock>,
    pub user_patches: Vec<Option<Vec<NamedBlock>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbFile {
    pub format_rev: String,
    pub device: String,
    pub backup: FullBackup,
}

#[derive(Serialize)]
struct AlbOut<'a> {
    system: OrderedBlocks<'a>,
    #[serde(rename = "userPatch")]
    user_patch: Vec<Option<OrderedBlocks<'a>>>,
    #[serde(rename = "formatRev")]
    format_rev: &'static str,
    device: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
}

#[derive(Deserialize)]
struct AlbIn {
    system: BTreeMap<String, Vec<String>>,
    #[serde(rename = "userPatch")]
    user_patch: Vec<Option<BTreeMap<String, Vec<String>>>>,
    #[serde(rename = "formatRev")]
    format_rev: String,
    device: String,
    model: Option<String>,
}

pub fn encode_alb(backup: &FullBackup) -> Result<String, StoreError> {
    if backup.user_patches.len() != ALB_ROWS {
        return Err(StoreError::RowCount(backup.user_patches.len(), ALB_ROWS));
    }
    let file = AlbOut {
        system: OrderedBlocks {
            prefix: "System",
            blocks: &backup.system,
        },
        user_patch: backup
            .user_patches
            .iter()
            .map(|row| {
                row.as_deref().map(|blocks| OrderedBlocks {
                    prefix: "UserPatch",
                    blocks,
                })
            })
            .collect(),
        format_rev: ALB_FORMAT_REV,
        device: ALB_DEVICE,
        model: backup.model.as_deref(),
    };
    Ok(serde_json::to_string(&file)?)
}

pub fn decode_alb(text: &str) -> Result<AlbFile, StoreError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut file: AlbIn = serde_json::from_str(text)?;
    if file.device != ALB_DEVICE {
        return Err(StoreError::Device(file.device));
    }
    if file.user_patch.len() != ALB_ROWS {
        return Err(StoreError::RowCount(file.user_patch.len(), ALB_ROWS));
    }
    upgrade(&mut file)?;
    let user_patches = file
        .user_patch
        .into_iter()
        .map(|row| {
            row.map(|entries| named_blocks("UserPatch", entries))
                .transpose()
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    Ok(AlbFile {
        format_rev: file.format_rev,
        device: file.device,
        backup: FullBackup {
            model: file.model,
            system: named_blocks("System", file.system)?,
            user_patches,
        },
    })
}

fn upgrade(file: &mut AlbIn) -> Result<(), StoreError> {
    match file.format_rev.as_str() {
        ALB_FORMAT_REV => return Ok(()),
        "0000" => file
            .user_patch
            .iter_mut()
            .flatten()
            .for_each(split_legacy_patch),
        "0001" | "0002" => {}
        _ => return Err(StoreError::FormatRev(file.format_rev.clone())),
    }
    add_legacy_sys_eq(&mut file.system);
    Ok(())
}

fn split_legacy_patch(row: &mut BTreeMap<String, Vec<String>>) {
    let Some(patch_1) = row.get_mut("UserPatch%Patch_1") else {
        return;
    };
    let patch_2 = patch_1.iter().skip(LEGACY_PATCH_2_START).cloned().collect();
    patch_1.truncate(LEGACY_PATCH_1_LEN);
    row.insert("UserPatch%Patch_2".to_owned(), patch_2);
}

fn add_legacy_sys_eq(system: &mut BTreeMap<String, Vec<String>>) {
    if system.contains_key("System%SysEq(1)") {
        return;
    }
    let Some(setup) = system.get("System%System") else {
        return;
    };
    let sys_eq = setup
        .iter()
        .skip(LEGACY_SYS_EQ_START)
        .take(LEGACY_SYS_EQ_LEN)
        .cloned()
        .collect();
    system.insert("System%SysEq(1)".to_owned(), sys_eq);
}
