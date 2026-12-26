use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::TunerError;
use crate::input::AudioBackend;
use crate::note::{Note, NoteFollower};
use crate::pitch::detect;
use crate::steady::Steady;

const ANALYZED_SAMPLES: usize = 4096;
const NEW_SAMPLES_PER_READING: usize = 1536;
const READ_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub enum Reading {
    Silence,
    Tone(Note),
    Failed(TunerError),
}

#[derive(Debug)]
pub struct Tuner {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Tuner {
    pub fn start(
        backend: Box<dyn AudioBackend>,
        sink: Box<dyn Fn(Reading) + Send>,
    ) -> Result<Self, TunerError> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("ampghost-tuner".to_owned())
            .spawn(move || {
                if let Err(error) = listen(&*backend, &*sink, &stopped) {
                    tracing::warn!(error = &error as &dyn std::error::Error, "tuner stopped");
                    sink(Reading::Failed(error));
                }
            })
            .map_err(TunerError::Thread)?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Tuner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::warn!("tuner thread panicked");
        }
    }
}

fn listen(
    backend: &dyn AudioBackend,
    sink: &dyn Fn(Reading),
    stop: &AtomicBool,
) -> Result<(), TunerError> {
    let mut input = backend.open()?;
    let mut steady = Steady::default();
    let mut follower = NoteFollower::default();
    let mut samples = Vec::new();
    let mut unread = 0;
    while !stop.load(Ordering::SeqCst) {
        let new = input.read(READ_TIMEOUT)?;
        unread += new.len();
        samples.extend(new);
        if samples.len() < ANALYZED_SAMPLES || unread < NEW_SAMPLES_PER_READING {
            continue;
        }
        unread = 0;
        samples.drain(..samples.len() - ANALYZED_SAMPLES);
        let frequency = steady.push(detect(&samples, input.sample_rate()));
        sink(
            follower
                .follow(frequency)
                .map_or(Reading::Silence, Reading::Tone),
        );
    }
    Ok(())
}
