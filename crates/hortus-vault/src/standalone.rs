use crate::note::resolve_standalone_path;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(150);
const MAX_DELAY: Duration = Duration::from_millis(350);

enum Message {
    File(Event),
    Stop,
}

struct Signal {
    canonical_path: PathBuf,
    changed: bool,
    closed: bool,
}

type Notification = (Mutex<Signal>, Condvar);

pub struct StandaloneFileWatcher {
    notification: Arc<Notification>,
    events: mpsc::Sender<Message>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl StandaloneFileWatcher {
    pub fn open(path: &Path) -> io::Result<Self> {
        let target = resolve_standalone_path(path)?;
        let display_parent = target.display_path.parent().unwrap().canonicalize()?;
        let display_entry = display_parent.join(target.display_path.file_name().unwrap());
        let (events, receiver) = mpsc::channel();
        let sender = events.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if let Ok(event) = event
                && (event.need_rescan() || !matches!(event.kind, EventKind::Access(_)))
            {
                let _ = sender.send(Message::File(event));
            }
        })
        .map_err(io::Error::other)?;
        watcher
            .watch(&display_parent, RecursiveMode::NonRecursive)
            .map_err(io::Error::other)?;
        if target.parent_dir != display_parent {
            watcher
                .watch(&target.parent_dir, RecursiveMode::NonRecursive)
                .map_err(io::Error::other)?;
        }
        let notification = Arc::new((
            Mutex::new(Signal {
                canonical_path: target.canonical_path.clone(),
                changed: false,
                closed: false,
            }),
            Condvar::new(),
        ));
        let worker_notification = notification.clone();
        let worker = thread::Builder::new()
            .name("hortus-standalone".into())
            .spawn(move || {
                run(
                    watcher,
                    receiver,
                    worker_notification,
                    display_entry,
                    target.canonical_path,
                );
            })?;
        Ok(Self {
            notification,
            events,
            worker: Mutex::new(Some(worker)),
        })
    }

    pub fn canonical_path(&self) -> PathBuf {
        lock(&self.notification.0).canonical_path.clone()
    }

    pub fn wait_for_change(&self) -> bool {
        let (state_lock, ready) = &*self.notification;
        let mut signal = ready
            .wait_while(lock(state_lock), |signal| !signal.closed && !signal.changed)
            .unwrap_or_else(|error| error.into_inner());
        !signal.closed && std::mem::take(&mut signal.changed)
    }

    pub fn close(&self) {
        let (state_lock, ready) = &*self.notification;
        lock(state_lock).closed = true;
        ready.notify_all();
        let _ = self.events.send(Message::Stop);
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

impl Drop for StandaloneFileWatcher {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(
    mut watcher: notify::RecommendedWatcher,
    events: mpsc::Receiver<Message>,
    notification: Arc<Notification>,
    display_entry: PathBuf,
    mut target: PathBuf,
) {
    let display_parent = display_entry.parent().unwrap();
    let (state_lock, ready) = &*notification;
    let mut pending: Option<(Instant, Instant)> = None;
    while !lock(state_lock).closed {
        let message = match pending {
            Some((first, last)) => {
                let deadline = (last + QUIET).min(first + MAX_DELAY);
                if Instant::now() >= deadline {
                    // 换靶后继续监听新目标。悬空期间保留旧监听，等待链接或文件恢复。
                    if let Ok(current) = resolve_standalone_path(&display_entry)
                        && current.canonical_path != target
                    {
                        let old_parent = target.parent().unwrap();
                        if current.parent_dir == old_parent
                            || current.parent_dir == display_parent
                            || watcher
                                .watch(&current.parent_dir, RecursiveMode::NonRecursive)
                                .is_ok()
                        {
                            if old_parent != display_parent && old_parent != current.parent_dir {
                                let _ = watcher.unwatch(old_parent);
                            }
                            target = current.canonical_path;
                        }
                    }
                    let mut signal = lock(state_lock);
                    signal.canonical_path.clone_from(&target);
                    signal.changed = true;
                    ready.notify_one();
                    pending = None;
                    continue;
                }
                match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match events.recv() {
                Ok(message) => message,
                Err(_) => break,
            },
        };
        match message {
            Message::File(event)
                if event.need_rescan()
                    || event
                        .paths
                        .iter()
                        .any(|path| path == &target || path == &display_entry) =>
            {
                let now = Instant::now();
                pending = Some((pending.map_or(now, |(first, _)| first), now));
            }
            Message::File(_) => {}
            Message::Stop => break,
        }
    }
    lock(state_lock).closed = true;
    ready.notify_all();
}
