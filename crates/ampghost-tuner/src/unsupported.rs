use crate::error::TunerError;
use crate::input::{AudioBackend, AudioInput};

#[derive(Debug, Default)]
pub struct KatanaAudio;

impl AudioBackend for KatanaAudio {
    fn open(&self) -> Result<Box<dyn AudioInput>, TunerError> {
        Err(TunerError::Unsupported)
    }
}
