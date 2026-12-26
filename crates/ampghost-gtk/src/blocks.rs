use crate::i18n::tr;
use ampghost_params::{Area, Param, ParamKind, ParamTable};
use ampghost_protocol::{PROFILES, PatchImage, TapTempo};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Green,
    Red,
    Yellow,
}

impl Variant {
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "green" => Some(Self::Green),
            "red" => Some(Self::Red),
            "yellow" => Some(Self::Yellow),
            _ => None,
        }
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::Green => "variant-green",
            Self::Red => "variant-red",
            Self::Yellow => "variant-yellow",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Green => "Green Variant",
            Self::Red => "Red Variant",
            Self::Yellow => "Yellow Variant",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Drive,
    Modulation,
    Amp,
    Ambient,
    Other,
}

impl Category {
    pub fn css_class(self) -> Option<&'static str> {
        match self {
            Self::Drive => Some("cat-drive"),
            Self::Modulation => Some("cat-modulation"),
            Self::Amp => Some("cat-amp"),
            Self::Ambient => Some("cat-ambient"),
            Self::Other => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subs {
    Shared,
    Typed(&'static str),
    Slot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionSpec {
    pub param_block: &'static str,
    pub title: &'static str,
    pub titles_rotated_by: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TempoSpec {
    pub tap: TapTempo,
    pub time_param: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockSpec {
    pub key: &'static str,
    pub title: &'static str,
    pub chain_label: Option<&'static str>,
    pub on_param: Option<&'static str>,
    pub type_param: Option<&'static str>,
    pub select_param: Option<&'static str>,
    pub param_blocks: &'static [&'static str],
    pub sections: &'static [SectionSpec],
    pub subs: Subs,
    pub icon: &'static str,
    pub category: Category,
    pub mini: bool,
    pub tempo: Option<TempoSpec>,
}

const fn block(
    key: &'static str,
    title: &'static str,
    chain_label: Option<&'static str>,
    on_param: Option<&'static str>,
    type_param: Option<&'static str>,
    select_param: Option<&'static str>,
    param_blocks: &'static [&'static str],
) -> BlockSpec {
    BlockSpec {
        key,
        title,
        chain_label,
        on_param,
        type_param,
        select_param,
        param_blocks,
        sections: &[],
        subs: Subs::Shared,
        icon: "ampghost-fx-symbolic",
        category: Category::Other,
        mini: false,
        tempo: None,
    }
}

const fn look(spec: BlockSpec, icon: &'static str, category: Category) -> BlockSpec {
    BlockSpec {
        icon,
        category,
        ..spec
    }
}

const fn mini(spec: BlockSpec) -> BlockSpec {
    BlockSpec { mini: true, ..spec }
}

const fn typed(spec: BlockSpec, family: &'static str) -> BlockSpec {
    BlockSpec {
        subs: Subs::Typed(family),
        ..spec
    }
}

const fn slotted(spec: BlockSpec) -> BlockSpec {
    BlockSpec {
        subs: Subs::Slot,
        ..spec
    }
}

const fn sectioned(spec: BlockSpec, sections: &'static [SectionSpec]) -> BlockSpec {
    BlockSpec { sections, ..spec }
}

const fn tapped(spec: BlockSpec, tap: TapTempo, time_param: &'static str) -> BlockSpec {
    BlockSpec {
        tempo: Some(TempoSpec { tap, time_param }),
        ..spec
    }
}

const MOD_FX_TYPES: &str = "mod_fx";

const HARMONIST_SHARED: &str = "harmonist";

const HARMONIST_KEY: &str = "harmonist_master_key";

const MOD_SECTIONS: [SectionSpec; 2] = [
    SectionSpec {
        param_block: "mod_hr_scale_1",
        title: "HR1: User Scale",
        titles_rotated_by: Some(HARMONIST_KEY),
    },
    SectionSpec {
        param_block: "mod_hr_scale_2",
        title: "HR2: User Scale",
        titles_rotated_by: Some(HARMONIST_KEY),
    },
];

const FX_SECTIONS: [SectionSpec; 2] = [
    SectionSpec {
        param_block: "fx_hr_scale_1",
        title: "HR1: User Scale",
        titles_rotated_by: Some(HARMONIST_KEY),
    },
    SectionSpec {
        param_block: "fx_hr_scale_2",
        title: "HR2: User Scale",
        titles_rotated_by: Some(HARMONIST_KEY),
    },
];

const SOLO_SECTIONS: [SectionSpec; 1] = [SectionSpec {
    param_block: "solo_eq",
    title: "Solo EQ",
    titles_rotated_by: None,
}];

const PATCH_SECTIONS: [SectionSpec; 1] = [SectionSpec {
    param_block: "foot_switch",
    title: "Foot Switch",
    titles_rotated_by: None,
}];

const PEDAL_FX_TYPES: &str = "pedal_fx";

pub static BLOCKS: [BlockSpec; 16] = [
    look(
        block(
            "booster",
            "Booster",
            Some("OD"),
            Some("booster_on_off"),
            Some("booster_type"),
            Some("select_booster"),
            &["booster"],
        ),
        "ampghost-booster-symbolic",
        Category::Drive,
    ),
    look(
        sectioned(
            typed(
                block(
                    "mod",
                    "Mod",
                    Some("FX1"),
                    Some("mod_on_off"),
                    Some("mod_type"),
                    Some("select_mod"),
                    &["mod", HARMONIST_SHARED],
                ),
                MOD_FX_TYPES,
            ),
            &MOD_SECTIONS,
        ),
        "ampghost-mod-symbolic",
        Category::Modulation,
    ),
    look(
        block(
            "amp",
            "Amp",
            Some("CH_A"),
            None,
            Some("amp_type"),
            None,
            &["amp"],
        ),
        "ampghost-amp-symbolic",
        Category::Amp,
    ),
    look(
        block(
            "eq1",
            "EQ",
            Some("EQ1"),
            Some("eq1_on_off"),
            Some("eq1_selection"),
            None,
            &["eq1"],
        ),
        "ampghost-eq-symbolic",
        Category::Amp,
    ),
    look(
        block(
            "eq2",
            "EQ 2",
            Some("EQ2"),
            Some("eq2_on_off"),
            Some("eq2_selection"),
            None,
            &["eq2"],
        ),
        "ampghost-eq-symbolic",
        Category::Amp,
    ),
    look(
        sectioned(
            typed(
                block(
                    "fx",
                    "FX",
                    Some("FX2"),
                    Some("fx_on_off"),
                    Some("fx_type"),
                    Some("select_fx"),
                    &["fx", HARMONIST_SHARED],
                ),
                MOD_FX_TYPES,
            ),
            &FX_SECTIONS,
        ),
        "ampghost-fx-symbolic",
        Category::Modulation,
    ),
    tapped(
        look(
            block(
                "delay1",
                "Delay",
                Some("DD1"),
                Some("delay1_on_off"),
                Some("delay1_type"),
                Some("select_delay1"),
                &["delay1"],
            ),
            "ampghost-delay-symbolic",
            Category::Ambient,
        ),
        TapTempo::Delay,
        "delay1_time",
    ),
    tapped(
        look(
            block(
                "delay2",
                "Delay 2",
                Some("DD2"),
                Some("delay2_on_off"),
                Some("delay2_type"),
                Some("select_reverb"),
                &["delay2"],
            ),
            "ampghost-delay2-symbolic",
            Category::Ambient,
        ),
        TapTempo::Delay2,
        "delay2_time",
    ),
    look(
        block(
            "reverb",
            "Reverb",
            Some("RV"),
            Some("reverb_on_off"),
            Some("reverb_type"),
            Some("select_reverb"),
            &["reverb"],
        ),
        "ampghost-reverb-symbolic",
        Category::Ambient,
    ),
    look(
        block(
            "send_return",
            "Send/Return",
            Some("LP"),
            Some("send_return_on_off"),
            None,
            None,
            &["send_return"],
        ),
        "ampghost-send-return-symbolic",
        Category::Other,
    ),
    look(
        block(
            "noise_gate",
            "Noise Gate",
            Some("NS_1"),
            Some("noise_gate_on_off"),
            None,
            None,
            &["noise_gate"],
        ),
        "ampghost-gate-symbolic",
        Category::Amp,
    ),
    look(
        typed(
            block(
                "pedal_fx",
                "Pedal FX",
                Some("PDL"),
                Some("pedal_fx_on_off"),
                Some("pedal_fx_type"),
                None,
                &["pedal_fx"],
            ),
            PEDAL_FX_TYPES,
        ),
        "ampghost-pedal-fx-symbolic",
        Category::Other,
    ),
    mini(look(
        block("cab", "Cabinet", Some("CAB"), None, None, None, &[]),
        "ampghost-cab-symbolic",
        Category::Other,
    )),
    look(
        sectioned(
            block(
                "solo",
                "Solo",
                None,
                Some("solo_on_off"),
                None,
                None,
                &["solo"],
            ),
            &SOLO_SECTIONS,
        ),
        "ampghost-solo-symbolic",
        Category::Other,
    ),
    look(
        slotted(block(
            "contour",
            "Contour",
            None,
            Some("contour_off_on"),
            Some("contour_contour_select"),
            None,
            &["contour"],
        )),
        "ampghost-contour-symbolic",
        Category::Other,
    ),
    look(
        sectioned(
            block("patch", "Patch", None, None, None, None, &["master", "cab"]),
            &PATCH_SECTIONS,
        ),
        "ampghost-patch-symbolic",
        Category::Other,
    ),
];

pub fn spec(key: &str) -> Option<&'static BlockSpec> {
    BLOCKS.iter().find(|spec| spec.key == key)
}

pub fn value(table: &ParamTable, image: &PatchImage, id: &str) -> Option<u16> {
    let param = table.get(id).ok()?;
    param_value(param, image)
}

pub fn param_value(param: &Param, image: &PatchImage) -> Option<u16> {
    let offset = param.patch_offset().ok()?;
    let bytes = (0..u32::from(param.size()))
        .map(|distance| image.get(offset.plus(distance)))
        .collect::<Option<Vec<u8>>>()?;
    param.decode(&bytes).ok()
}

const CHAIN_SLOTS: usize = 20;

fn slot_id(slot: usize) -> String {
    format!("chain_blocks_chain_slot_{slot}")
}

fn slot_param(table: &ParamTable, slot: usize) -> Option<&Param> {
    table.get(&slot_id(slot)).ok()
}

pub fn check_table(table: &ParamTable) -> anyhow::Result<()> {
    let named = BLOCKS
        .iter()
        .flat_map(|spec| [spec.on_param, spec.type_param, spec.select_param])
        .flatten()
        .map(str::to_owned);
    let rotating = BLOCKS
        .iter()
        .flat_map(|spec| spec.sections)
        .filter_map(|section| section.titles_rotated_by)
        .map(str::to_owned);
    let timed = BLOCKS
        .iter()
        .filter_map(|spec| spec.tempo)
        .map(|tempo| tempo.time_param.to_owned());
    for id in named
        .chain(rotating)
        .chain(timed)
        .chain((0..CHAIN_SLOTS).map(slot_id))
    {
        check_readable(table.get(&id)?)?;
    }
    for spec in &BLOCKS {
        if let Some(tempo) = spec.tempo {
            anyhow::ensure!(
                matches!(table.get(tempo.time_param)?.kind(), ParamKind::Range { .. }),
                "tempo parameter {} of block {} is not a range",
                tempo.time_param,
                spec.key
            );
        }
        for name in spec.param_blocks {
            anyhow::ensure!(
                table.iter().any(|param| param.block() == *name),
                "block {} lists parameter block {name}, which has no parameters",
                spec.key
            );
        }
        for section in spec.sections {
            anyhow::ensure!(
                table.iter().any(|param| shown_in_section(param, section)),
                "block {} lists section {}, which has no parameters",
                spec.key,
                section.param_block
            );
        }
        if spec.subs != Subs::Shared {
            check_subs(table, spec)?;
        }
    }
    Ok(())
}

fn check_readable(param: &Param) -> anyhow::Result<()> {
    let offset = param.patch_offset()?;
    for profile in PROFILES {
        let layout = &profile.format.patch_layout;
        anyhow::ensure!(
            (0..u32::from(param.size())).all(|distance| layout.contains(offset.plus(distance))),
            "parameter {} lies outside the patch read from the {}",
            param.id(),
            profile.name
        );
    }
    Ok(())
}

fn check_subs(table: &ParamTable, spec: &BlockSpec) -> anyhow::Result<()> {
    let Some(id) = spec.type_param else {
        anyhow::bail!(
            "block {} has controls per type but no type parameter",
            spec.key
        );
    };
    let ParamKind::Enum { options } = table.get(id)?.kind() else {
        anyhow::bail!("type parameter {id} has no list of types");
    };
    for option in options {
        let sub = sub_for(table, spec, option.value);
        anyhow::ensure!(
            sub.is_some()
                && table.iter().any(|param| {
                    spec.param_blocks.contains(&param.block()) && param.sub() == sub.as_deref()
                }),
            "type {} of parameter {id} has no controls assigned",
            option.label
        );
    }
    let selectable: Vec<String> = options
        .iter()
        .filter_map(|option| sub_for(table, spec, option.value))
        .collect();
    for section in spec.sections {
        for param in table
            .iter()
            .filter(|param| shown_in_section(param, section))
        {
            if let Some(sub) = param.sub() {
                anyhow::ensure!(
                    selectable.iter().any(|known| known == sub),
                    "parameter {} of section {} belongs to group {sub}, which no type of {id} selects",
                    param.id(),
                    section.param_block
                );
            }
        }
    }
    Ok(())
}

fn spec_for_code(table: &ParamTable, code: u8) -> Option<&'static BlockSpec> {
    let label = slot_param(table, 0)?.describe(u16::from(code));
    BLOCKS
        .iter()
        .find(|spec| spec.chain_label == Some(label.as_str()))
}

pub fn reorderable(spec: &BlockSpec) -> bool {
    spec.chain_label.is_some() && !spec.mini
}

pub fn pattern_label(table: &ParamTable, pattern: &[u8]) -> String {
    pattern
        .iter()
        .map(|&code| {
            spec_for_code(table, code).map_or_else(|| code.to_string(), |spec| tr(spec.title))
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

pub fn chain_codes(table: &ParamTable, image: &PatchImage) -> Option<Vec<u8>> {
    (0..CHAIN_SLOTS)
        .map(|slot| {
            let param = slot_param(table, slot)?;
            u8::try_from(param_value(param, image)?).ok()
        })
        .collect()
}

pub fn chain_order(table: &ParamTable, image: &PatchImage) -> Vec<&'static BlockSpec> {
    let mut order: Vec<&'static BlockSpec> = Vec::new();
    for code in chain_codes(table, image).unwrap_or_default() {
        if let Some(spec) = spec_for_code(table, code)
            && !order.contains(&spec)
        {
            order.push(spec);
        }
    }
    for spec in &BLOCKS {
        if spec.chain_label.is_some() && !order.contains(&spec) {
            order.push(spec);
        }
    }
    order
}

pub fn extras() -> impl Iterator<Item = &'static BlockSpec> {
    BLOCKS.iter().filter(|spec| spec.chain_label.is_none())
}

pub fn variant(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<Variant> {
    let param = table.get(spec.select_param?).ok()?;
    let selected = param_value(param, image)?;
    Variant::from_label(&param.describe(selected))
}

pub fn is_on(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<bool> {
    spec.on_param
        .and_then(|id| value(table, image, id))
        .map(|value| value != 0)
}

pub fn type_value(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<u16> {
    spec.type_param.and_then(|id| value(table, image, id))
}

pub fn type_label(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<String> {
    let param = table.get(spec.type_param?).ok()?;
    let value = param_value(param, image)?;
    Some(pretty_label(&param.describe(value)))
}

pub fn pretty_label(label: &str) -> String {
    let trimmed = label.trim().trim_end_matches(':').trim_end();
    if let Some(inner) = trimmed
        .strip_prefix("Var [")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return format!("{} Variation", title_case(inner));
    }
    if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return title_case(inner);
    }
    trimmed.to_owned()
}

fn title_case(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut characters = word.chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + &characters.as_str().to_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sub_for(table: &ParamTable, spec: &BlockSpec, value: u16) -> Option<String> {
    match spec.subs {
        Subs::Shared => None,
        Subs::Typed(family) => table.sub_for_type(family, value).map(str::to_owned),
        Subs::Slot => Some((u32::from(value) + 1).to_string()),
    }
}

fn shown_in_section(param: &Param, section: &SectionSpec) -> bool {
    param.area() == Area::Patch && !param.is_hidden() && param.block() == section.param_block
}

fn selected_sub(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<String> {
    type_value(table, image, spec).and_then(|value| sub_for(table, spec, value))
}

fn fits_selected_type(spec: &BlockSpec, selected: Option<&str>, param: &Param) -> bool {
    spec.subs == Subs::Shared || param.sub().is_none() || param.sub() == selected
}

pub fn section_params(
    table: &'static ParamTable,
    image: &PatchImage,
    spec: &BlockSpec,
    section: &SectionSpec,
) -> Vec<&'static Param> {
    let selected = selected_sub(table, image, spec);
    table
        .iter()
        .filter(|param| shown_in_section(param, section))
        .filter(|param| fits_selected_type(spec, selected.as_deref(), param))
        .collect()
}

pub fn title_rotation(table: &ParamTable, image: &PatchImage, spec: &BlockSpec) -> Option<u16> {
    spec.sections
        .iter()
        .find_map(|section| section.titles_rotated_by)
        .and_then(|id| value(table, image, id))
}

pub fn section_titles(
    table: &ParamTable,
    image: &PatchImage,
    section: &SectionSpec,
    params: &[&Param],
) -> Vec<String> {
    let rotation = section
        .titles_rotated_by
        .and_then(|id| value(table, image, id))
        .map_or(0, usize::from);
    (0..params.len())
        .filter_map(|index| params.get((index + rotation) % params.len()))
        .map(|param| pretty_label(param.label()))
        .collect()
}

pub fn block_params(
    table: &'static ParamTable,
    image: &PatchImage,
    spec: &BlockSpec,
) -> Vec<&'static Param> {
    let selected = selected_sub(table, image, spec);
    table
        .iter()
        .filter(|param| param.area() == Area::Patch && !param.is_hidden())
        .filter(|param| spec.param_blocks.contains(&param.block()))
        .filter(|param| {
            let id = Some(param.id());
            id != spec.on_param
                && id != spec.type_param
                && id != spec.select_param
                && id != spec.tempo.map(|tempo| tempo.time_param)
        })
        .filter(|param| fits_selected_type(spec, selected.as_deref(), param))
        .collect()
}
