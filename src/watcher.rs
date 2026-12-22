use crate::fs::{DirEntry, scan_dir};
use crate::git::{RepoInfo, compute_status, discover_repo, normalize_path};
use crate::wake::WakeSender;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DIR_DEBOUNCE: Duration = Duration::from_millis(30);
const GIT_DEBOUNCE: Duration = Duration::from_millis(80);

enum WorkerMsg {
    WatchDir(PathBuf),
    UnwatchDir(PathBuf),
    RefreshGit,
    RefreshAll,
    FsEvent(Event),
    Shutdown,
}

pub struct TakenEvents {
    pub dirs: HashMap<String, Vec<DirEntry>>,
    pub git_status: Option<HashMap<String, &'static str>>,
    pub git_version: u64,
}

#[derive(Default)]
pub struct PendingEvents {
    pub dirs: HashMap<String, Vec<DirEntry>>,
    pub git_status: Option<HashMap<String, &'static str>>,
    pub git_version: u64,
    pub last_sent_git_version: u64,
}

pub struct TreeInstance {
    tx: Sender<WorkerMsg>,
    pending: Arc<Mutex<PendingEvents>>,
    worker: Option<JoinHandle<()>>,
}

impl TreeInstance {
    pub fn open(root_path: PathBuf) -> std::io::Result<(Self, Option<i32>)> {
        let (wake, wake_fd) = WakeSender::new()?;
        let pending = Arc::new(Mutex::new(PendingEvents::default()));
        let (tx, rx) = mpsc::channel::<WorkerMsg>();

        let repo_info = discover_repo(&root_path);
        let worker_tx = tx.clone();
        let worker_pending = Arc::clone(&pending);

        let worker = thread::Builder::new()
            .name("blink-tree-watcher".into())
            .spawn(move || {
                run_worker(root_path, repo_info, rx, worker_tx, worker_pending, wake);
            })?;

        Ok((
            Self {
                tx,
                pending,
                worker: Some(worker),
            },
            wake_fd,
        ))
    }

    pub fn watch_dir(&self, dir_path: PathBuf) -> Vec<DirEntry> {
        let entries = scan_dir(&dir_path);
        let _ = self.tx.send(WorkerMsg::WatchDir(dir_path));
        entries
    }

    pub fn unwatch_dir(&self, dir_path: PathBuf) {
        let _ = self.tx.send(WorkerMsg::UnwatchDir(dir_path));
    }

    pub fn refresh_git(&self) {
        let _ = self.tx.send(WorkerMsg::RefreshGit);
    }

    pub fn refresh_all(&self) {
        let _ = self.tx.send(WorkerMsg::RefreshAll);
    }

