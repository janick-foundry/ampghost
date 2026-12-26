mod assemble;
#[cfg(feature = "native")]
mod connection;
mod error;
#[cfg(all(feature = "native", not(target_os = "linux")))]
mod listed;
#[cfg(all(feature = "native", target_os = "linux"))]
mod native;
mod transport;

pub use assemble::SysexAssembler;
pub use error::MidiError;
#[cfg(all(feature = "native", not(target_os = "linux")))]
pub use listed::MidirBackend;
#[cfg(all(feature = "native", target_os = "linux"))]
pub use native::MidirBackend;
pub use transport::{
    KATANA_PORT_MARKER, MidiBackend, MidiTransport, PortInfo, PortWatch, katana_candidates,
};
