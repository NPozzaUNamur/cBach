//! # cBach CLI
//!
//! An interactive command-line client for a cBach coordination service. It
//! prompts for the service IP and port, then reads cBach agent commands, sends
//! them via `cbach-rs`, and prints the results.

mod address;
mod command;
mod input;
mod output;
mod repl;
mod runner;

use std::io::{self, Write};
use std::net::SocketAddr;

use crate::input::RustylineReader;
use crate::runner::{AgentRunner, BlockingRunner, ConnectFn};

fn main() {
    let mut reader = match RustylineReader::new() {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("failed to start the line editor: {error}");
            std::process::exit(1);
        }
    };
    let mut output = io::stdout();

    let _ = writeln!(output, "cBach CLI");

    // 1. Ask for the target service address.
    let addr = match address::prompt_addr(&mut reader, &mut output) {
        Ok(Some(addr)) => addr,
        Ok(None) => return, // input ended before an address was given
        Err(error) => {
            eprintln!("I/O error: {error}");
            std::process::exit(1);
        }
    };

    // How to (re)build a runner for a target address — used now and on :connect.
    let connect: ConnectFn = Box::new(|addr: SocketAddr| {
        BlockingRunner::connect(addr).map(|runner| Box::new(runner) as Box<dyn AgentRunner>)
    });

    let runner = match connect(addr) {
        Ok(runner) => runner,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    };

    let _ = writeln!(output, "Target {addr}. Type :help for commands.");

    // 2. Interpret commands until :quit or EOF.
    let mut repl = repl::Repl::new(runner, addr, connect);
    if let Err(error) = repl.run(&mut reader, &mut output) {
        eprintln!("I/O error: {error}");
        std::process::exit(1);
    }

    let _ = writeln!(output, "bye");
}
