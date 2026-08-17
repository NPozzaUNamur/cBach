//! The read–eval–print loop: read a line, classify it, and act.

use std::io::{self, Write};
use std::net::SocketAddr;

use crate::address::parse_addr;
use crate::command::{classify, Command};
use crate::input::{LineReader, ReadOutcome};
use crate::output::format_resolving;
use crate::runner::{AgentRunner, ConnectFn};

const PROMPT: &str = "cbach> ";

const HELP: &str = "\
Commands:
  <agent>                run a cBach agent, e.g.  tell(x) ; ask(y) || get(z) + nask(w)
  :connect <ip> <port>   change the target service
  :addr                  show the current target
  :help                  show this help
  :quit                  exit (also Ctrl-D)

Terms: an atom (alice, 20, Namur, \"quoted\"), a ?Variable, or a functor f(arg, ...).
Primitives: tell(term) ask(term) nask(term) get(term)   e.g. tell(person(alice, 30))
Operators (loosest to tightest):  +  choice    ||  parallel    ;  sequence
Note: choice (+) commits to one branch nondeterministically.

Editing: up/down recall history, left/right move in the line, Ctrl-C cancels the
line, Ctrl-D exits.";

/// An interactive session bound to a target service.
pub struct Repl {
    runner: Box<dyn AgentRunner>,
    addr: SocketAddr,
    connect: ConnectFn,
}

impl Repl {
    /// Build a REPL over `runner` (targeting `addr`), using `connect` to
    /// retarget on `:connect`.
    pub fn new(runner: Box<dyn AgentRunner>, addr: SocketAddr, connect: ConnectFn) -> Self {
        Self { runner, addr, connect }
    }

    /// Drive the loop until `:quit`, Ctrl-D, or end of input.
    ///
    /// `reader` supplies prompted input (with editing/history in production);
    /// results and messages are written to `output`.
    pub fn run<W: Write>(
        &mut self,
        reader: &mut dyn LineReader,
        output: &mut W,
    ) -> io::Result<()> {
        loop {
            let line = match reader.read_line(PROMPT) {
                ReadOutcome::Line(line) => line,
                // Ctrl-C cancels the current line; the session continues.
                ReadOutcome::Interrupted => {
                    writeln!(output, "(interrupted — type :quit or press Ctrl-D to exit)")?;
                    continue;
                }
                // Ctrl-D / closed input ends the session.
                ReadOutcome::Eof => break,
            };

            if !line.trim().is_empty() {
                reader.remember(&line);
            }

            match classify(&line) {
                Command::Empty => {}
                Command::Quit => break,
                Command::Help => writeln!(output, "{HELP}")?,
                Command::ShowAddr => writeln!(output, "target: {}", self.addr)?,
                Command::Connect { host, port } => self.handle_connect(&host, &port, output)?,
                Command::Agent(source) => self.handle_agent(&source, output)?,
                Command::Unknown(cmd) => {
                    writeln!(output, "unknown command '{cmd}' — type :help")?
                }
            }
        }
        Ok(())
    }

    // Parse and run a cBach agent, printing the result or the error.
    fn handle_agent<W: Write>(&self, source: &str, output: &mut W) -> io::Result<()> {
        // `var <value>` is a `bach!` macro feature (a compile-time Rust splice); at
        // the prompt it has no meaning, and the whitespace strip below would merge
        // it into an atom (`var t` → `vart`). Reject it with a hint before that.
        if looks_like_var_splice(source) {
            return writeln!(
                output,
                "error: `var <value>` is a bach! macro feature, not available here \
                 — use ?Name for a variable"
            );
        }

        // The cBach grammar is whitespace-insensitive but its parser does not skip
        // spaces, and no token may contain whitespace — so stripping spaces lets a
        // user type `tell(a) || tell(b)` naturally.
        let normalized: String = source.chars().filter(|c| !c.is_whitespace()).collect();

        match cbach_rs::lang::parse(&normalized) {
            Ok(agent) => match self.runner.run(agent) {
                Ok(resolving) => writeln!(output, "{}", format_resolving(&resolving))?,
                Err(error) => writeln!(output, "error: {error}")?,
            },
            // Replace the raw parser error with a readable hint.
            Err(_) => writeln!(
                output,
                "error: '{source}' is not a valid cBach agent — try :help"
            )?,
        }
        Ok(())
    }

    // Retarget the service; on success the runner and address are swapped.
    fn handle_connect<W: Write>(
        &mut self,
        host: &str,
        port: &str,
        output: &mut W,
    ) -> io::Result<()> {
        let addr = match parse_addr(host, port) {
            Ok(addr) => addr,
            Err(message) => return writeln!(output, "error: {message}"),
        };
        match (self.connect)(addr) {
            Ok(runner) => {
                self.runner = runner;
                self.addr = addr;
                writeln!(output, "target set to {addr}")
            }
            Err(error) => writeln!(output, "error: {error}"),
        }
    }
}

// True if `source` uses `var` as a standalone word followed by whitespace — the
// `bach!` value-splice form (`var t`), which is never valid prompt syntax and
// would otherwise be silently merged into an atom.
fn looks_like_var_splice(source: &str) -> bool {
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = source.as_bytes();
    let mut from = 0;
    while let Some(rel) = source[from..].find("var") {
        let at = from + rel;
        let boundary_before = at == 0 || !is_word(bytes[at - 1]);
        let ws_after = source[at + 3..].chars().next().is_some_and(char::is_whitespace);
        if boundary_before && ws_after {
            return true;
        }
        from = at + 3;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{ReadOutcome, ScriptedReader};
    use cbach_core::model::agent_resolving::AgentResolving;
    use cbach_rs::ClientError;

    // A stub runner that answers every agent with the same closure-produced result.
    struct StubRunner<F: Fn() -> Result<AgentResolving, ClientError>>(F);

    impl<F: Fn() -> Result<AgentResolving, ClientError>> AgentRunner for StubRunner<F> {
        fn run(&self, _agent: cbach_core::model::agent::Agent) -> Result<AgentResolving, ClientError> {
            (self.0)()
        }
    }

    // A resolving binding `result -> ok`, so its rendering contains "ok".
    fn ok_resolving() -> AgentResolving {
        let mut res = AgentResolving::empty();
        res.bindings.insert("result".into(), "ok".into());
        res
    }

    fn echo_runner() -> Box<dyn AgentRunner> {
        Box::new(StubRunner(|| Ok(ok_resolving())))
    }

    fn addr() -> SocketAddr {
        "127.0.0.1:2138".parse().unwrap()
    }

    fn no_reconnect() -> ConnectFn {
        Box::new(|_addr| Ok(Box::new(StubRunner(|| Ok(ok_resolving())))))
    }

    // Run a scripted session (one entry per line) and return the output.
    fn session(runner: Box<dyn AgentRunner>, connect: ConnectFn, lines: &[&str]) -> String {
        let mut repl = Repl::new(runner, addr(), connect);
        let mut reader = ScriptedReader::lines(lines);
        let mut output = Vec::new();
        repl.run(&mut reader, &mut output).unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn run_should_print_the_resolving_of_an_agent() {
        let out = session(echo_runner(), no_reconnect(), &["tell(x)", ":quit"]);
        assert!(out.contains("ok"), "output was: {out}");
    }

    #[test]
    fn run_should_report_a_parse_error_and_continue() {
        let out = session(echo_runner(), no_reconnect(), &["tell(x)@", "tell(y)", ":quit"]);
        assert!(out.contains("error:"), "expected a parse error, got: {out}");
        assert!(out.contains("ok"), "loop should continue after a parse error: {out}");
    }

    #[test]
    fn run_should_accept_agents_with_whitespace() {
        // A user-friendly spaced agent must parse despite the parser's
        // whitespace-sensitivity.
        let out = session(echo_runner(), no_reconnect(), &["tell(a) || tell(b)", ":quit"]);
        assert!(!out.contains("error:"), "spaced agent should parse, got: {out}");
        assert!(out.contains("ok"));
    }

    #[test]
    fn run_should_reject_a_var_splice_with_a_hint() {
        // `var t` is the macro-only splice form; the prompt rejects it clearly
        // instead of silently merging it into the atom `vart`.
        let out = session(echo_runner(), no_reconnect(), &["tell(temp(var t, london))", ":quit"]);
        assert!(out.contains("bach! macro feature"), "expected a var hint, got: {out}");
        assert!(!out.contains("ok"), "the agent must not run: {out}");
    }

    #[test]
    fn looks_like_var_splice_should_detect_only_the_splice_form() {
        assert!(looks_like_var_splice("tell(temp(var t, x))"));
        assert!(looks_like_var_splice("var x"));
        // `var` glued to a paren or a longer word is not the splice form.
        assert!(!looks_like_var_splice("tell(var(x))"));
        assert!(!looks_like_var_splice("tell(variable)"));
        assert!(!looks_like_var_splice("tell(mavar t)"));
    }

    #[test]
    fn run_should_report_a_run_error_and_continue() {
        let failing: Box<dyn AgentRunner> =
            Box::new(StubRunner(|| Err(ClientError::Connect("refused".into()))));
        let out = session(failing, no_reconnect(), &["tell(x)", ":quit"]);
        assert!(out.contains("error: connect error: refused"), "output was: {out}");
    }

    #[test]
    fn run_should_show_help_and_address() {
        // The blank line exercises the empty-input path.
        let out = session(echo_runner(), no_reconnect(), &[":help", "", ":addr", ":quit"]);
        assert!(out.contains("Commands:"));
        assert!(out.contains("target: 127.0.0.1:2138"));
    }

    #[test]
    fn run_should_retarget_on_connect() {
        let out = session(echo_runner(), no_reconnect(), &[":connect 1.2.3.4 9000", ":addr", ":quit"]);
        assert!(out.contains("target set to 1.2.3.4:9000"), "output was: {out}");
        assert!(out.contains("target: 1.2.3.4:9000"));
    }

    #[test]
    fn run_should_report_a_failed_reconnect() {
        // The connect factory itself fails (e.g. runtime creation).
        let failing: ConnectFn = Box::new(|_| Err(ClientError::Connect("no runtime".into())));
        let out = session(echo_runner(), failing, &[":connect 1.2.3.4 9000", ":quit"]);
        assert!(out.contains("error: connect error: no runtime"), "output was: {out}");
    }

    #[test]
    fn run_should_reject_a_bad_connect_address() {
        // A bad port fails deterministically without name resolution.
        let out = session(echo_runner(), no_reconnect(), &[":connect 1.2.3.4 99999", ":quit"]);
        assert!(out.contains("error: invalid port '99999'"), "output was: {out}");
    }

    #[test]
    fn run_should_flag_an_unknown_command() {
        let out = session(echo_runner(), no_reconnect(), &[":bogus", ":quit"]);
        assert!(out.contains("unknown command ':bogus'"), "output was: {out}");
    }

    #[test]
    fn run_should_stop_on_end_of_input() {
        // No :quit — input simply ends.
        let out = session(echo_runner(), no_reconnect(), &["tell(x)"]);
        assert!(out.contains("ok"));
    }

    #[test]
    fn run_should_continue_after_an_interrupt() {
        // Ctrl-C cancels the line but the session keeps going.
        let mut repl = Repl::new(echo_runner(), addr(), no_reconnect());
        let mut reader = ScriptedReader::outcomes(vec![
            ReadOutcome::Interrupted,
            ReadOutcome::Line("tell(x)".into()),
            ReadOutcome::Line(":quit".into()),
        ]);
        let mut output = Vec::new();
        repl.run(&mut reader, &mut output).unwrap();
        let out = String::from_utf8(output).unwrap();

        assert!(out.contains("interrupted"), "Ctrl-C should be reported: {out}");
        assert!(out.contains("ok"), "loop should continue after Ctrl-C: {out}");
    }
}
