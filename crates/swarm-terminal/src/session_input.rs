//! One session's terminal input, written by that session's own thread
//! (ADR 0215).
//!
//! ⚠️ A WRITE TO A TERMINAL THAT IS NOT READING ITS INPUT WAITS IN THE KERNEL,
//! AND IT KEEPS WAITING AFTER THE PROGRAM HAS DIED. Measured 2026-12-07 on this
//! Hive's kernel: a terminal takes 17 to 20 KB that its program has not read,
//! then the write blocks. Killing the program closes the other end and does
//! not wake the write. Until this module, that write ran on the caller's
//! thread under a lock every session shared, so one compacting Claude froze
//! every write and hook report on the host.
//!
//! So the write runs here, on a thread that owns the terminal's writer:
//! - The caller waits at most [`WRITE_PATIENCE`]. A write that is still
//!   going then is acknowledged: this thread finishes it, whole and in order,
//!   when the program reads again. Nothing is dropped and nothing is cut short.
//! - One write is in flight at a time. Input that arrives while one is
//!   pending is refused, with none of it written, so order is kept and nothing
//!   queues without bound.
//! - Stopping the session releases a write the dead program will never read,
//!   by discarding the terminal's unread input until the write completes.
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

/// How long a caller waits for its input to reach the terminal. A terminal
/// that is reading takes input in microseconds; this only runs out on one
/// that is not. It sits well inside the API's ten-second request timeout, so
/// the API always hears an answer.
pub(crate) const WRITE_PATIENCE: Duration = Duration::from_secs(2);

/// How a write the caller handed over ended, as far as the caller waited.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Written {
    /// Every byte is in the terminal.
    Whole,
    /// The terminal has not read enough yet. The session's writer holds the
    /// rest and finishes it, in order, when the program reads again.
    Finishing,
}

#[derive(Debug)]
pub(crate) enum InputRefusal {
    /// An earlier write has not finished. Nothing of this one was written.
    Pending,
    /// The writer is gone. Nothing of this one was written.
    Closed,
    /// The terminal refused the write. Part of it may have been written.
    Failed(io::Error),
}

struct Job {
    bytes: Vec<u8>,
    done: mpsc::SyncSender<io::Result<()>>,
}

/// Whether a write is in flight, with a signal for whoever waits on it.
#[derive(Default)]
struct InFlight {
    busy: Mutex<bool>,
    finished: Condvar,
}

impl InFlight {
    /// Claims the writer for one write; false while another is in flight.
    fn claim(&self) -> bool {
        let Ok(mut busy) = self.busy.lock() else {
            return false;
        };
        if *busy {
            return false;
        }
        *busy = true;
        true
    }

    fn finish(&self) {
        if let Ok(mut busy) = self.busy.lock() {
            *busy = false;
        }
        self.finished.notify_all();
    }

    fn busy(&self) -> bool {
        self.busy.lock().map_or(true, |busy| *busy)
    }

    /// Waits up to `patience` for the write in flight to finish.
    fn wait(&self, patience: Duration) -> bool {
        let Ok(busy) = self.busy.lock() else {
            return false;
        };
        self.finished
            .wait_timeout_while(busy, patience, |busy| *busy)
            .is_ok_and(|(busy, _)| !*busy)
    }
}

/// Everything about one session's input, held by the session.
pub(crate) struct TerminalInput {
    /// The input guard: whoever holds it decides what reaches the terminal
    /// next. Holding it never means waiting on the kernel for longer than
    /// [`WRITE_PATIENCE`].
    pub(crate) guard: Mutex<SessionInput>,
    /// Frees a write the stopped program will never read. Outside `guard`,
    /// because a stop never waits on input.
    pub(crate) release: InputRelease,
    /// Orders this session's writes, takeover changes and hook reports
    /// against each other, and against nothing on any other session. Taken
    /// first, before any registry lock. It replaced a registry-wide lock that
    /// let one terminal that stopped reading freeze every other.
    pub(crate) order: Mutex<()>,
}

/// The writing half of a session's terminal.
pub(crate) struct SessionInput {
    jobs: mpsc::SyncSender<Job>,
    in_flight: Arc<InFlight>,
}

