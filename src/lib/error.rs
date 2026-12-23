use crate::modules::error::ModuleError;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum OhMyOledError {
    #[error("Generic: {0}")]
    GenericError(String),
    #[error("Error on File {0}")]
    FileFailure(String),
    #[error("{0}")]
    AnyHowError(#[from] anyhow::Error),
    #[error("Module error: {0}")]
    ModuleError(#[from] ModuleError),
}

impl From<String> for OhMyOledError {
    fn from(value: String) -> Self {
        Self::GenericError(value)
    }
}

#[bon::builder]
pub fn log_and_exit(error_str: Option<String>, oh_error: Option<&dyn std::fmt::Display>, exit_code: i32) {
    if let Some(err) = oh_error {
        tracing::error!("{err}");
    } else if let Some(err) = error_str {
        tracing::error!("{err}");
    }

    std::process::exit(exit_code)
}
