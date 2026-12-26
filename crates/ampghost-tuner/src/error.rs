#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TunerError {
    #[error("the audio input of the Katana was not found")]
    NotFound,
    #[error("the Katana was disconnected")]
    Disconnected,
    #[error("another application is using the audio input of the Katana")]
    Busy,
    #[cfg(feature = "native")]
    #[error("reading the audio input of the Katana failed")]
    Audio(#[source] alsa::Error),
    #[error("the tuner could not be started")]
    Thread(#[source] std::io::Error),
}

#[cfg(feature = "native")]
impl From<alsa::Error> for TunerError {
    fn from(error: alsa::Error) -> Self {
        match error.errno() {
            libc::EBUSY => Self::Busy,
            libc::ENODEV => Self::Disconnected,
            _ => Self::Audio(error),
        }
    }
}
