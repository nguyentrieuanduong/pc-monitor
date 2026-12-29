mod calc;
mod engines;
mod http;
mod plug;
mod plug_events;
mod sampler;
mod server;
mod start;
mod win;

use std::io::Write;
use std::net::TcpListener;
use std::process::ExitCode;

/// Runs in a terminal, where Windows ends it on Ctrl+C or when the terminal is closed.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(address) = start::address(&args) else {
        eprintln!("{}", start::USAGE);
        return ExitCode::FAILURE;
    };
    let error = match TcpListener::bind(&address) {
        Ok(listener) => {
            if let Ok(listening) = listener.local_addr() {
                // It works just as well when nobody can read this.
                let _ = writeln!(std::io::stdout(), "{}", start::announcement(listening, start::lan_address()));
            }
            server::run(listener, plug_events::PlugEvents::watch())
        }
        Err(e) => e,
    };
    eprintln!("pc-monitor stopped on {address}: {error}");
    ExitCode::FAILURE
}
