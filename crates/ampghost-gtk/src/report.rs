use std::error::Error;

use ampghost_engine::EngineError;

use crate::i18n::tr;

pub fn chain(error: &(dyn Error + 'static)) -> String {
    let mut text = in_plain_words(error);
    let mut current = error.source();
    while let Some(source) = current {
        text.push_str(": ");
        text.push_str(&in_plain_words(source));
        current = source.source();
    }
    text
}

fn in_plain_words(error: &(dyn Error + 'static)) -> String {
    match error.downcast_ref::<EngineError>() {
        Some(EngineError::VerifyFailed { .. }) => tr("the Katana did not take the change"),
        _ => error.to_string(),
    }
}
