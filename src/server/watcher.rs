use std::sync::Arc;
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::{mpsc, oneshot};

use crate::compiler::compile_dist;
use crate::server::state::{AppState, LogEntry};

pub fn spawn_watcher(
    state: Arc<AppState>,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> notify::Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<()>();
    let mut watcher: RecommendedWatcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                if !matches!(event.kind, EventKind::Access(_)) {
                    let _ = tx.send(());
                }
            }
        })?;

    watcher.watch(&state.dist_dir, RecursiveMode::Recursive)?;

    tokio::spawn(async move {
        let _keep_watcher_alive = watcher;
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                msg = rx.recv() => {
                    if msg.is_none() {
                        break;
                    }
                }
            }

            // Sliding 150ms debounce capped at 450ms total wait.
            let max_deadline = tokio::time::Instant::now() + Duration::from_millis(450);
            let mut debounce_deadline = tokio::time::Instant::now() + Duration::from_millis(150);
            loop {
                let next_wake = debounce_deadline.min(max_deadline);
                tokio::select! {
                    _ = &mut shutdown_rx => return,
                    _ = tokio::time::sleep_until(next_wake) => break,
                    msg = rx.recv() => {
                        match msg {
                            Some(()) => {
                                debounce_deadline =
                                    tokio::time::Instant::now() + Duration::from_millis(150);
                            }
                            None => return,
                        }
                    }
                }
            }

            let dist_dir = state.dist_dir.clone();
            let compile_res =
                tokio::task::spawn_blocking(move || compile_dist(&dist_dir)).await;
            match compile_res {
                Ok(Ok(new_bundle)) => {
                    {
                        let mut guard = state.bundle.write().await;
                        *guard = new_bundle;
                    }
                    state
                        .push_log(LogEntry::info(
                            "hot-reload: dist recompiled",
                            "",
                            Some("watcher"),
                        ))
                        .await;
                    state
                        .broadcast_json(&serde_json::json!({ "type": "reload" }))
                        .await;
                }
                Ok(Err(err)) => {
                    state
                        .push_log(LogEntry::error(
                            format!("hot-reload compile error: {err}"),
                            "",
                            Some("watcher"),
                        ))
                        .await;
                }
                Err(join_err) => {
                    state
                        .push_log(LogEntry::error(
                            format!("hot-reload task failed: {join_err}"),
                            "",
                            Some("watcher"),
                        ))
                        .await;
                }
            }
        }
    });

    Ok(())
}
