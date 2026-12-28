//! External tool parsing and build kind/profile types.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildKind {
    Exe,
    Object,
    Library,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildProfile {
    Debug,
    O0,
    O1,
    O2,
    O3,
    Release,
    Os,
    Oz,
    Size,
}

impl BuildProfile {
    pub(crate) fn cc_flag(self) -> &'static str {
        match self {
            Self::Debug | Self::O0 => "-O0",
            Self::O1 => "-O1",
            Self::O2 | Self::Release => "-O2",
            Self::O3 => "-O3",
            Self::Os | Self::Size => "-Os",
            Self::Oz => "-Oz",
        }
    }

    pub(crate) fn is_debug(self) -> bool {
        matches!(self, Self::Debug | Self::O0)
    }
}

impl BuildKind {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "exe" => Some(Self::Exe),
            "obj" | "object" => Some(Self::Object),
            "lib" | "library" => Some(Self::Library),
            _ => None,
        }
    }

    pub(crate) fn default_output(self, input: &Path) -> PathBuf {
        if self == Self::Exe {
            return PathBuf::from("a.out");
        }

        let stem = input
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("output");
        match self {
            Self::Exe => unreachable!(),
            Self::Object => PathBuf::from(format!("{stem}.o")),
            Self::Library => PathBuf::from(format!("lib{stem}.a")),
        }
    }
}

/// An external tool such as the C compiler, optionally preceded by extra
/// arguments taken from `CC`/`AR` (for example `ccache cc`).
#[derive(Clone)]
pub(crate) struct Tool {
    pub(crate) program: OsString,
    pub(crate) args: Vec<OsString>,
}

impl Tool {
    pub(crate) fn from_env(variable: &str, default: &str) -> Self {
        match env::var(variable) {
            Ok(value) => match parse_tool(&value) {
                Some(tool) => tool,
                None => {
                    eprintln!("loi: environment variable {variable} is empty");
                    process::exit(2);
                }
            },
            Err(env::VarError::NotPresent) => Self {
                program: OsString::from(default),
                args: Vec::new(),
            },
            Err(env::VarError::NotUnicode(value)) => Self {
                program: value,
                args: Vec::new(),
            },
        }
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.args);
        command
    }
}

/// Splits a tool value with POSIX-shell-like rules: whitespace separates
/// arguments, single quotes are literal, double quotes allow backslash
/// escapes, and a backslash escapes the next character outside quotes.
/// Returns `None` when the value contains no tokens.
pub(crate) fn parse_tool(value: &str) -> Option<Tool> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = value.chars();

    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                started = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    current.push(inner);
                }
            }
            '"' => {
                started = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => {
                            if let Some(escaped) = chars.next() {
                                current.push(escaped);
                            }
                        }
                        _ => current.push(inner),
                    }
                }
            }
            '\\' => {
                started = true;
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            }
            ch if ch.is_whitespace() => {
                if started {
                    tokens.push(OsString::from(std::mem::take(&mut current)));
                    started = false;
                }
            }
            _ => {
                started = true;
                current.push(ch);
            }
        }
    }

    if started {
        tokens.push(OsString::from(current));
    }

    let mut tokens = tokens.into_iter();
    let program = tokens.next()?;
    if program.is_empty() {
        return None;
    }
    Some(Tool {
        program,
        args: tokens.collect(),
    })
}