impl SessionInput {
    /// Starts the session's writer thread, which owns `writer` until the
    /// session drops its input.
    pub(crate) fn start(
        name: String,
        mut writer: Box<dyn Write + Send>,
        terminal: Option<PathBuf>,
    ) -> io::Result<TerminalInput> {
        // Room for exactly the one write a caller may hand over: a second is
        // refused before it is sent, so sending never waits.
        let (jobs, received) = mpsc::sync_channel::<Job>(1);
        let in_flight = Arc::new(InFlight::default());
        let finished = Arc::clone(&in_flight);
        thread::Builder::new().name(name).spawn(move || {
            while let Ok(job) = received.recv() {
                let result = writer.write_all(&job.bytes).and_then(|()| writer.flush());
                finished.finish();
                // The caller may have stopped waiting. Its slot holds the
                // answer either way, so this never blocks.
                let _ = job.done.try_send(result);
            }
        })?;
        let release = InputRelease {
            in_flight: Arc::clone(&in_flight),
            terminal,
        };
        Ok(TerminalInput {
            guard: Mutex::new(Self { jobs, in_flight }),
            release,
            order: Mutex::new(()),
        })
    }

    /// Whether an earlier write is still being finished.
    pub(crate) fn busy(&self) -> bool {
        self.in_flight.busy()
    }

    /// Hands `bytes` to the session's writer and waits up to
    /// [`WRITE_PATIENCE`] for them to reach the terminal.
    pub(crate) fn write(&self, bytes: &[u8]) -> Result<Written, InputRefusal> {
        if !self.in_flight.claim() {
            return Err(InputRefusal::Pending);
        }
        let (done, answer) = mpsc::sync_channel(1);
        let job = Job {
            bytes: bytes.to_vec(),
            done,
        };
        if let Err(error) = self.jobs.try_send(job) {
            self.in_flight.finish();
            return Err(match error {
                TrySendError::Full(_) => InputRefusal::Pending,
                TrySendError::Disconnected(_) => InputRefusal::Closed,
            });
        }
        match answer.recv_timeout(WRITE_PATIENCE) {
            Ok(Ok(())) => Ok(Written::Whole),
            Ok(Err(error)) => Err(InputRefusal::Failed(error)),
            Err(RecvTimeoutError::Timeout) => Ok(Written::Finishing),
            Err(RecvTimeoutError::Disconnected) => Err(InputRefusal::Closed),
        }
    }
}

/// Ends a write a stopped session's program will never read.
pub(crate) struct InputRelease {
    in_flight: Arc<InFlight>,
    /// The terminal's own end, which the session opened at spawn. None where
    /// the platform has none to open.
    terminal: Option<PathBuf>,
}

impl InputRelease {
    /// How many times a stop discards unread input before giving up on a
    /// write. Each discard frees what the terminal holds, 17 to 20 KB, and a
    /// host request carries at most 256 KB, so fifty is more than enough.
    const ATTEMPTS: u32 = 50;
    /// How long each discard waits for the write to finish before the next.
    const WAIT: Duration = Duration::from_millis(20);

    /// Called once the program is stopped. Returns whether the writer is free.
    pub(crate) fn release(&self) -> bool {
        if !self.in_flight.busy() {
            return true;
        }
        let Some(terminal) = self.terminal.as_deref() else {
            return false;
        };
        let released =
            discard_unread_input(terminal, || self.in_flight.wait(Self::WAIT), Self::ATTEMPTS);
        if !released {
            tracing::warn!(
                terminal = %terminal.display(),
                "a stopped session's terminal write did not finish; its writer stays blocked"
            );
        }
        released
    }
}

#[cfg(unix)]
fn discard_unread_input(
    terminal: &std::path::Path,
    mut finished: impl FnMut() -> bool,
    attempts: u32,
) -> bool {
    use nix::fcntl::OFlag;
    use nix::sys::termios::{FlushArg, tcflush};
    use std::os::unix::fs::OpenOptionsExt;
    // NOCTTY: the host must never take a worker's terminal as its own.
    let Ok(end) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(OFlag::O_NOCTTY.bits())
        .open(terminal)
    else {
        return false;
    };
    for _ in 0..attempts {
        if tcflush(&end, FlushArg::TCIFLUSH).is_err() {
            return false;
        }
        if finished() {
            return true;
        }
    }
    false
}

#[cfg(not(unix))]
fn discard_unread_input(
    _terminal: &std::path::Path,
    _finished: impl FnMut() -> bool,
    _attempts: u32,
) -> bool {
    false
}
