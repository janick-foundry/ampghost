use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use crate::assemble::SysexAssembler;
use crate::error::MidiError;
use crate::transport::MidiTransport;

pub(crate) const CLIENT_NAME: &str = "ampghost";

const RECEIVE_SLICE: Duration = Duration::from_millis(50);

struct InputState {
    sender: mpsc::Sender<Vec<u8>>,
    assembler: SysexAssembler,
}

pub(crate) struct MidirTransport {
    name: String,
    _input: MidiInputConnection<InputState>,
    output: MidiOutputConnection,
    receiver: mpsc::Receiver<Vec<u8>>,
    gone: Arc<AtomicBool>,
}

impl MidirTransport {
    pub(crate) fn connect(name: &str, gone: Arc<AtomicBool>) -> Result<Self, MidiError> {
        let (sender, receiver) = mpsc::channel();
        let input = connect_input(name, sender)?;
        let output = connect_output(name)?;
        Ok(Self {
            name: name.to_owned(),
            _input: input,
            output,
            receiver,
            gone,
        })
    }

    fn check_present(&self) -> Result<(), MidiError> {
        if self.gone.load(Ordering::SeqCst) {
            Err(MidiError::PortGone(self.name.clone()))
        } else {
            Ok(())
        }
    }
}

impl MidiTransport for MidirTransport {
    fn port_name(&self) -> &str {
        &self.name
    }

    fn is_present(&self) -> bool {
        !self.gone.load(Ordering::SeqCst)
    }

    fn send(&mut self, message: &[u8]) -> Result<(), MidiError> {
        self.check_present()?;
        tracing::trace!(bytes = ?message, "midi out");
        self.output.send(message).map_err(MidiError::from)
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, MidiError> {
        let deadline = Instant::now() + timeout;
        loop {
            self.check_present()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.receiver.recv_timeout(remaining.min(RECEIVE_SLICE)) {
                Ok(message) => return Ok(Some(message)),
                Err(mpsc::RecvTimeoutError::Timeout) if remaining <= RECEIVE_SLICE => {
                    return Ok(None);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(MidiError::Disconnected),
            }
        }
    }
}

fn on_input(_stamp: u64, chunk: &[u8], state: &mut InputState) {
    let sender = &state.sender;
    state.assembler.push(chunk, |message| {
        if sender.send(message).is_err() {
            tracing::debug!("MIDI receiver gone");
        }
    });
}

fn connect_input(
    name: &str,
    sender: mpsc::Sender<Vec<u8>>,
) -> Result<MidiInputConnection<InputState>, MidiError> {
    let mut input = MidiInput::new(CLIENT_NAME)?;
    input.ignore(Ignore::None);
    let port = input
        .ports()
        .into_iter()
        .find(|port| {
            input
                .port_name(port)
                .is_ok_and(|candidate| candidate == name)
        })
        .ok_or_else(|| MidiError::PortNotFound(name.to_owned()))?;
    let state = InputState {
        sender,
        assembler: SysexAssembler::default(),
    };
    input
        .connect(&port, CLIENT_NAME, on_input, state)
        .map_err(|error| MidiError::Connect {
            port: name.to_owned(),
            kind: error.kind(),
        })
}

fn connect_output(name: &str) -> Result<MidiOutputConnection, MidiError> {
    let output = MidiOutput::new(CLIENT_NAME)?;
    let port = output
        .ports()
        .into_iter()
        .find(|port| {
            output
                .port_name(port)
                .is_ok_and(|candidate| candidate == name)
        })
        .ok_or_else(|| MidiError::PortNotFound(name.to_owned()))?;
    output
        .connect(&port, CLIENT_NAME)
        .map_err(|error| MidiError::Connect {
            port: name.to_owned(),
            kind: error.kind(),
        })
}
