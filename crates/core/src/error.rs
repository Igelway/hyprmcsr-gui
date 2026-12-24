use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "invalid profile name {0:?}: use only letters, digits, '.', '_' and '-' (not '.' or '..')"
    )]
    InvalidProfileName(String),

    #[error("cannot resolve configuration path: {0}")]
    MissingHome(String),

    #[error("failed to read {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("failed to write {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("invalid JSON in {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("invalid configuration: {0}")]
    Config(String),

    #[error("{0}")]
    Conflict(String),

    #[error("profile {0:?} does not exist")]
    ProfileNotFound(String),

    #[error("Minecraft window not found")]
    WindowNotFound,

    #[error("hyprctl failed: {0}")]
    Hyprctl(String),

    #[error("invalid mode operation: {0}")]
    Mode(String),

    #[error("PrismLauncher is running and must be closed before updating the wrapper command")]
    PrismRunning,

    #[error("missing dependency: {0}")]
    Dependency(String),

    #[error("JAR operation failed: {0}")]
    Jar(String),

    #[error("audio operation failed: {0}")]
    Audio(String),

    #[error("world cleanup failed: {0}")]
    WorldCleanup(String),

    #[error("monitor layout failed: {0}")]
    Monitor(String),

    #[error("session error: {0}")]
    Session(String),

    #[error("daemon error: {0}")]
    Daemon(String),

    #[error("command failed: {0}")]
    Command(String),

    #[error("update failed: {0}")]
    Update(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Error {
    pub fn kind(&self) -> &'static str {
        match self {
            Error::InvalidProfileName(_) => "InvalidProfileName",
            Error::MissingHome(_) => "MissingHome",
            Error::Read { .. } | Error::Write { .. } | Error::Json { .. } => "Config",
            Error::Config(_) => "Config",
            Error::Conflict(_) => "Conflict",
            Error::ProfileNotFound(_) => "ProfileNotFound",
            Error::WindowNotFound => "WindowNotFound",
            Error::Hyprctl(_) => "Hyprctl",
            Error::Mode(_) => "Mode",
            Error::PrismRunning => "PrismRunning",
            Error::Dependency(_) => "Dependency",
            Error::Jar(_) => "Jar",
            Error::Audio(_) => "Audio",
            Error::WorldCleanup(_) => "WorldCleanup",
            Error::Monitor(_) => "Monitor",
            Error::Session(_) => "Session",
            Error::Daemon(_) => "Daemon",
            Error::Command(_) => "Command",
            Error::Update(_) => "Update",
            Error::Invalid(_) => "invalid_params",
            Error::Io(_) => "Io",
        }
    }

    pub fn rpc_code(&self) -> i32 {
        match self {
            Error::InvalidProfileName(_) => -32001,
            Error::Invalid(_) => -32602,
            Error::MissingHome(_)
            | Error::Read { .. }
            | Error::Write { .. }
            | Error::Json { .. }
            | Error::Config(_)
            | Error::ProfileNotFound(_) => -32002,
            Error::Conflict(_) => -32014,
            Error::WindowNotFound => -32003,
            Error::Hyprctl(_) => -32004,
            Error::Mode(_) => -32005,
            Error::PrismRunning => -32006,
            Error::Dependency(_) => -32007,
            Error::Jar(_) => -32008,
            Error::Audio(_) => -32009,
            Error::WorldCleanup(_) => -32010,
            Error::Monitor(_) => -32013,
            Error::Session(_) => -32011,
            Error::Daemon(_) | Error::Io(_) | Error::Command(_) | Error::Update(_) => -32012,
        }
    }
}

pub fn io_at(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Read { path, source }
}

pub fn write_at(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> Error {
    let path = path.into();
    move |source| Error::Write { path, source }
}
