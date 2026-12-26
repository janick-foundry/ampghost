use std::time::Duration;

use crate::error::TunerError;

pub trait AudioInput {
    fn sample_rate(&self) -> u32;

    fn read(&mut self, timeout: Duration) -> Result<Vec<f64>, TunerError>;
}

pub trait AudioBackend: Send {
    fn open(&self) -> Result<Box<dyn AudioInput>, TunerError>;
}
