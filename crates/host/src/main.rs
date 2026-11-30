//! Ebbtide's optional native companion.
//!
//! WebExtensions cannot read memory use. Firefox starts this program, sends one
//! request on stdin, reads one reply from stdout, and it exits. It opens no
//! files of the browser's, uses no network, and stays resident for nothing.

mod install;
mod memory;

use serde::Deserialize;
use std::io::{self, Read, Write};
use std::process::ExitCode;

const MAX_REQUEST: u32 = 64 * 1024;

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Request {
    Memory,
}

fn main() -> ExitCode {
    let result = match std::env::args().nth(1).as_deref() {
        Some("install") => install::install(),
        Some("uninstall") => install::uninstall(),
        Some("status") => print_status(),
        Some("--help" | "-h" | "help") => {
            println!("usage: ebbtide-host [install | uninstall | status]");
            Ok(())
        }
        // Firefox passes the manifest's path and the extension's id.
        _ => serve(&mut io::stdin().lock(), &mut io::stdout().lock()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ebbtide-host: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_status() -> io::Result<()> {
    println!("{}", serde_json::to_string_pretty(&memory::read())?);
    Ok(())
}

/// Answers length-prefixed JSON requests until the browser hangs up.
fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let mut len = [0u8; 4];
    loop {
        match input.read_exact(&mut len) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            r => r?,
        }
        let n = u32::from_ne_bytes(len);
        if n > MAX_REQUEST {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "request too large",
            ));
        }
        let mut body = vec![0; n as usize];
        input.read_exact(&mut body)?;
        let reply = match serde_json::from_slice(&body) {
            Ok(Request::Memory) => serde_json::to_vec(&memory::read())?,
            Err(e) => serde_json::to_vec(&serde_json::json!({ "error": e.to_string() }))?,
        };
        output.write_all(&(reply.len() as u32).to_ne_bytes())?;
        output.write_all(&reply)?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(s: &str) -> Vec<u8> {
        let mut v = (s.len() as u32).to_ne_bytes().to_vec();
        v.extend(s.as_bytes());
        v
    }

    fn unframe(b: &[u8]) -> (serde_json::Value, &[u8]) {
        let n = u32::from_ne_bytes(b[..4].try_into().unwrap()) as usize;
        (serde_json::from_slice(&b[4..4 + n]).unwrap(), &b[4 + n..])
    }

    #[test]
    fn answers_each_request() {
        let input = [frame(r#"{"cmd":"memory"}"#), frame("nonsense")].concat();
        let mut out = Vec::new();
        serve(&mut &input[..], &mut out).unwrap();
        let (first, rest) = unframe(&out);
        assert!(first["total"].as_u64().unwrap() > 0);
        let (second, rest) = unframe(rest);
        assert!(second["error"].is_string());
        assert!(rest.is_empty());
    }

    #[test]
    fn rejects_oversized_and_truncated_requests() {
        assert!(serve(&mut &u32::MAX.to_ne_bytes()[..], &mut Vec::new()).is_err());
        assert!(serve(&mut &frame("{}")[..5], &mut Vec::new()).is_err());
    }
}
