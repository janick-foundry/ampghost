use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde::Deserialize;

use crate::error::ParamsError;
use crate::param::{Param, RawParam, Source};

const PARAMS_JSON: &str = include_str!("../data/params.json");

const SCHEMA: u32 = 3;

pub const SOURCE_ATTRIBUTION: &str = "Parameter maps derived from Katana Mk2 FxFloorBoard by Colin Willcocks (gumtown), source code 20240515, midi.xml v2.02, GPL";

#[derive(Debug, Deserialize)]
struct RawTable {
    schema: u32,
    params: Vec<RawParam>,
    #[serde(default)]
    type_to_sub: HashMap<String, HashMap<String, String>>,
}

#[derive(Debug)]
pub struct ParamTable {
    params: Vec<Param>,
    by_id: HashMap<String, usize>,
    sub_by_type: HashMap<String, HashMap<u16, String>>,
}

impl ParamTable {
    fn parse() -> Result<Self, ParamsError> {
        let raw: RawTable = serde_json::from_str(PARAMS_JSON)
            .map_err(|error| ParamsError::Json(Arc::new(error)))?;
        if raw.schema != SCHEMA {
            return Err(ParamsError::Parse(format!(
                "unsupported schema {}",
                raw.schema
            )));
        }
        if let Some(param) = raw
            .params
            .iter()
            .find(|param| !has_valid_date(&param.source))
        {
            return Err(ParamsError::Parse(format!(
                "{} has a live verification date that is not YYYY-MM-DD",
                param.id
            )));
        }
        let params = raw.params.into_iter().map(Param::new).collect::<Vec<_>>();
        let by_id = params
            .iter()
            .enumerate()
            .map(|(index, param)| (param.id().to_owned(), index))
            .collect();
        let sub_by_type = raw
            .type_to_sub
            .into_iter()
            .map(|(family, subs)| {
                let subs = subs_by_value(&family, subs)?;
                Ok((family, subs))
            })
            .collect::<Result<_, ParamsError>>()?;
        Ok(Self {
            params,
            by_id,
            sub_by_type,
        })
    }

    pub fn get(&self, id: &str) -> Result<&Param, ParamsError> {
        self.by_id
            .get(id)
            .and_then(|&index| self.params.get(index))
            .ok_or_else(|| ParamsError::Unknown(id.to_owned()))
    }

    pub fn sub_for_type(&self, family: &str, value: u16) -> Option<&str> {
        self.sub_by_type
            .get(family)?
            .get(&value)
            .map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Param> {
        self.params.iter()
    }

    pub fn len(&self) -> usize {
        self.params.len()
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

fn subs_by_value(
    family: &str,
    subs: HashMap<String, String>,
) -> Result<HashMap<u16, String>, ParamsError> {
    subs.into_iter()
        .map(|(key, sub)| match u16::from_str_radix(&key, 16) {
            Ok(value) => Ok((value, sub)),
            Err(error) => Err(ParamsError::Parse(format!(
                "type_to_sub key {key} of {family} is not a hex number: {error}"
            ))),
        })
        .collect()
}

fn has_valid_date(source: &Source) -> bool {
    let Source::Live { date } = source else {
        return true;
    };
    date.len() == 10
        && date.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

pub fn table() -> Result<&'static ParamTable, ParamsError> {
    static TABLE: OnceLock<Result<ParamTable, ParamsError>> = OnceLock::new();
    TABLE
        .get_or_init(ParamTable::parse)
        .as_ref()
        .map_err(Clone::clone)
}
