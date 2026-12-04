use ampghost_engine::PresetEntry;
use ampghost_protocol::PATCH_NAME_LEN;

use crate::i18n::tr;

pub fn shown_name(entry: &PresetEntry) -> String {
    let patch = entry.patch_name.trim_end();
    if patch.is_empty() {
        tr("(no name)")
    } else {
        patch.to_owned()
    }
}

pub fn first_line(note: Option<&str>) -> Option<&str> {
    note.and_then(|text| text.lines().next())
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

const COPY_NUMBER_LIMIT: usize = 999;

pub fn same_name(entry: &PresetEntry, name: &str) -> bool {
    shown_name(entry).eq_ignore_ascii_case(name.trim_end())
}

pub fn numbered_name(name: &str, taken: &[String]) -> Option<String> {
    (2..=COPY_NUMBER_LIMIT).find_map(|number| {
        let suffix = format!(" ({number})");
        let room = PATCH_NAME_LEN.checked_sub(suffix.len())?;
        let base: String = name.trim_end().chars().take(room).collect();
        let candidate = format!("{}{suffix}", base.trim_end());
        (!taken
            .iter()
            .any(|other| other.eq_ignore_ascii_case(&candidate)))
        .then_some(candidate)
    })
}
