//! Owned periodic services: stop admission, finish the current pass, then join.
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{
    sync::{Notify, watch},
    task::JoinSet,
};

pub(super) struct BackgroundServices {
    stop: watch::Sender<bool>,
    tasks: JoinSet<()>,
}

/// When a periodic service runs: every `period` after its last pass, and, when
/// woken, no sooner than `min_gap` after it (ADR 0204).
#[derive(Clone, Copy)]
pub(super) struct Cadence {
    pub(super) period: Duration,
    pub(super) min_gap: Duration,
    pub(super) immediate: bool,
}

impl BackgroundServices {
    pub(super) fn new() -> Self {
        let (stop, _) = watch::channel(false);
        Self {
            stop,
            tasks: JoinSet::new(),
        }
    }

    pub(super) fn stop_signal(&self) -> watch::Sender<bool> {
        self.stop.clone()
    }

    pub(super) fn periodic<F, Fut>(&mut self, period: Duration, immediate: bool, mut run: F)
    where
        F: FnMut() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send,
    {
        self.periodic_with_wakeup(
            Cadence {
                period,
                min_gap: Duration::ZERO,
                immediate,
            },
            None,
            None,
            move |_| run(),
        );
    }

    pub(super) fn periodic_with_wakeup<F, Fut>(
        &mut self,
        cadence: Cadence,
        wakeup: Option<Arc<Notify>>,
        // Also runs a pass when this arrives (ADR 0140): the end of a pacing
        // cooldown that may be holding a delivery back.
        deadline: Option<Arc<swarm_api::CoordinationDeadline>>,
        mut run: F,
    ) where
        F: FnMut(swarm_api::PassKind) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send,
    {
        let Cadence {
            period,
            min_gap,
            immediate,
        } = cadence;
        // ⚠️ A TRIPWIRE, NOT A CAPACITY LIMIT. Shutdown stops admission, lets the
        // current pass finish, and JOINS every service here; a service spawned
        // anywhere else is not joined and its half-written delivery is lost.
        // The count exists so that adding one makes somebody read this.
        //
        // It panics at BOOT, which is severe on purpose and worth knowing before
        // you add the next one: a seventh service raised here without thought is
        // a Hive that will not start. Raise it deliberately, having checked the
        // new service is owned by this struct and finishes its pass promptly.
        //
        // 7 since 2026-09-11, when the release sweep that closes the tickets a
        // release carried was added.
        //
        // 8 since 2026-09-21, for the federation event socket. Raised
        // deliberately, having checked what this comment asks: it IS owned by
        // this struct, and its pass IS bounded — each pass dials, listens for a
        // fixed window, and returns, precisely so shutdown can join it. An
        // unbounded socket loop would have been the wrong shape and this
        // tripwire is what forced that design.
        //
        // 9 since 2026-09-21, for the watch frame relay. Raised deliberately on
        // the same check: owned here, and each pass dials, relays for a bounded
        // window and returns. It also re-reads the watch lease every poll, so a
        // watch ended on this machine stops this service producing without
        // waiting for the window to expire — the tripwire is what made that
        // liveness re-check get written rather than assumed.
        //
        // 10 since 2026-09-24, for the held Hive's side of a takeover, on the
        // same terms: owned here, a bounded window per pass, and the lease
        // re-read every poll, so "Take back control" on this machine stops it
        // relaying and writing without waiting for Keeper.
        //
        // 11 since 2026-10-13, for the check gate's CI reads (ADR 0115), on the
        // same terms: owned here, and each pass is bounded — at most ten tasks,
        // each gh call capped at twenty seconds, and no task started once the
        // pass has run a minute, so shutdown never waits long on it.
        //
        // 12 since 2026-11-11, for GitHub's asks of the operator (ADR 0170), on
        // the same terms as the check gate: owned here, every gh call capped at
        // twenty seconds, at most two searches and ten direct reads a pass, and
        // no direct read started once the pass has run a minute.
        //
        // 13 since 2026-12-18, for the operator's deployment hooks (ADR 0317),
        // on the same terms: owned here, and each pass is bounded. It starts at
        // most five runs and none once it has run a minute, every run is
        // stopped after a minute, and the child is killed if the pass is
        // dropped. Most passes find nothing queued and run nothing.
        //
        // 14 since 2026-12-25, for the look at the agent switchboard (ADR
        // 0339), on the same terms: owned here, and each pass is bounded.
        // Every call is capped at twenty seconds, one that gets no answer ends
        // the pass, and no task is started once it has run a minute. Nothing
        // is asked while no switchboard is connected.
        //
        // 15 since 2026-12-25, for the switchboard's events (ADR 0343). Its
        // pass is NOT bounded in time: it ends on the stop signal instead,
        // which it waits on beside the stream. It writes nothing, so being
        // dropped there loses nothing.
        //
        // 16 since 2026-12-28, for the email replies finished work was closed
        // without (ADR 0344), on the same terms: owned here, and each pass is
        // bounded. It writes at most two, each turn is stopped after 45
        // seconds, and the child is killed if the pass is dropped.
        assert!(
            self.tasks.len() < 16,
            "all background services need a bounded owner"
        );
        let mut stop = self.stop.subscribe();
        self.tasks.spawn(async move {
            let mut interval = tokio::time::interval(period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            if !immediate {
                interval.tick().await;
            }
            let mut last_finished: Option<tokio::time::Instant> = None;
            loop {
                if *stop.borrow() {
                    break;
                }
                let kind = tokio::select! {
                    biased;
                    _ = stop.changed() => break,
                    () = async {
                        if let Some(wakeup) = &wakeup {
                            wakeup.notified().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => swarm_api::PassKind::Wakeup,
                    () = async {
                        if let Some(deadline) = &deadline {
                            deadline.reached().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                    } => swarm_api::PassKind::Deadline,
                    _ = interval.tick() => swarm_api::PassKind::Tick,
                };
                // A woken pass waits out the gap after the last one, so a run
                // of wakeups and staggered cooldown ends shares one pass
                // instead of running them back to back (ADR 0204). What woke
                // it is not lost: the pass reads everything due.
                if let Some(finished) = last_finished {
                    let ready = finished + min_gap;
                    if kind != swarm_api::PassKind::Tick && tokio::time::Instant::now() < ready {
                        tokio::select! {
                            biased;
                            _ = stop.changed() => break,
                            () = tokio::time::sleep_until(ready) => {}
                        }
                    }
                }
                if *stop.borrow() {
                    break;
                }
                // Do not select cancellation against a partially written delivery.
                run(kind).await;
                last_finished = Some(tokio::time::Instant::now());
                // The interval counts from the end of the last pass, whatever
                // ran it, so a tick never lands straight after a woken pass.
                interval.reset();
            }
        });
    }

    pub(super) async fn shutdown(self) {
        self.shutdown_with_budget(Duration::from_secs(45)).await;
    }

    async fn shutdown_with_budget(mut self, budget: Duration) {
        self.stop.send_replace(true);
        let finished = tokio::time::timeout(budget, async {
            while let Some(result) = self.tasks.join_next().await {
                if let Err(error) = result {
                    tracing::warn!(%error, "background service did not finish cleanly");
                }
            }
        })
        .await;
        if finished.is_err() {
            tracing::warn!(
                remaining = self.tasks.len(),
                "background shutdown budget exhausted; unfinished deliveries require existing uncertain recovery"
            );
            self.tasks.abort_all();
            while self.tasks.join_next().await.is_some() {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// ADR 0140: the supervisor runs a pass when a pacing cooldown ends,
    /// without waiting for its tick or for anybody to wake it, and only once.
    #[tokio::test(start_paused = true)]
    async fn the_end_of_a_cooldown_runs_a_pass_once() {
        let mut services = BackgroundServices::new();
        let deadline = Arc::new(swarm_api::CoordinationDeadline::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new(Notify::new());
        services.periodic_with_wakeup(
            Cadence {
                period: Duration::from_secs(3600),
                min_gap: Duration::ZERO,
                immediate: false,
            },
            Some(Arc::new(Notify::new())),
            Some(deadline.clone()),
            {
                let calls = calls.clone();
                let entered = entered.clone();
                move |kind| {
                    assert_eq!(kind, swarm_api::PassKind::Deadline);
                    let calls = calls.clone();
                    let entered = entered.clone();
                    async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        entered.notify_one();
                    }
                }
            },
        );
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing due yet");
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        deadline.set(Some(now + 120));
        tokio::time::timeout(Duration::from_secs(121), entered.notified())
            .await
            .expect("the pass runs when the cooldown ends, long before the hourly tick");
        tokio::time::sleep(Duration::from_secs(1_000)).await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a spent deadline does not keep running passes"
        );
        services.shutdown().await;
    }

    /// ADR 0204: a woken pass waits out the gap after the last pass, the
    /// interval counts from the end of the last pass whatever ran it, and each
    /// pass is told why it ran.
    #[tokio::test(start_paused = true)]
    async fn a_woken_pass_waits_out_the_gap_and_the_tick_counts_from_the_last_pass() {
        use swarm_api::PassKind::{Deadline, Tick, Wakeup};
        let mut services = BackgroundServices::new();
        let wakeup = Arc::new(Notify::new());
        let deadline = Arc::new(swarm_api::CoordinationDeadline::default());
        let start = tokio::time::Instant::now();
        let passes = Arc::new(std::sync::Mutex::new(Vec::new()));
        services.periodic_with_wakeup(
            Cadence {
                period: Duration::from_secs(30),
                min_gap: Duration::from_secs(5),
                immediate: true,
            },
            Some(wakeup.clone()),
            Some(deadline.clone()),
            {
                let passes = passes.clone();
                move |kind| {
                    passes
                        .lock()
                        .unwrap()
                        .push((kind, start.elapsed().as_secs()));
                    async {}
                }
            },
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        wakeup.notify_one();
        tokio::time::sleep(Duration::from_secs(11)).await;
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap();
        deadline.set(Some(now + 1));
        tokio::time::sleep(Duration::from_secs(40)).await;
        services.shutdown().await;
        let passes = passes.lock().unwrap().clone();
        let kinds = passes.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [Tick, Wakeup, Deadline, Tick], "{passes:?}");
        assert_eq!(passes[0].1, 0);
        assert_eq!(
            passes[1].1, 5,
            "woken at 1 s, it waited out the gap: {passes:?}"
        );
        // The deadline is set in wall-clock seconds, so it lands a second
        // either side; it is past the gap either way.
        assert!((12..=14).contains(&passes[2].1), "{passes:?}");
        assert_eq!(
            passes[3].1,
            passes[2].1 + 30,
            "the tick counts from the last pass, not from the one before: {passes:?}"
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn shutdown_after_real_pty_paste_finishes_enter_and_durable_delivery() {
        use swarm_domain::{ProviderKind, TaskDispatchState, TaskState};
        use swarm_terminal::{
            HostClient, HostRequest, HostResponse, JournalLimits, ProviderCommand, SessionRegistry,
            TerminalSize,
        };
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path().canonicalize().unwrap();
        let registry = Arc::new(
            SessionRegistry::new(JournalLimits::new(64 * 1024, 256), 1, [workspace.clone()])
                .unwrap(),
        );
        let session = registry.spawn(&ProviderCommand {
            executable: "/bin/sh".into(),
            arguments: vec!["-c".into(), "printf '❯ \\nauto mode on\\n'; while IFS= read -r line; do printf 'CONSUMED:%s\\n❯ \\nauto mode on\\n' \"$line\"; done".into()],
            working_directory: workspace.clone(),
        }, TerminalSize::new(24, 240)).unwrap();
        let socket = workspace.join("host.sock");
        let host = swarm_terminal_host::HostServer::bind(&socket, registry).unwrap();
        let server = tokio::spawn(host.run());
        let client = HostClient::new(socket);
        let session_id = session.id();
        let read_client = client.clone();
        let read = || async {
            match read_client
                .request(&HostRequest::Read {
                    session_id,
                    after_sequence: None,
                })
                .await
                .unwrap()
            {
                HostResponse::Output {
                    resume: swarm_terminal::Resume::Snapshot { snapshot },
                    ..
                } => swarm_terminal::snapshot_plain_text(
                    &snapshot.bytes,
                    snapshot.rows,
                    snapshot.columns,
                ),
                other => panic!("expected snapshot: {other:?}"),
            }
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while !read().await.contains("auto mode on") {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let store = swarm_persistence::TaskStore::in_memory().unwrap();
        let worker = store
            .create_worker(
                "Shutdown fixture",
                ProviderKind::ClaudeCode,
                &workspace.to_string_lossy(),
                false,
                1,
            )
            .unwrap();
        store.bind_worker_session(worker.id, session_id).unwrap();
        let task = store
            .create_task("SHUTDOWN-PASTE-FIXTURE", &workspace.to_string_lossy())
            .unwrap();
        store.transition_task(task.id, TaskState::Ready).unwrap();
        store.assign_task(task.id, session_id).unwrap();
        let state = swarm_api::AppState::default()
            .with_terminal_host(client, "fixture-only")
            .with_task_store(store.clone());
        let mut services = BackgroundServices::new();
        services.periodic(Duration::from_secs(3600), true, move || {
            let state = state.clone();
            async move {
                state.supervise_workers().await;
            }
        });
        // Synchronize on actual PTY echo, not a sleep that merely hopes to hit
        // the interval between the paste write and Enter.
        let pasted = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let screen = read().await;
                if screen.contains("SHUTDOWN-PASTE-FIXTURE") {
                    break screen;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            !pasted.contains("CONSUMED:"),
            "shutdown must begin before Enter"
        );
        services.shutdown().await;
        let consumed = read().await;
        assert_eq!(
            consumed.matches("CONSUMED:").count(),
            1,
            "exactly one Enter must reach the fixture: {consumed}"
        );
        assert_eq!(
            store.get_task(task.id).unwrap().dispatch_state,
            Some(TaskDispatchState::Delivered)
        );
        assert!(
            session.reader_running(),
            "API shutdown must not stop the terminal"
        );
        session.stop().unwrap();
        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn shutdown_finishes_admitted_work_without_admitting_another_pass() {
        let mut services = BackgroundServices::new();
        let (started, observed) = tokio::sync::oneshot::channel();
        let (finish, allowed) = tokio::sync::oneshot::channel();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let mut channels = Some((started, allowed));
        services.periodic(Duration::from_millis(1), true, move || {
            counted.fetch_add(1, Ordering::SeqCst);
            let (started, allowed) = channels.take().expect("no second pass during shutdown");
            async move {
                let _ = started.send(());
                let _ = allowed.await;
            }
        });
        observed.await.unwrap();
        services.stop_signal().send_replace(true);
        let shutdown = tokio::spawn(services.shutdown());
        tokio::task::yield_now().await;
        assert!(
            !shutdown.is_finished(),
            "in-flight work must not be dropped"
        );
        finish.send(()).unwrap();
        shutdown.await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn clarification_wakeup_coalesces_without_parallel_passes_or_shutdown_reentry() {
        let mut services = BackgroundServices::new();
        let wakeup = Arc::new(Notify::new());
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = entered.clone();
        let allowed = gate.clone();
        let counted = calls.clone();
        // A request arriving before the task starts must not be lost.
        wakeup.notify_one();
        services.periodic_with_wakeup(
            Cadence {
                period: Duration::from_secs(3600),
                min_gap: Duration::ZERO,
                immediate: false,
            },
            Some(wakeup.clone()),
            None,
            move |_| {
                let entered = entered.clone();
                let gate = gate.clone();
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    entered.notify_one();
                    gate.acquire().await.unwrap().forget();
                }
            },
        );
        tokio::time::timeout(Duration::from_secs(2), observed.notified())
            .await
            .unwrap();
        for _ in 0..100 {
            wakeup.notify_one();
        }
        assert_eq!(counted.load(Ordering::SeqCst), 1);
        allowed.add_permits(1);
        tokio::time::timeout(Duration::from_secs(2), observed.notified())
            .await
            .unwrap();
        assert_eq!(counted.load(Ordering::SeqCst), 2);
        services.stop_signal().send_replace(true);
        wakeup.notify_one();
        allowed.add_permits(1);
        services.shutdown().await;
        assert_eq!(counted.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn shutdown_cancels_idle_timers_and_bounds_a_stuck_pass() {
        let mut idle = BackgroundServices::new();
        idle.periodic(Duration::from_secs(3600), false, || async {
            panic!("not due");
        });
        idle.shutdown().await;
        let mut stuck = BackgroundServices::new();
        let (started, observed) = tokio::sync::oneshot::channel();
        let (dropped, released) = tokio::sync::oneshot::channel::<()>();
        let mut channels = Some((started, dropped));
        stuck.periodic(Duration::from_secs(3600), true, move || {
            let (started, dropped) = channels.take().unwrap();
            async move {
                let _retained = dropped;
                let _ = started.send(());
                std::future::pending::<()>().await;
            }
        });
        observed.await.unwrap();
        stuck.shutdown_with_budget(Duration::from_millis(1)).await;
        assert!(
            released.await.is_err(),
            "timed-out pass must be aborted and joined"
        );
    }
}
