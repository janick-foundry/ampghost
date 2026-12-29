use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use midir::{MidiInput, MidiOutput};

use crate::connection::{CLIENT_NAME, MidirTransport};
use crate::error::MidiError;
use crate::transport::{MidiBackend, MidiTransport, PortInfo};

#[derive(Debug)]
struct OpenPort {
    name: String,
    gone: Weak<AtomicBool>,
}

pub struct MidirBackend {
    open: Mutex<Vec<OpenPort>>,
    _port_updates: Option<MidiInput>,
}

impl Default for MidirBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MidirBackend {
    pub fn new() -> Self {
        Self {
            open: Mutex::default(),
            _port_updates: subscribe_to_port_updates(),
        }
    }

    fn mark_gone(&self, present: &BTreeSet<String>) {
        let mut entries = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|entry| {
            let Some(flag) = entry.gone.upgrade() else {
                return false;
            };
            if !present.contains(&entry.name) && !flag.swap(true, Ordering::SeqCst) {
                tracing::info!(port = %entry.name, "MIDI port disappeared");
            }
            true
        });
    }
}

fn subscribe_to_port_updates() -> Option<MidiInput> {
    match MidiInput::new(CLIENT_NAME) {
        Ok(client) => Some(client),
        Err(error) => {
            tracing::warn!(%error, "no updates of the MIDI port list");
            None
        }
    }
}

fn input_names() -> Result<BTreeSet<String>, MidiError> {
    let input = MidiInput::new(CLIENT_NAME)?;
    Ok(input
        .ports()
        .iter()
        .filter_map(|port| input.port_name(port).ok())
        .collect())
}

fn output_names() -> Result<BTreeSet<String>, MidiError> {
    let output = MidiOutput::new(CLIENT_NAME)?;
    Ok(output
        .ports()
        .iter()
        .filter_map(|port| output.port_name(port).ok())
        .collect())
}

impl MidiBackend for MidirBackend {
    fn ports(&self) -> Result<Vec<PortInfo>, MidiError> {
        let inputs = input_names()?;
        let outputs = output_names()?;
        tracing::debug!(?inputs, ?outputs, "MIDI ports listed");
        let present = inputs.intersection(&outputs).cloned().collect();
        self.mark_gone(&present);
        Ok(present.into_iter().map(|name| PortInfo { name }).collect())
    }

    fn open(&self, port: &PortInfo) -> Result<Box<dyn MidiTransport>, MidiError> {
        let gone = Arc::new(AtomicBool::new(false));
        let transport = MidirTransport::connect(&port.name, Arc::clone(&gone))?;
        self.open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(OpenPort {
                name: port.name.clone(),
                gone: Arc::downgrade(&gone),
            });
        tracing::debug!(port = %port.name, "opened MIDI port");
        Ok(Box::new(transport))
    }

    fn other_senders(&self, _port: &PortInfo) -> Result<Vec<String>, MidiError> {
        Err(MidiError::SendersUnavailable)
    }
}
