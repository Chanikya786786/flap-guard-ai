#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod doppler;
pub mod rppg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DspError {
    InvalidSamplingRate,
    InsufficientSamples { minimum: usize, actual: usize },
    NonFiniteInput,
    MismatchedPatchLengths,
    EmptyRegion,
    InvalidConfig(&'static str),
}

impl std::fmt::Display for DspError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSamplingRate => write!(f, "Sampling rate out of valid bounds"),
            Self::InsufficientSamples { minimum, actual } => {
                write!(f, "Need at least {minimum} samples, got {actual}")
            }
            Self::NonFiniteInput => write!(f, "Non-finite (NaN/Inf) signal value rejected"),
            Self::MismatchedPatchLengths => {
                write!(f, "All ROI patches must share identical frame counts")
            }
            Self::EmptyRegion => write!(f, "ROI must contain at least one patch"),
            Self::InvalidConfig(msg) => write!(f, "Invalid DSP configuration: {msg}"),
        }
    }
}

impl std::error::Error for DspError {}
