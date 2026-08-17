//! Classification of a typed input line into a [`Command`].
//!
//! Meta-commands use a `:` prefix; any other non-empty line is treated as cBach
//! agent source (cBach syntax never starts with `:`).

/// A classified REPL input line.
#[derive(Debug, PartialEq)]
pub enum Command {
    /// A blank line — nothing to do.
    Empty,
    /// Leave the REPL.
    Quit,
    /// Show usage.
    Help,
    /// Show the current target address.
    ShowAddr,
    /// Retarget the service: `:connect <ip> <port>`.
    Connect { host: String, port: String },
    /// cBach agent source to parse and run.
    Agent(String),
    /// An unrecognised `:` command.
    Unknown(String),
}

/// Classify one input line.
pub fn classify(line: &str) -> Command {
    let line = line.trim();
    if line.is_empty() {
        return Command::Empty;
    }

    let Some(meta) = line.strip_prefix(':') else {
        return Command::Agent(line.to_string());
    };

    let mut parts = meta.split_whitespace();
    match parts.next().unwrap_or("") {
        "quit" | "exit" | "q" => Command::Quit,
        "help" | "h" => Command::Help,
        "addr" => Command::ShowAddr,
        "connect" => match (parts.next(), parts.next()) {
            (Some(host), Some(port)) => {
                Command::Connect { host: host.to_string(), port: port.to_string() }
            }
            _ => Command::Unknown(line.to_string()),
        },
        _ => Command::Unknown(line.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_should_treat_a_blank_line_as_empty() {
        assert_eq!(classify("   "), Command::Empty);
    }

    #[test]
    fn classify_should_recognise_quit_aliases() {
        for alias in [":quit", ":exit", ":q"] {
            assert_eq!(classify(alias), Command::Quit);
        }
    }

    #[test]
    fn classify_should_recognise_help_and_addr() {
        assert_eq!(classify(":help"), Command::Help);
        assert_eq!(classify(":h"), Command::Help);
        assert_eq!(classify(":addr"), Command::ShowAddr);
    }

    #[test]
    fn classify_should_parse_connect_with_two_arguments() {
        assert_eq!(
            classify(":connect 1.2.3.4 9000"),
            Command::Connect { host: "1.2.3.4".to_string(), port: "9000".to_string() }
        );
    }

    #[test]
    fn classify_should_reject_connect_without_two_arguments() {
        assert_eq!(classify(":connect 1.2.3.4"), Command::Unknown(":connect 1.2.3.4".to_string()));
    }

    #[test]
    fn classify_should_treat_an_unknown_meta_command_as_unknown() {
        assert_eq!(classify(":bogus"), Command::Unknown(":bogus".to_string()));
    }

    #[test]
    fn classify_should_treat_cbach_source_as_an_agent() {
        assert_eq!(classify("tell(x)"), Command::Agent("tell(x)".to_string()));
        assert_eq!(
            classify("  tell(a) ; ask(b)  "),
            Command::Agent("tell(a) ; ask(b)".to_string())
        );
        assert_eq!(classify("(tell(x))"), Command::Agent("(tell(x))".to_string()));
    }
}
