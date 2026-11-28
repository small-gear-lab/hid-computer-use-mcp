use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("no monitor with index {0}")]
    MonitorNotFound(usize),

    /// The selected input backend cannot reach this monitor. Callers must
    /// report this instead of silently sending the input somewhere else.
    #[error("input backend cannot reach monitor {0}")]
    Unreachable(usize),

    #[error("{0} is not supported by this backend")]
    Unsupported(&'static str),

    /// The caller gave arguments that cannot be acted on (reported back to the model).
    #[error("{0}")]
    InvalidArgument(String),

    #[error("invalid key combination: {0}")]
    InvalidKey(#[from] crate::key::KeyParseError),

    #[error("{0}")]
    Backend(String),
}
