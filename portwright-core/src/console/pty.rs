//! A UART as a pseudo-terminal (CLI-20): the slave end looks like a serial port to picocom, pyserial, minicom or
//! anything else that wants a tty, bytes written to it go out on TX and bytes received on RX can be read from it.
//!
//! The pty is raw (no echo, no line-end translation): the program on the slave sets whatever it wants. The
//! baud rate and framing a program sets on it are not passed to the dongle, they are set on the console's
//! command line. The bridge holds the slave open itself, so the pty survives programs closing and opening it.

use std::future::Future;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::pty::OpenptFlags;
use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};
use tokio::io::unix::AsyncFd;
use wire_weaver_client::StreamEvent;

use super::{End, RxErrors, UART_TX_MAX};
use crate::error::{Error, Result};
use crate::levels::UartPort;

/// A pseudo-terminal pair: the master is read and written by the bridge, the slave is the path programs open.
pub struct Pty {
    master: AsyncFd<OwnedFd>,
    /// Held open so the master never sees a hang-up and unread bytes wait in the kernel's buffer.
    _slave: OwnedFd,
    path: PathBuf,
    link: Option<PathBuf>,
}

impl Pty {
    /// A new raw pty. Unix only.
    pub fn open() -> Result<Pty> {
        let master = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)
            .map_err(io::Error::from)?;
        rustix::pty::grantpt(&master).map_err(io::Error::from)?;
        rustix::pty::unlockpt(&master).map_err(io::Error::from)?;
        let name = rustix::pty::ptsname(&master, Vec::new()).map_err(io::Error::from)?;
        let path = PathBuf::from(name.to_string_lossy().into_owned());
        let slave = rustix::fs::open(&path, OFlags::RDWR | OFlags::NOCTTY, Mode::empty())
            .map_err(io::Error::from)?;
        let mut termios = tcgetattr(&slave).map_err(io::Error::from)?;
        termios.make_raw();
        tcsetattr(&slave, OptionalActions::Now, &termios).map_err(io::Error::from)?;
        rustix::fs::fcntl_setfl(&master, OFlags::NONBLOCK).map_err(io::Error::from)?;
        // `new` is deprecated for raw fds; an OwnedFd is registered once and owned by the AsyncFd
        #[allow(deprecated)]
        let master = AsyncFd::new(master)?;
        Ok(Pty {
            master,
            _slave: slave,
            path,
            link: None,
        })
    }

    /// The slave's path, e.g. `/dev/pts/5`: what programs open.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Also reachable at `link`, a symbolic link made now and removed when the pty is dropped. An old link there
    /// is replaced, any other file is not.
    pub fn link(&mut self, link: &Path) -> Result<()> {
        if link.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            std::fs::remove_file(link)?;
        }
        std::os::unix::fs::symlink(&self.path, link)?;
        self.link = Some(link.to_owned());
        Ok(())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Some(link) = &self.link {
            let _ = std::fs::remove_file(link);
        }
    }
}

/// What a pty bridge moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtySummary {
    pub end: End,
    /// Bytes read from the pty and sent on TX.
    pub sent: u64,
    /// Bytes received and written to the pty.
    pub received: u64,
    /// Bytes the dongle received but could not deliver (its buffer was full).
    pub lost: u64,
    /// Bytes received while the pty's buffer was full (nothing was reading it).
    pub discarded: u64,
    pub errors: RxErrors,
}

/// Bridges `port` and `pty` until the stream closes or `stop` resolves.
pub async fn run(
    port: &mut UartPort,
    pty: &Pty,
    stop: impl Future<Output = ()>,
) -> Result<PtySummary> {
    tokio::pin!(stop);
    let mut summary = PtySummary {
        end: End::Closed,
        sent: 0,
        received: 0,
        lost: 0,
        discarded: 0,
        errors: RxErrors::default(),
    };
    let mut buf = vec![0u8; UART_TX_MAX];
    loop {
        tokio::select! {
            ready = pty.master.readable() => {
                let mut guard = ready?;
                let read = guard.try_io(|fd| {
                    rustix::io::read(fd.get_ref(), &mut buf).map_err(io::Error::from)
                });
                match read {
                    Ok(Ok(n)) if n > 0 => {
                        port.tx
                            .send_bytes(&buf[..n])
                            .await
                            .map_err(|e| Error::Link(format!("uart tx: {e}")))?;
                        summary.sent += n as u64;
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => return Err(Error::Io(e)),
                    // not ready after all
                    Err(_) => {}
                }
            }
            event = port.rx.recv_event() => {
                match event.map_err(|e| Error::Link(format!("uart rx: {e}")))? {
                    StreamEvent::Item { value, .. } => {
                        summary.errors.add(value.flags.as_ref());
                        let bytes = value.bytes.into_inner();
                        summary.received += bytes.len() as u64;
                        summary.discarded += write_pty(&pty.master, &bytes)?;
                    }
                    StreamEvent::Gap { units, .. } => summary.lost += units,
                    StreamEvent::Closed | StreamEvent::Disconnected => {
                        summary.end = End::Closed;
                        break;
                    }
                    _ => {}
                }
            }
            () = &mut stop => {
                summary.end = End::Stopped;
                break;
            }
        }
    }
    port.tx
        .flush()
        .await
        .map_err(|e| Error::Link(format!("uart tx: {e}")))?;
    Ok(summary)
}

/// Writes `bytes` to the master without waiting: what the pty's buffer has no room for is dropped and counted.
fn write_pty(master: &AsyncFd<OwnedFd>, mut bytes: &[u8]) -> Result<u64> {
    while !bytes.is_empty() {
        match rustix::io::write(master.get_ref(), bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(rustix::io::Errno::AGAIN) => return Ok(bytes.len() as u64),
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(Error::Io(e.into())),
        }
    }
    Ok(0)
}
