//! Line input: interactive editing/history via `rustyline` in production, a
//! scripted reader in tests.

use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;

/// The outcome of reading one input line.
#[derive(Debug)]
pub enum ReadOutcome {
    /// A line was entered.
    Line(String),
    /// The current line was interrupted (Ctrl-C).
    Interrupted,
    /// End of input (Ctrl-D, or closed stdin).
    Eof,
}

/// Reads input lines, optionally with editing and history.
pub trait LineReader {
    /// Show `prompt` and read one line.
    fn read_line(&mut self, prompt: &str) -> ReadOutcome;

    /// Record `line` in the recallable history (default: ignore).
    fn remember(&mut self, _line: &str) {}
}

/// Production reader: line editing, history (up/down), in-line navigation
/// (left/right), and Ctrl-C / Ctrl-D, all via `rustyline`.
pub struct RustylineReader {
    editor: DefaultEditor,
}

impl RustylineReader {
    /// Create a reader, initialising the terminal line editor.
    pub fn new() -> rustyline::Result<Self> {
        Ok(Self { editor: DefaultEditor::new()? })
    }
}

impl LineReader for RustylineReader {
    fn read_line(&mut self, prompt: &str) -> ReadOutcome {
        match self.editor.readline(prompt) {
            Ok(line) => ReadOutcome::Line(line),
            Err(ReadlineError::Interrupted) => ReadOutcome::Interrupted,
            Err(ReadlineError::Eof) => ReadOutcome::Eof,
            // Any other read error ends the session.
            Err(_) => ReadOutcome::Eof,
        }
    }

    fn remember(&mut self, line: &str) {
        let _ = self.editor.add_history_entry(line);
    }
}

/// A reader driven by a fixed script, for tests.
#[cfg(test)]
pub(crate) struct ScriptedReader {
    outcomes: std::collections::VecDeque<ReadOutcome>,
}

#[cfg(test)]
impl ScriptedReader {
    /// Yields each line in turn, then `Eof`.
    pub(crate) fn lines(lines: &[&str]) -> Self {
        Self {
            outcomes: lines.iter().map(|l| ReadOutcome::Line((*l).to_string())).collect(),
        }
    }

    /// Yields the given outcomes in turn, then `Eof`.
    pub(crate) fn outcomes(outcomes: Vec<ReadOutcome>) -> Self {
        Self { outcomes: outcomes.into() }
    }
}

#[cfg(test)]
impl LineReader for ScriptedReader {
    fn read_line(&mut self, _prompt: &str) -> ReadOutcome {
        self.outcomes.pop_front().unwrap_or(ReadOutcome::Eof)
    }
}
