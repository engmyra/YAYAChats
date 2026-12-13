//! The `natizap mcp` side: MCP clients speak over standard input and
//! output, while the protocol client lives in the running natizap.

use std::io::{self, BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};

/// Passes standard input to `natizap`, a connection to the running
/// natizap's MCP server, and what it answers to standard output, until
/// either side closes.
///
/// # Errors
///
/// Fails when the connection cannot be shared between both directions or
/// standard output cannot be written.
pub fn relay(natizap: &TcpStream) -> io::Result<()> {
    let mut sending = natizap.try_clone()?;
    std::thread::Builder::new()
        .name("natizap-mcp-stdin".into())
        .spawn(move || {
            if let Err(error) = pass_lines(io::stdin().lock(), &mut sending) {
                tracing::warn!(%error, "stopped passing requests to YAYAChats");
            }
            // The client is done: natizap closes the connection, which
            // ends the answers below.
            let _ = sending.shutdown(Shutdown::Write);
        })?;
    pass_lines(BufReader::new(natizap), &mut io::stdout().lock())
}

/// Passes each line on as soon as it is whole. `io::copy` would not: on
/// Linux it splices between pipes and sockets, holding lines back until
/// the input ends, and a client waits for each answer before asking again.
fn pass_lines(mut from: impl BufRead, to: &mut impl Write) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if from.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        to.write_all(&line)?;
        to.flush()?;
    }
}
