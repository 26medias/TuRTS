//! Script errors: one kind, a message, and where the problem is.

/// What went wrong. A fault is any kind but `Host` (a host bug) and `Disabled` (the script is off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptErrorKind {
    /// A compile error: syntax, an unknown function, a bad item.
    Syntax,
    /// The script has no `init` or no `on_events`, or one takes the wrong number of arguments.
    Missing,
    /// The instruction budget of one call is used up.
    Budget,
    /// The memory budget of one call is used up.
    Memory,
    /// The script stopped with an error (a wrong type, a bad argument, `unwrap` on an error).
    Runtime,
    /// The state that the script returned is not plain data, or is too deep or too big.
    State,
    /// The host used the runtime in a wrong way (for example, too many events in one call).
    Host,
    /// The script is switched off after too many faults.
    Disabled,
}

impl ScriptErrorKind {
    pub fn name(self) -> &'static str {
        match self {
            ScriptErrorKind::Syntax => "syntax",
            ScriptErrorKind::Missing => "missing",
            ScriptErrorKind::Budget => "budget",
            ScriptErrorKind::Memory => "memory",
            ScriptErrorKind::Runtime => "runtime",
            ScriptErrorKind::State => "state",
            ScriptErrorKind::Host => "host",
            ScriptErrorKind::Disabled => "disabled",
        }
    }
}

/// An error with the file and the line (1-based) when the script text knows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptError {
    pub kind: ScriptErrorKind,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u32>,
}

impl ScriptError {
    pub fn new(kind: ScriptErrorKind, message: impl Into<String>) -> Self {
        ScriptError {
            kind,
            message: message.into(),
            file: None,
            line: None,
        }
    }

    pub fn at(mut self, file: Option<String>, line: Option<u32>) -> Self {
        self.file = file;
        self.line = line;
        self
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => write!(f, "{file}:{line}: ")?,
            (Some(file), None) => write!(f, "{file}: ")?,
            _ => {}
        }
        write!(f, "{} error: {}", self.kind.name(), self.message)
    }
}

impl std::error::Error for ScriptError {}
