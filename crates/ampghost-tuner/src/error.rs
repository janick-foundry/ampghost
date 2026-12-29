#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TunerError {
    #[error("the audio input of the Katana was not found")]
    NotFound,
    #[error("the Katana was disconnected")]
    Disconnected,
    #[error("another application is using the audio input of the Katana")]
    Busy,
    #[cfg(all(feature = "native", target_os = "linux"))]
    #[error("reading the audio input of the Katana failed")]
    Audio(#[source] alsa::Error),
    #[error("the tuner does not work on this system yet")]
    Unsupported,
    #[error("the tuner could not be started")]
    Thread(#[source] std::io::Error),
}

#[cfg(all(feature = "native", target_os = "linux"))]
impl From<alsa::Error> for TunerError {
    fn from(error: alsa::Error) -> Self {
        match error.errno() {
            libc::EBUSY => Self::Busy,
            libc::ENODEV => Self::Disconnected,
            _ => Self::Audio(error),
        }
    }
}
