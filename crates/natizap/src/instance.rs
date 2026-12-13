//! One natizap at a time: two would both speak for the same linked device
//! and write the same local stores. A later launch asks the running one to
//! show itself, then leaves; `natizap mcp` asks it to serve an agent.
//!
//! The running one holds a lock on a file in the data directory, released
//! by the system when it exits, crashes included, and listens on a local
//! port it writes beside it, with a secret only the user can read: any
//! local program can reach the port, and serving an agent hands over the
//! user's messages.

use std::fmt::Write as _;
use std::fs::{File, TryLockError};
use std::io::{self, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SHOW: &str = "show";
const MCP: &str = "mcp";
/// The longest first line a launch sends: a request and the secret.
const LONGEST_HELLO: usize = 128;
/// How long a launch has to say what it wants, so a silent one does not
/// hold up the ones after it.
const HELLO_TIME: Duration = Duration::from_secs(2);

/// Who got to run.
pub(crate) enum Claim {
    /// This launch runs natizap.
    First(Instance),
    /// Another natizap already runs.
    Running,
}

/// What a later launch asks of the running natizap.
pub(crate) enum Asked {
    /// Show the window.
    Show,
    /// Serve the agent at the other end, through `natizap mcp`.
    Mcp(TcpStream),
}

/// The running natizap's hold on the data directory.
pub(crate) struct Instance {
    lock: File,
    listener: TcpListener,
    secret: String,
}

impl Instance {
    /// Claims `dir` for this launch, unless another natizap holds it.
    ///
    /// # Errors
    ///
    /// Fails when the lock or port files cannot be written, no local port
    /// can be opened or the system has no randomness for the secret.
    pub(crate) fn claim(dir: &Path) -> io::Result<Claim> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("natizap.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(Claim::Running),
            Err(TryLockError::Error(error)) => return Err(error),
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let secret = fresh_secret()?;
        let port = listener.local_addr()?.port();
        write_private(&port_file(dir), &format!("{port}\n{secret}\n"))?;
        Ok(Claim::First(Self {
            lock,
            listener,
            secret,
        }))
    }

    /// Hears later launches, one message each, from a thread of its own;
    /// the hold lasts as long as the process.
    pub(crate) fn listen(self) -> async_channel::Receiver<Asked> {
        let (asks, asked) = async_channel::unbounded();
        let Self {
            lock,
            listener,
            secret,
        } = self;
        std::thread::Builder::new()
            .name("natizap-instance".into())
            .spawn(move || {
                let _lock = lock;
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    let Some(ask) = hear(stream, &secret) else {
                        continue;
                    };
                    if asks.send_blocking(ask).is_err() {
                        break;
                    }
                }
            })
            .map_or_else(
                |error| tracing::error!(%error, "cannot hear later launches"),
                drop,
            );
        asked
    }
}

/// What `stream` asks, if it asks anything natizap does; an agent only
/// with the secret.
fn hear(mut stream: TcpStream, secret: &str) -> Option<Asked> {
    stream.set_read_timeout(Some(HELLO_TIME)).ok()?;
    let hello = read_hello(&mut stream).ok()?;
    stream.set_read_timeout(None).ok()?;
    match hello.split_once(' ') {
        None if hello == SHOW => Some(Asked::Show),
        Some((MCP, given)) if given == secret => Some(Asked::Mcp(stream)),
        _ => {
            tracing::warn!("a local program asked YAYAChats something it does not answer");
            None
        }
    }
}

/// The first line on `stream`, read a byte at a time: what follows belongs
/// to whoever is served next, so none of it may be read ahead.
fn read_hello(stream: &mut TcpStream) -> io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0];
    while line.len() < LONGEST_HELLO {
        stream.read_exact(&mut byte)?;
        if byte[0] == b'\n' {
            return String::from_utf8(line)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
        }
        line.push(byte[0]);
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "hello too long"))
}

/// Asks the natizap running from `dir` to show itself.
///
/// # Errors
///
/// Fails when its port cannot be read or it does not answer.
pub(crate) fn ask_to_show(dir: &Path) -> io::Result<()> {
    let (mut stream, _) = reach(dir)?;
    writeln!(stream, "{SHOW}")
}

/// A connection to the MCP server of the natizap running from `dir`.
///
/// # Errors
///
/// Fails when no natizap runs from `dir` or it does not answer.
pub(crate) fn reach_mcp(dir: &Path) -> io::Result<TcpStream> {
    let (mut stream, secret) = reach(dir)?;
    writeln!(stream, "{MCP} {secret}")?;
    Ok(stream)
}

/// A connection to the natizap running from `dir`, and its secret.
fn reach(dir: &Path) -> io::Result<(TcpStream, String)> {
    let written = std::fs::read_to_string(port_file(dir))?;
    let mut lines = written.lines();
    let port: u16 = lines
        .next()
        .unwrap_or_default()
        .trim()
        .parse()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let secret = lines.next().unwrap_or_default().trim().to_owned();
    Ok((TcpStream::connect((Ipv4Addr::LOCALHOST, port))?, secret))
}

fn port_file(dir: &Path) -> PathBuf {
    dir.join("natizap.port")
}

/// A new secret, in hex.
fn fresh_secret() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        }))
}

/// Writes `contents` to `path`, readable by the user alone. On Windows the
/// user's data directory is already theirs alone.
fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let mut options = File::options();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // A file from before natizap wrote secrets keeps its old mode on open.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(contents.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claimed(name: &str) -> io::Result<(PathBuf, Instance)> {
        let dir = std::env::temp_dir().join(format!("natizap-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let Claim::First(first) = Instance::claim(&dir)? else {
            panic!("the first launch must run");
        };
        Ok((dir, first))
    }

    #[test]
    fn a_second_launch_finds_the_first_and_asks_it_to_show() -> io::Result<()> {
        let (dir, first) = claimed("instance")?;
        assert!(matches!(Instance::claim(&dir)?, Claim::Running));
        let asked = first.listen();
        ask_to_show(&dir)?;
        assert!(matches!(asked.recv_blocking(), Ok(Asked::Show)));
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn serves_an_agent_only_with_the_secret_and_keeps_what_it_sends_next() -> io::Result<()> {
        let (dir, first) = claimed("mcp")?;
        let asked = first.listen();
        let port = std::fs::read_to_string(port_file(&dir))?;
        let port: u16 = port.lines().next().unwrap_or_default().parse().unwrap_or(0);
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        writeln!(stranger, "{MCP} guessed")?;

        let mut agent = reach_mcp(&dir)?;
        writeln!(agent, "first request")?;
        let Ok(Asked::Mcp(mut served)) = asked.recv_blocking() else {
            panic!("the agent with the secret must be served");
        };
        let mut request = [0; 14];
        served.read_exact(&mut request)?;
        assert_eq!(&request, b"first request\n");
        assert!(asked.is_empty());
        std::fs::remove_dir_all(&dir)
    }
}
