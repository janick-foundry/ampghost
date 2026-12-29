mod error;
mod official;
mod param;
mod table;

pub use error::ParamsError;
pub use official::{
    Normalised, OfficialRange, conform_to_official, official_ranges, whole_value_offsets,
};
pub use param::{Area, EnumOption, Param, ParamKind, Source};
pub use table::{ParamTable, SOURCE_ATTRIBUTION, table};
