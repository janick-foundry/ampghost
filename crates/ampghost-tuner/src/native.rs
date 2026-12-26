use std::time::Duration;

use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr, card};

use crate::error::TunerError;
use crate::input::{AudioBackend, AudioInput};

const KATANA_CARD_MARKER: &str = "KATANA";
const SAMPLE_RATE: u32 = 44_100;
const CHANNELS: usize = 4;
const CHANNEL_COUNT: u32 = 4;
const DRY_GUITAR_CHANNEL: usize = 2;
const PREFERRED_PERIOD_FRAMES: alsa::pcm::Frames = 1024;
const FRAMES_PER_READ: usize = 4096;
const FULL_SCALE: f64 = 2_147_483_648.0;

#[derive(Debug, Default)]
pub struct KatanaAudio;

struct KatanaInput {
    pcm: PCM,
    samples: Vec<i32>,
}

fn katana_card() -> Result<i32, TunerError> {
    for card in card::Iter::new() {
        let card = card?;
        if card.get_name()?.contains(KATANA_CARD_MARKER) {
            return Ok(card.get_index());
        }
    }
    Err(TunerError::NotFound)
}

impl AudioBackend for KatanaAudio {
    fn open(&self) -> Result<Box<dyn AudioInput>, TunerError> {
        let device = format!("hw:{},0", katana_card()?);
        let pcm = PCM::new(&device, Direction::Capture, true)?;
        {
            let params = HwParams::any(&pcm)?;
            params.set_access(Access::RWInterleaved)?;
            params.set_format(Format::S32LE)?;
            params.set_channels(CHANNEL_COUNT)?;
            params.set_rate(SAMPLE_RATE, ValueOr::Nearest)?;
            params.set_period_size_near(PREFERRED_PERIOD_FRAMES, ValueOr::Nearest)?;
            pcm.hw_params(&params)?;
            tracing::info!(
                %device,
                period = params.get_period_size()?,
                buffer = params.get_buffer_size()?,
                "listening to the dry guitar signal"
            );
        }
        pcm.start()?;
        Ok(Box::new(KatanaInput {
            pcm,
            samples: vec![0; FRAMES_PER_READ * CHANNELS],
        }))
    }
}

impl KatanaInput {
    fn restart_after(&self, error: alsa::Error) -> Result<(), TunerError> {
        tracing::debug!(
            error = &error as &dyn std::error::Error,
            "audio input interrupted"
        );
        self.pcm.try_recover(error, true)?;
        self.pcm.start()?;
        Ok(())
    }
}

impl AudioInput for KatanaInput {
    fn sample_rate(&self) -> u32 {
        SAMPLE_RATE
    }

    fn read(&mut self, timeout: Duration) -> Result<Vec<f64>, TunerError> {
        let timeout = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        match self.pcm.wait(Some(timeout)) {
            Ok(true) => {}
            Ok(false) => return Ok(Vec::new()),
            Err(error) => {
                self.restart_after(error)?;
                return Ok(Vec::new());
            }
        }
        let io = self.pcm.io_i32()?;
        let mut dry = Vec::new();
        loop {
            match io.readi(&mut self.samples) {
                Ok(0) => return Ok(dry),
                Ok(frames) => dry.extend(
                    self.samples
                        .as_chunks::<CHANNELS>()
                        .0
                        .iter()
                        .take(frames)
                        .map(|frame| f64::from(frame[DRY_GUITAR_CHANNEL]) / FULL_SCALE),
                ),
                Err(error) if error.errno() == libc::EAGAIN => return Ok(dry),
                Err(error) => {
                    self.restart_after(error)?;
                    return Ok(dry);
                }
            }
        }
    }
}
