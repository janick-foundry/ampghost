use ampghost_engine::PresetEntry;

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