    pub fn take_events(&self) -> TakenEvents {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dirs = std::mem::take(&mut pending.dirs);
        let git_status = if pending.git_version != pending.last_sent_git_version {
            pending.last_sent_git_version = pending.git_version;
            pending.git_status.clone()
        } else {
            None
        };
        TakenEvents {
            dirs,
            git_status,
            git_version: pending.git_version,
        }
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(WorkerMsg::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for TreeInstance {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(
    tree_root: PathBuf,
    repo_info: Option<RepoInfo>,
    rx: mpsc::Receiver<WorkerMsg>,
    tx: Sender<WorkerMsg>,
    pending: Arc<Mutex<PendingEvents>>,
    wake: WakeSender,
) {
    let event_tx = tx.clone();
    let mut watcher: Option<RecommendedWatcher> = notify::recommended_watcher(move |res| {
        if let Ok(event) = res {
            let _ = event_tx.send(WorkerMsg::FsEvent(event));
        }
    })
    .ok();

    let mut watched_dirs: HashSet<PathBuf> = HashSet::new();

    // Watch .git metadata for staging/commit/branch changes
    if let (Some(w), Some(info)) = (&mut watcher, &repo_info) {
        let _ = w.watch(&info.git_dir, RecursiveMode::NonRecursive);
        let refs_dir = info.git_dir.join("refs");
        if refs_dir.exists() {
            let _ = w.watch(&refs_dir, RecursiveMode::Recursive);
        }
    }

    let mut dirty_dirs: HashSet<PathBuf> = HashSet::new();
    let mut dir_deadline: Option<Instant> = None;

    // Trigger an initial git status computation immediately
    let mut git_deadline: Option<Instant> = repo_info.as_ref().map(|_| Instant::now());

    loop {
        let now = Instant::now();

        // Flush dirty directories if deadline reached
        if let Some(deadline) = dir_deadline
            && now >= deadline
        {
            dir_deadline = None;
            if !dirty_dirs.is_empty() {
                let mut scanned = HashMap::with_capacity(dirty_dirs.len());
                for dir in dirty_dirs.drain() {
                    if watched_dirs.contains(&dir) {
                        let entries = scan_dir(&dir);
                        scanned.insert(normalize_path(&dir), entries);
                    }
                }
                if !scanned.is_empty() {
                    let mut guard = pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.dirs.extend(scanned);
                    drop(guard);
                    wake.wake();
                }
            }
        }

        // Flush git status if deadline reached
        if let Some(deadline) = git_deadline
            && now >= deadline
        {
            git_deadline = None;
            if let Some(info) = &repo_info
                && let Some(status) = compute_status(info, &tree_root)
            {
                let mut guard = pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.git_status = Some(status);
                guard.git_version += 1;
                drop(guard);
                wake.wake();
            }
        }

        let next_deadline = match (dir_deadline, git_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };

        let msg = match next_deadline {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                match rx.recv_timeout(wait) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => break,
            },
        };

        match msg {
            WorkerMsg::Shutdown => break,
            WorkerMsg::WatchDir(dir) => {
                if watched_dirs.insert(dir.clone())
                    && let Some(w) = &mut watcher
                {
                    let _ = w.watch(&dir, RecursiveMode::NonRecursive);
                }
            }
            WorkerMsg::UnwatchDir(dir) => {
                if watched_dirs.remove(&dir)
                    && let Some(w) = &mut watcher
                {
                    let _ = w.unwatch(&dir);
                }
                dirty_dirs.remove(&dir);
            }
            WorkerMsg::RefreshGit => {
                if repo_info.is_some() {
                    git_deadline = Some(Instant::now() + GIT_DEBOUNCE);
                }
            }
            WorkerMsg::RefreshAll => {
                for dir in &watched_dirs {
                    dirty_dirs.insert(dir.clone());
                }
                if !dirty_dirs.is_empty() {
                    dir_deadline = Some(Instant::now());
                }
                if repo_info.is_some() {
                    git_deadline = Some(Instant::now());
                }
            }
            WorkerMsg::FsEvent(event) => {
                handle_fs_event(
                    event,
                    &watched_dirs,
                    repo_info.as_ref(),
                    &mut dirty_dirs,
                    &mut dir_deadline,
                    &mut git_deadline,
                );
            }
        }
    }
}

fn handle_fs_event(
    event: Event,
    watched_dirs: &HashSet<PathBuf>,
    repo_info: Option<&RepoInfo>,
    dirty_dirs: &mut HashSet<PathBuf>,
    dir_deadline: &mut Option<Instant>,
    git_deadline: &mut Option<Instant>,
) {
    // Ignore pure access/metadata-only noise
    if matches!(event.kind, notify::EventKind::Access(_)) {
        return;
    }

    let now = Instant::now();
    for path in event.paths {
        // Check if event is inside .git
        if let Some(info) = repo_info
            && path.starts_with(&info.git_dir)
        {
            // Ignore temporary lock files created during git operations
            if path.extension().and_then(|e| e.to_str()) == Some("lock") {
                continue;
            }
            *git_deadline = Some(now + GIT_DEBOUNCE);
            continue;
        }

        // Mark affected watched directory as dirty
        let mut matched_dir = false;
        if watched_dirs.contains(&path) {
            dirty_dirs.insert(path.clone());
            matched_dir = true;
        }
        if let Some(parent) = path.parent()
            && watched_dirs.contains(parent)
        {
            dirty_dirs.insert(parent.to_path_buf());
            matched_dir = true;
        }
        if matched_dir {
            *dir_deadline = Some(now + DIR_DEBOUNCE);
        }

        // If inside the git workdir, schedule a git status refresh
        if let Some(info) = repo_info
            && is_under_dir(&path, &info.workdir)
        {
            *git_deadline = Some(now + GIT_DEBOUNCE);
        }
    }
}

fn is_under_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
}
