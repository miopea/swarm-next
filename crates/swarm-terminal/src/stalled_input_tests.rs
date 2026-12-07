//! One terminal that stops reading its input must not hold up any other
//! terminal on the host, and must not hold up its own callers without bound
//! (ADR 0215).
//!
//! Measured 2026-12-07: about a minute after most of Queen's compactions, the
//! terminal host answered a burst of requests the API had already given up on,
//! and around one of them it logged nothing at all for a minute. Every write
//! and every native interview report took one registry-wide lock, and a write
//! held it across a blocking write to the terminal.
use super::*;
use std::sync::mpsc;

/// How long the stalled terminal's own callers may wait: past the writer's
/// patience, so a bounded write always answers inside it.
const PATIENCE: Duration = Duration::from_secs(3);

/// How long a call on another terminal may take. A write to a terminal that
/// reads its input takes microseconds; a lock shared with the stalled write
/// would hold it for the writer's whole patience, two seconds.
const PROMPT: Duration = Duration::from_millis(500);

fn spawn(registry: &SessionRegistry, script: &str) -> Arc<ProcessTerminalSession> {
    let command = ProviderCommand {
        executable: PathBuf::from("/bin/sh"),
        arguments: vec!["-c".into(), script.into()],
        working_directory: std::env::temp_dir(),
    };
    registry.spawn(&command, TerminalSize::new(24, 80)).unwrap()
}

/// More than the kernel buffers between a terminal and a process that is not
/// reading it, in whole lines so the line discipline keeps every byte, and
/// within one host request.
fn more_than_a_terminal_holds() -> Vec<u8> {
    let line = [b"x".repeat(79), b"\n".to_vec()].concat();
    line.repeat(1024)
}

/// Runs `call` on its own thread and returns its answer if it came within
/// `patience`.
fn in_time<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    patience: Duration,
    call: impl FnOnce() -> T + Send + 'scope,
) -> Option<T> {
    let (sent, received) = mpsc::channel();
    scope.spawn(move || {
        let _ = sent.send(call());
    });
    received.recv_timeout(patience).ok()
}

struct Answers {
    stalled_was_waiting: bool,
    flood: Option<Result<(), SessionRegistryError>>,
    again: Option<Result<(), SessionRegistryError>>,
    /// What waited on the stalled terminal, of the calls on the other one.
    held_up: Vec<&'static str>,
    writer_free_after_stop: bool,
}

#[test]
fn a_terminal_that_stops_reading_holds_up_no_other_terminal() {
    let registry =
        SessionRegistry::new(JournalLimits::default(), 2, [std::env::temp_dir()]).unwrap();
    // A program that never reads its input, as a compacting Claude does not.
    // exec, so stopping the session ends the process holding the terminal.
    let stalled = spawn(&registry, "exec sleep 60");
    let other = spawn(&registry, "cat");
    let flood = more_than_a_terminal_holds();
    let coordination = TerminalWriteProvenance::coordination;

    let answers = std::thread::scope(|scope| {
        let (flood_sent, flood_answer) = mpsc::channel();
        let (registry, stalled_id, flood) = (&registry, stalled.id(), &flood);
        scope.spawn(move || {
            let _ = flood_sent.send(registry.write_local(stalled_id, flood, coordination()));
        });
        std::thread::sleep(Duration::from_millis(500));
        let stalled_was_waiting = flood_answer.try_recv().is_err();

        let mut held_up = Vec::new();
        if in_time(scope, PROMPT, || {
            registry.write_local(other.id(), b"hello\n", coordination())
        })
        .is_none()
        {
            held_up.push("a write");
        }
        // Its content does not matter: a report is ordered against the
        // session's writes before anything reads it.
        if in_time(scope, PROMPT, || {
            registry.observe_native_interview(other.id(), &[7; 32], b"{}")
        })
        .is_none()
        {
            held_up.push("a hook report");
        }
        if in_time(scope, PROMPT, || registry.recent_write_audit(10)).is_none() {
            held_up.push("a read of the write audit");
        }
        let flood = flood_answer.recv_timeout(PATIENCE).ok();
        let again = in_time(scope, PATIENCE, || {
            registry.write_local(stalled.id(), b"more\n", coordination())
        });

        // Ending the program must free the write it will never read, or the
        // writer thread waits in the kernel for good.
        stalled.stop().unwrap();
        let writer_free_after_stop = !stalled.input.guard.lock().unwrap().busy();
        Answers {
            stalled_was_waiting,
            flood,
            again,
            held_up,
            writer_free_after_stop,
        }
    });

    assert!(
        answers.stalled_was_waiting,
        "setup: the terminal took the whole flood, so nothing was stalled"
    );
    assert!(
        answers.held_up.is_empty(),
        "on another terminal, these waited on the stalled one: {:?}",
        answers.held_up
    );
    assert!(
        matches!(answers.flood, Some(Ok(()))),
        "the stalled write was not acknowledged in bounded time for its writer to finish: {:?}",
        answers.flood
    );
    assert!(
        matches!(answers.again, Some(Err(SessionRegistryError::InputPending))),
        "input behind an unfinished write was not refused with nothing written: {:?}",
        answers.again
    );
    assert!(
        answers.writer_free_after_stop,
        "stopping the program left its writer waiting on input nobody will read"
    );
}
