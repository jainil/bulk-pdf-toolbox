//! The bulk OCR job queue.
//!
//! State machine:
//! ```text
//!   Idle --start--> Running --pause--> Paused --resume--> Running
//!     ^                |  \                |
//!     +------stop------+   +-(drained)-> Idle
//! ```
//! Jobs: Queued -> Running <-> Paused -> Done | Skipped | Failed | Cancelled.
//! Transient failures are retried automatically up to `max_retries`.
//!
//! All mutable state lives in one `Mutex<Inner>`; locks are held only for
//! short synchronous sections (never across `.await`). UI updates are batched
//! and flushed every 150 ms so hundreds of files don't flood the webview.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::Notify;

use crate::groups;
use crate::model::{ErrorKind, Job, JobStatus, ToolSettings};
use crate::output::{OutputPlan, PlanError};
use crate::proc;
use crate::runtime::Runtime;
use crate::shared::Shared;
use crate::tool::{ExitOutcome, Grouping, Tool, WorkerExit};

const LOG_CAP: usize = 400;
const FLUSH_EVERY: Duration = Duration::from_millis(150);
const SAVE_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    Idle,
    Running,
    Paused,
}

#[derive(Debug, Clone, Copy)]
enum KillReason {
    /// Stop/quit: put the file back in the queue.
    Requeue,
    Cancel,
    Timeout,
}

struct Proc {
    pid: u32,
    /// Scheduler units held while the worker runs.
    units: u32,
    plan: OutputPlan,
    kill: Option<KillReason>,
    /// `job.active_ms` at the last sign of life from the worker.
    last_activity_ms: u64,
    suspended: bool,
    done: Option<(i32, String)>,
    /// `extra` of the worker's `done` event.
    done_extra: Option<Value>,
    /// Paths from the worker's `artifact` events.
    artifacts: Vec<PathBuf>,
    last_errors: VecDeque<String>,
}

struct Inner<T: Tool> {
    jobs: IndexMap<u64, Job>,
    logs: HashMap<u64, VecDeque<String>>,
    procs: HashMap<u64, Proc>,
    state: QueueState,
    settings: ToolSettings<T::Settings>,
    next_id: u64,
    fatal: Option<String>,
    changed: HashSet<u64>,
    removed: Vec<u64>,
    meta_changed: bool,
    finished_pending: bool,
    dirty: bool,
    /// Set on app exit: never launch another worker after this.
    shutting_down: bool,
}

#[derive(Serialize, Deserialize)]
struct Persisted<S> {
    version: u32,
    settings: S,
    jobs: Vec<Job>,
    next_id: u64,
    state: QueueState,
    /// Workers alive at save time and their partial outputs. If the app
    /// dies while they are SIGSTOPped their own watchdog can't run, so the
    /// next launch reaps them and deletes what they were writing.
    #[serde(default)]
    in_flight: Vec<InFlight>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum InFlight {
    /// Partial files and/or partial folders (a Split's parts).
    V2 { pid: u32, partials: Vec<PathBuf> },
    /// v0.1: `[pgid, partial pdf]`; an OCR `.txt` sidecar may sit next to it.
    V1(u32, PathBuf),
}

impl InFlight {
    fn clean_up(&self) {
        let remove = |p: &Path| {
            let r = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
            let _ = r;
        };
        match self {
            InFlight::V2 { pid, partials } => {
                proc::reap_stale_worker(*pid);
                partials.iter().for_each(|p| remove(p));
            }
            InFlight::V1(pid, partial) => {
                proc::reap_stale_worker(*pid);
                remove(partial);
                remove(&partial.with_extension("txt"));
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta<S> {
    pub state: QueueState,
    pub fatal: Option<String>,
    pub settings: S,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot<S> {
    #[serde(flatten)]
    pub meta: Meta<S>,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobsEvent {
    upserts: Vec<Job>,
    removed: Vec<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddResult {
    pub added: usize,
    pub duplicates: usize,
    pub ignored: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FinishedEvent {
    done: usize,
    failed: usize,
    skipped: usize,
}

/// Where engine events go. The app forwards them to the webview; tests
/// record them.
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: &str, payload: Value);
    /// Bounce the dock icon / flash the taskbar when the queue finishes.
    fn attention(&self) {}
}

pub struct Engine<T: Tool> {
    inner: Mutex<Inner<T>>,
    notify: Arc<Notify>,
    shared: Shared,
    sink: Box<dyn EventSink>,
    runtime: RwLock<Result<Runtime, String>>,
    state_file: PathBuf,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn push_capped(q: &mut VecDeque<String>, line: String, cap: usize) {
    if q.len() >= cap {
        q.pop_front();
    }
    q.push_back(line);
}

impl<T: Tool> Engine<T> {
    /// An engine with its own (unshared) resources; tests and tools that
    /// run alone.
    pub fn new(sink: impl EventSink, dir: PathBuf, runtime: Result<Runtime, String>) -> Arc<Self> {
        Self::with_shared(sink, dir, runtime, Shared::new())
    }

    pub fn with_shared(
        sink: impl EventSink,
        dir: PathBuf,
        runtime: Result<Runtime, String>,
        shared: Shared,
    ) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        // OCR's is still `ocr-queue.json`, so v0.1 queues survive the update.
        let state_file = dir.join(format!("{}-queue.json", T::ID));

        let mut inner = Inner {
            jobs: IndexMap::new(),
            logs: HashMap::new(),
            procs: HashMap::new(),
            state: QueueState::Idle,
            settings: T::default_settings(),
            next_id: 1,
            fatal: None,
            changed: HashSet::new(),
            removed: Vec::new(),
            meta_changed: true,
            finished_pending: false,
            dirty: false,
            shutting_down: false,
        };

        if let Some(p) = std::fs::read(&state_file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Persisted<Value>>(&b).ok())
        {
            for f in &p.in_flight {
                f.clean_up();
            }
            inner.settings = load_settings::<T>(p.settings);
            inner.next_id = p.next_id.max(1);
            let mut pending = false;
            for mut j in p.jobs {
                if j.status.is_active() {
                    // Interrupted by quit/crash: run it again from scratch.
                    j.reset_to_queued();
                    j.message = Some("Interrupted — will restart".into());
                }
                pending |= j.status == JobStatus::Queued;
                inner.next_id = inner.next_id.max(j.id + 1);
                inner.jobs.insert(j.id, j);
            }
            // Never auto-start on launch; offer Resume instead.
            if pending && p.state != QueueState::Idle {
                inner.state = QueueState::Paused;
            }
        }

        let notify = Arc::new(Notify::new());
        shared.scheduler.register(&notify);
        Arc::new(Engine {
            inner: Mutex::new(inner),
            notify,
            shared,
            sink: Box::new(sink),
            runtime: RwLock::new(runtime),
            state_file,
        })
    }

    /// This engine's key in shared ref-counts.
    fn holder(&self) -> usize {
        self as *const Self as usize
    }

    fn lock(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn runtime(&self) -> Result<Runtime, String> {
        self.runtime
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn spawn_loops(self: &Arc<Self>) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut last_tick = Instant::now();
            let mut last_save = Instant::now();
            loop {
                me.dispatch();
                tokio::select! {
                    _ = me.notify.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                }
                let now = Instant::now();
                if now - last_tick >= Duration::from_millis(900) {
                    me.tick(now - last_tick);
                    last_tick = now;
                }
                if now - last_save >= SAVE_EVERY {
                    me.save_if_dirty();
                    last_save = now;
                }
            }
        });
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(FLUSH_EVERY).await;
                me.flush();
            }
        });
    }

    // ------------------------------------------------------------ public API

    pub fn snapshot(&self) -> Snapshot<ToolSettings<T::Settings>> {
        let g = self.lock();
        Snapshot {
            meta: meta_of(&g),
            jobs: g.jobs.values().cloned().collect(),
        }
    }

    pub fn job_log(&self, id: u64) -> Vec<String> {
        self.lock()
            .logs
            .get(&id)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Process-group ids of in-flight workers.
    pub fn active_pids(&self) -> Vec<u32> {
        self.lock().procs.values().map(|p| p.pid).collect()
    }

    pub fn is_busy(&self) -> bool {
        !self.lock().procs.is_empty()
    }

    pub fn set_settings(&self, s: ToolSettings<T::Settings>) {
        let mut g = self.lock();
        g.settings = s.sanitized();
        // No meta echo: the UI already holds these values and an echo would
        // fight with in-progress typing (e.g. a briefly empty suffix field).
        g.dirty = true;
        drop(g);
        // Parallelism may have increased.
        self.notify.notify_one();
    }

    /// Scan files/folders (recursively) and enqueue every PDF not already queued.
    pub fn add_paths(&self, paths: Vec<PathBuf>) -> AddResult {
        // (file, base, added folder it came from)
        let mut found: Vec<(PathBuf, PathBuf, Option<PathBuf>)> = Vec::new();
        let mut ignored = 0;
        for p in paths {
            if p.is_dir() {
                let base = p
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| p.clone());
                for e in walkdir::WalkDir::new(&p)
                    .follow_links(true)
                    .into_iter()
                    .filter_entry(|e| {
                        e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')
                    })
                {
                    let Ok(e) = e else { continue };
                    if e.file_type().is_file() && T::accepts(e.path()) {
                        found.push((e.into_path(), base.clone(), Some(p.clone())));
                    }
                }
            } else if p.is_file() {
                if T::accepts(&p) {
                    let base = p.parent().map(Path::to_path_buf).unwrap_or_default();
                    found.push((p, base, None));
                } else {
                    ignored += 1;
                }
            }
        }

        // Validate outside the lock: this touches disk for every file.
        let candidates: Vec<(PathBuf, PathBuf, u64, Option<PathBuf>)> = found
            .into_iter()
            .filter_map(|(path, base, root)| {
                let path = dunce::canonicalize(&path).unwrap_or(path);
                let base = dunce::canonicalize(&base).unwrap_or(base);
                let root = root.map(|r| dunce::canonicalize(&r).unwrap_or(r));
                if !T::sniff(&path) {
                    ignored += 1;
                    return None;
                }
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                Some((path, base, size, root))
            })
            .collect();

        let mut g = self.lock();
        if let Some(rule) = T::grouping(&g.settings.tool) {
            let found = candidates
                .into_iter()
                .map(|(path, base, size, root)| groups::Found {
                    path,
                    base,
                    root,
                    size,
                })
                .collect();
            let (added, duplicates) = add_groups(&mut g, groups::make_groups(found, rule), rule);
            if added > 0 {
                g.dirty = true;
            }
            drop(g);
            self.notify.notify_one();
            return AddResult {
                added,
                duplicates,
                ignored,
            };
        }
        let mut existing: HashSet<PathBuf> = g.jobs.values().map(|j| j.input.clone()).collect();
        let (mut added, mut duplicates) = (0, 0);
        for (path, base, size, _) in candidates {
            if !existing.insert(path.clone()) {
                duplicates += 1;
                continue;
            }
            let id = g.next_id;
            g.next_id += 1;
            g.jobs.insert(id, Job::new(id, path, base, size));
            g.changed.insert(id);
            added += 1;
        }
        if added > 0 {
            g.dirty = true;
        }
        drop(g);
        self.notify.notify_one();
        AddResult {
            added,
            duplicates,
            ignored,
        }
    }

    /// Merge: reorder or drop files of a group (not while it runs). `inputs`
    /// must come from the group; an emptied group is removed.
    pub fn set_inputs(&self, id: u64, inputs: Vec<PathBuf>) -> Result<(), String> {
        let mut g = self.lock();
        let j = editable(&mut g, id)?;
        if let Some(p) = inputs.iter().find(|p| !j.inputs.contains(p)) {
            return Err(format!("{} isn't in this group", p.display()));
        }
        let mut seen = HashSet::new();
        let inputs: Vec<PathBuf> = inputs
            .into_iter()
            .filter(|p| seen.insert(p.clone()))
            .collect();
        set_group_files(&mut g, id, inputs);
        Ok(())
    }

    /// Merge: move files from one group to another (None: a new group).
    pub fn move_inputs(
        &self,
        from: u64,
        to: Option<u64>,
        paths: Vec<PathBuf>,
    ) -> Result<(), String> {
        let mut g = self.lock();
        let src = editable(&mut g, from)?;
        let moving: Vec<PathBuf> = src
            .inputs
            .iter()
            .filter(|p| paths.contains(p))
            .cloned()
            .collect();
        if moving.is_empty() {
            return Ok(());
        }
        let rest: Vec<PathBuf> = src
            .inputs
            .iter()
            .filter(|p| !paths.contains(p))
            .cloned()
            .collect();
        match to {
            Some(t) => {
                let dst = editable(&mut g, t)?;
                let mut files = dst.inputs.clone();
                files.extend(moving.into_iter().filter(|p| !dst.inputs.contains(p)));
                set_group_files(&mut g, t, files);
            }
            None => {
                let base = g.jobs[&from].base_dir.clone();
                let id = g.next_id;
                g.next_id += 1;
                let mut j = Job::new(id, moving[0].clone(), base, 0);
                j.name = Some(groups::SINGLE_NAME.into());
                g.jobs.insert(id, j);
                set_group_files(&mut g, id, moving);
            }
        }
        set_group_files(&mut g, from, rest);
        Ok(())
    }

    /// Merge: where a group's output goes (None: the default name).
    pub fn set_target(&self, id: u64, target: Option<PathBuf>) -> Result<(), String> {
        let mut g = self.lock();
        let j = editable(&mut g, id)?;
        j.target = target;
        g.changed.insert(id);
        g.dirty = true;
        Ok(())
    }

    pub fn start(&self) -> Result<(), String> {
        self.runtime()?;
        let mut g = self.lock();
        g.settings.validate_for_start()?;
        g.fatal = None;
        match g.state {
            QueueState::Running => {}
            QueueState::Paused => resume_locked(&mut g),
            QueueState::Idle => g.state = QueueState::Running,
        }
        g.meta_changed = true;
        g.dirty = true;
        drop(g);
        self.notify.notify_one();
        Ok(())
    }

    pub fn pause(&self) {
        let mut g = self.lock();
        if g.state != QueueState::Running {
            return;
        }
        g.state = QueueState::Paused;
        let ids: Vec<u64> = g.procs.keys().copied().collect();
        for id in ids {
            let p = g.procs.get_mut(&id).unwrap();
            if !p.suspended && proc::suspend(p.pid) {
                p.suspended = true;
                if let Some(j) = g.jobs.get_mut(&id) {
                    j.status = JobStatus::Paused;
                }
                g.changed.insert(id);
            }
        }
        self.shared.keep_awake.set(self.holder(), false);
        g.meta_changed = true;
        g.dirty = true;
    }

    /// Halt everything; in-flight files go back to the queue.
    pub fn stop(&self) {
        let mut g = self.lock();
        g.state = QueueState::Idle;
        for p in g.procs.values_mut() {
            p.kill = Some(KillReason::Requeue);
            proc::kill_tree(p.pid);
        }
        self.shared.keep_awake.set(self.holder(), false);
        g.meta_changed = true;
        g.dirty = true;
    }

    pub fn cancel(&self, ids: &[u64]) {
        let mut g = self.lock();
        for id in ids {
            if let Some(p) = g.procs.get_mut(id) {
                p.kill = Some(KillReason::Cancel);
                proc::kill_tree(p.pid);
            } else if let Some(j) = g.jobs.get_mut(id)
                && j.status == JobStatus::Queued
            {
                j.status = JobStatus::Cancelled;
                j.message = Some("Cancelled".into());
                g.changed.insert(*id);
            }
        }
        g.dirty = true;
    }

    /// Re-queue finished jobs (failed, cancelled, skipped, or done).
    pub fn retry(&self, ids: &[u64]) {
        let mut g = self.lock();
        for id in ids {
            if let Some(j) = g.jobs.get_mut(id)
                && j.status.is_finished()
            {
                j.reset_to_queued();
                j.attempts = 0;
                j.message = None;
                j.error_kind = None;
                j.clear_results();
                g.changed.insert(*id);
            }
        }
        g.dirty = true;
        drop(g);
        self.notify.notify_one();
    }

    pub fn retry_failed(&self) {
        let ids: Vec<u64> = self
            .lock()
            .jobs
            .values()
            .filter(|j| j.status == JobStatus::Failed)
            .map(|j| j.id)
            .collect();
        self.retry(&ids);
    }

    /// Remove jobs from the list. Active jobs are left alone (cancel first).
    pub fn remove(&self, ids: &[u64]) {
        let mut g = self.lock();
        for id in ids {
            if g.jobs.get(id).is_some_and(|j| !j.status.is_active()) {
                g.jobs.shift_remove(id);
                g.logs.remove(id);
                g.changed.remove(id);
                g.removed.push(*id);
            }
        }
        g.dirty = true;
    }

    pub fn remove_with_status(&self, statuses: &[JobStatus]) {
        let ids: Vec<u64> = self
            .lock()
            .jobs
            .values()
            .filter(|j| statuses.contains(&j.status))
            .map(|j| j.id)
            .collect();
        self.remove(&ids);
    }

    /// Move queued jobs to the front so they are processed next.
    pub fn prioritize(&self, ids: &[u64]) {
        let mut g = self.lock();
        let mut target = 0;
        for id in ids {
            if let Some(idx) = g.jobs.get_index_of(id)
                && g.jobs[idx].status == JobStatus::Queued
            {
                g.jobs.move_index(idx, target);
                target += 1;
            }
        }
        g.dirty = true;
        // Order changed: resend everything so the UI re-sorts.
        let all: Vec<u64> = g.jobs.keys().copied().collect();
        g.changed.extend(all);
    }

    /// Kill workers, requeue in-flight files and persist. Called on app exit.
    pub fn shutdown(&self) {
        let mut g = self.lock();
        g.shutting_down = true;
        let ids: Vec<u64> = g.procs.keys().copied().collect();
        for id in ids {
            let p = g.procs.remove(&id).unwrap();
            proc::kill_tree(p.pid);
            self.shared.scheduler.release(p.units);
            p.plan.discard();
            if let Some(j) = g.jobs.get_mut(&id) {
                j.reset_to_queued();
                j.attempts = j.attempts.saturating_sub(1);
            }
        }
        self.shared.keep_awake.set(self.holder(), false);
        let data = persist_json(&g);
        drop(g);
        self.write_state(data);
    }

    // ------------------------------------------------------------ scheduling

    fn dispatch(self: &Arc<Self>) {
        let rt = self.runtime();
        let mut g = self.lock();
        if g.state != QueueState::Running || g.shutting_down {
            return;
        }
        let rt = match rt {
            Ok(rt) => rt,
            Err(e) => {
                g.fatal = Some(e);
                g.state = QueueState::Paused;
                g.meta_changed = true;
                return;
            }
        };
        while (g.procs.len() as u32) < g.settings.run.parallel_files {
            let Some(id) = g
                .jobs
                .values()
                .find(|j| j.status == JobStatus::Queued)
                .map(|j| j.id)
            else {
                break;
            };
            let weight = T::cpu_weight(&g.settings.tool);
            let Some(units) = self.shared.scheduler.try_acquire(weight) else {
                // Other tools hold the CPU; we are woken when it frees up.
                break;
            };
            if !self.launch(&mut g, &rt, id, units) {
                self.shared.scheduler.release(units);
            }
            if g.state != QueueState::Running {
                break;
            }
        }
        if g.procs.is_empty()
            && g.state == QueueState::Running
            && !g.jobs.values().any(|j| j.status == JobStatus::Queued)
        {
            g.state = QueueState::Idle;
            g.meta_changed = true;
            g.finished_pending = true;
            g.dirty = true;
        }
        let awake = g.state == QueueState::Running && !g.procs.is_empty();
        self.shared.keep_awake.set(self.holder(), awake);
    }

    /// Start a worker for job `id`. Returns false if the job finished
    /// without one (missing input, output conflict...).
    fn launch(self: &Arc<Self>, g: &mut Inner<T>, rt: &Runtime, id: u64, units: u32) -> bool {
        let job = g.jobs[&id].clone();
        g.changed.insert(id);

        let finish = |g: &mut Inner<T>, status: JobStatus, kind: Option<ErrorKind>, msg: String| {
            let j = g.jobs.get_mut(&id).unwrap();
            j.status = status;
            j.error_kind = kind;
            j.message = Some(msg);
            j.finished_at = Some(now_ms());
            g.dirty = true;
            false
        };

        if let Some(gone) = job.sources().into_iter().find(|p| !p.is_file()) {
            let msg = if job.inputs.is_empty() {
                "Input file no longer exists".into()
            } else {
                format!(
                    "Source file no longer exists: {}",
                    gone.file_name().unwrap_or_default().to_string_lossy()
                )
            };
            return finish(g, JobStatus::Failed, Some(ErrorKind::MissingInput), msg);
        }
        let taken: HashSet<PathBuf> = g.procs.values().flat_map(|p| p.plan.reserved()).collect();
        let plan = match T::plan(&job, &g.settings, &taken) {
            Ok(p) => p,
            Err(PlanError::Exists(p)) => {
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                return finish(
                    g,
                    JobStatus::Skipped,
                    Some(ErrorKind::OutputExists),
                    format!("Output already exists: {name}"),
                );
            }
            Err(PlanError::Other(m)) => {
                return finish(g, JobStatus::Failed, Some(ErrorKind::OutputError), m);
            }
        };
        if let Err(e) = plan.prepare() {
            return finish(
                g,
                JobStatus::Failed,
                Some(ErrorKind::OutputError),
                format!("Cannot write output folder: {e}"),
            );
        }

        let mut spec = T::worker_spec(&job, &plan, &g.settings);
        spec["tool"] = Value::from(T::ID);
        let mut cmd = rt.command(&rt.python);
        cmd.arg(&rt.worker)
            .arg(spec.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        proc::configure(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                plan.discard();
                return finish(
                    g,
                    JobStatus::Failed,
                    Some(ErrorKind::Crashed),
                    format!("Could not start the {} worker: {e}", T::NAME),
                );
            }
        };
        proc::attach(&child);
        let pid = child.id().unwrap_or(0);

        let j = g.jobs.get_mut(&id).unwrap();
        j.reset_to_queued();
        j.status = JobStatus::Running;
        j.attempts += 1;
        j.started_at = Some(now_ms());
        j.stage = Some("Starting".into());
        j.message = None;
        j.error_kind = None;
        j.clear_results();
        let attempt = j.attempts;

        let log = g.logs.entry(id).or_default();
        push_capped(
            log,
            format!("── attempt {attempt}: {}", job.input.display()),
            LOG_CAP,
        );
        push_capped(
            log,
            format!("── output: {}", plan.output.display()),
            LOG_CAP,
        );

        g.dirty = true;
        g.procs.insert(
            id,
            Proc {
                pid,
                units,
                plan,
                kill: None,
                last_activity_ms: 0,
                suspended: false,
                done: None,
                done_extra: None,
                artifacts: Vec::new(),
                last_errors: VecDeque::new(),
            },
        );

        let me = self.clone();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let pid_for_release = child.id();
        tauri::async_runtime::spawn(async move {
            let out = {
                let me = me.clone();
                async move {
                    if let Some(s) = stdout {
                        read_lines(s, |l| me.on_stdout(id, l)).await;
                    }
                }
            };
            let err = {
                let me = me.clone();
                async move {
                    if let Some(s) = stderr {
                        read_lines(s, |l| me.on_stderr(id, l)).await;
                    }
                }
            };
            tokio::join!(out, err);
            let status = child.wait().await.ok();
            if let Some(pid) = pid_for_release {
                proc::release(pid);
            }
            me.on_exit(id, status);
            me.notify.notify_one();
        });
        true
    }

    // ------------------------------------------------------------ worker I/O

    fn on_stdout(&self, id: u64, line: String) {
        let mut g = self.lock();
        let g = &mut *g;
        let Some(p) = g.procs.get_mut(&id) else {
            return;
        };
        let Some(j) = g.jobs.get_mut(&id) else { return };
        p.last_activity_ms = j.active_ms;
        g.changed.insert(id);

        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            push_capped(g.logs.entry(id).or_default(), line, LOG_CAP);
            return;
        };
        match v["t"].as_str().unwrap_or("") {
            "stage" => {
                let desc = v["desc"].as_str().unwrap_or("Working").to_string();
                let total = v["total"].as_f64();
                if v["unit"].as_str() == Some("page")
                    && let Some(t) = total.filter(|t| *t >= 1.0)
                {
                    j.pages = Some(j.pages.unwrap_or(0).max(t as u32));
                }
                let (start, _) = T::stage_span(&desc);
                j.progress = j.progress.max(start);
                j.stage = Some(desc);
                j.stage_total = total.filter(|t| *t > 0.0);
                j.stage_current = 0.0;
            }
            "progress" => {
                let cur = v["current"].as_f64().unwrap_or(0.0);
                let total = v["total"].as_f64().filter(|t| *t > 0.0).or(j.stage_total);
                j.stage_current = cur;
                if let (Some(t), Some(desc)) = (total, j.stage.as_deref()) {
                    let (a, b) = T::stage_span(desc);
                    j.progress = j.progress.max(a + (b - a) * (cur / t).clamp(0.0, 1.0));
                }
            }
            "log" => {
                let level = v["level"].as_str().unwrap_or("INFO");
                let msg = v["msg"].as_str().unwrap_or("").to_string();
                if level == "WARNING" {
                    j.warnings += 1;
                }
                if matches!(level, "ERROR" | "CRITICAL") {
                    push_capped(&mut p.last_errors, msg.clone(), 5);
                }
                let log = g.logs.entry(id).or_default();
                for l in msg.lines() {
                    push_capped(log, format!("[{level}] {l}"), LOG_CAP);
                }
            }
            "artifact" => {
                if let Some(path) = v["path"].as_str() {
                    p.artifacts.push(PathBuf::from(path));
                }
            }
            "done" => {
                let code = v["code"].as_i64().unwrap_or(15) as i32;
                let msg = v["msg"].as_str().unwrap_or("").to_string();
                p.done = Some((code, msg));
                p.done_extra = v.get("extra").filter(|e| !e.is_null()).cloned();
            }
            _ => {}
        }
    }

    fn on_stderr(&self, id: u64, line: String) {
        if line.trim().is_empty() {
            return;
        }
        let mut g = self.lock();
        let g = &mut *g;
        if let (Some(p), Some(j)) = (g.procs.get_mut(&id), g.jobs.get(&id)) {
            p.last_activity_ms = j.active_ms;
            push_capped(&mut p.last_errors, line.clone(), 5);
        }
        push_capped(
            g.logs.entry(id).or_default(),
            format!("[stderr] {line}"),
            LOG_CAP,
        );
    }

    fn on_exit(&self, id: u64, status: Option<ExitStatus>) {
        let mut g = self.lock();
        let g = &mut *g;
        let Some(mut p) = g.procs.remove(&id) else {
            return;
        };
        self.shared.scheduler.release(p.units);
        g.changed.insert(id);
        g.dirty = true;
        let max_retries = g.settings.run.max_retries;
        let stall = g.settings.run.stall_timeout_min;
        let Some(j) = g.jobs.get_mut(&id) else {
            p.plan.discard();
            return;
        };
        j.finished_at = Some(now_ms());
        j.stage = None;

        // (retryable, kind, message)
        let failure: Option<(bool, ErrorKind, String)> = match p.kill {
            Some(KillReason::Requeue) => {
                p.plan.discard();
                j.reset_to_queued();
                j.attempts = j.attempts.saturating_sub(1);
                None
            }
            Some(KillReason::Cancel) => {
                p.plan.discard();
                j.status = JobStatus::Cancelled;
                j.message = Some("Cancelled".into());
                None
            }
            Some(KillReason::Timeout) => Some((
                true,
                ErrorKind::Timeout,
                format!("No progress for {stall} min — stopped"),
            )),
            None => {
                #[cfg(unix)]
                let signal = {
                    use std::os::unix::process::ExitStatusExt;
                    status.and_then(|s| s.signal())
                };
                #[cfg(not(unix))]
                let signal: Option<i32> = None;
                let (done_code, done_msg) = p.done.clone().unzip();
                let exit = WorkerExit {
                    code: done_code.or_else(|| status.and_then(|s| s.code())),
                    signal,
                    detail: done_msg
                        .filter(|m| !m.is_empty())
                        .or_else(|| p.last_errors.back().cloned()),
                    extra: p.done_extra.clone(),
                    artifacts: std::mem::take(&mut p.artifacts),
                };
                let mut outcome = T::map_exit(&exit, &p.plan);
                if matches!(outcome, ExitOutcome::Done { .. }) {
                    let taken: HashSet<PathBuf> =
                        g.procs.values().flat_map(|p| p.plan.reserved()).collect();
                    match T::finalize(j, &mut p.plan, &exit, &g.settings, &taken) {
                        Ok(()) => {}
                        Err(PlanError::Exists(path)) => {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            outcome = ExitOutcome::Skipped {
                                kind: ErrorKind::OutputExists,
                                message: format!("Output already exists: {name}"),
                                extra: exit.extra.clone(),
                            };
                        }
                        Err(PlanError::Other(e)) => {
                            outcome = ExitOutcome::Failed {
                                retryable: true,
                                kind: ErrorKind::OutputError,
                                message: e,
                            };
                        }
                    }
                }
                match outcome {
                    ExitOutcome::Done { message, extra } => match p.plan.commit(&j.input) {
                        Ok(note) => {
                            j.status = JobStatus::Done;
                            j.progress = 1.0;
                            j.output = Some(p.plan.output.clone());
                            if p.plan.partial_dir.is_some() {
                                j.outputs = p
                                    .plan
                                    .artifacts
                                    .iter()
                                    .map(|a| a.final_path.clone())
                                    .collect();
                            }
                            j.output_size = p.plan.output_size();
                            j.message = message.or(note);
                            j.extra = extra;
                            None
                        }
                        Err(e) => Some((true, ErrorKind::OutputError, e)),
                    },
                    ExitOutcome::Skipped {
                        kind,
                        message,
                        extra,
                    } => {
                        p.plan.discard();
                        j.extra = extra;
                        j.status = JobStatus::Skipped;
                        j.error_kind = Some(kind);
                        j.message = Some(message);
                        None
                    }
                    ExitOutcome::Failed {
                        retryable,
                        kind,
                        message,
                    } => Some((retryable, kind, message)),
                    ExitOutcome::Fatal { message } => {
                        // Every remaining file would fail the same way: stop and tell the user.
                        p.plan.discard();
                        j.reset_to_queued();
                        j.attempts = j.attempts.saturating_sub(1);
                        j.message = Some(message.clone());
                        if g.state == QueueState::Running {
                            g.state = QueueState::Paused;
                        }
                        g.fatal = Some(message);
                        g.meta_changed = true;
                        None
                    }
                }
            }
        };

        if let Some((retryable, kind, msg)) = failure {
            p.plan.discard();
            push_capped(
                g.logs.entry(id).or_default(),
                format!("[FAILED] {msg}"),
                LOG_CAP,
            );
            if retryable && j.attempts <= max_retries {
                let attempts = j.attempts;
                j.reset_to_queued();
                j.attempts = attempts;
                j.message = Some(format!("Retrying after: {msg}"));
            } else {
                j.status = JobStatus::Failed;
                j.error_kind = Some(kind);
                j.message = Some(msg);
            }
        }
    }

    // ------------------------------------------------------------ housekeeping

    fn tick(&self, dt: Duration) {
        let mut g = self.lock();
        let g = &mut *g;
        let dt_ms = dt.as_millis() as u64;
        let limit_ms = g.settings.run.stall_timeout_min as u64 * 60_000;
        for (id, p) in g.procs.iter_mut() {
            let Some(j) = g.jobs.get_mut(id) else {
                continue;
            };
            if p.suspended || j.status != JobStatus::Running || p.kill.is_some() {
                continue;
            }
            j.active_ms += dt_ms;
            g.changed.insert(*id);
            if limit_ms > 0 && j.active_ms.saturating_sub(p.last_activity_ms) > limit_ms {
                p.kill = Some(KillReason::Timeout);
                proc::kill_tree(p.pid);
            }
        }
    }

    fn flush(&self) {
        let mut g = self.lock();
        let upserts: Vec<Job> = g
            .changed
            .drain()
            .collect::<Vec<_>>()
            .iter()
            .filter_map(|id| g.jobs.get(id).cloned())
            .collect();
        let removed = std::mem::take(&mut g.removed);
        let meta = std::mem::take(&mut g.meta_changed).then(|| meta_of(&g));
        let finished = std::mem::take(&mut g.finished_pending).then(|| {
            let count = |s| g.jobs.values().filter(|j| j.status == s).count();
            FinishedEvent {
                done: count(JobStatus::Done),
                failed: count(JobStatus::Failed),
                skipped: count(JobStatus::Skipped),
            }
        });
        drop(g);

        if !upserts.is_empty() || !removed.is_empty() {
            self.sink.emit(
                &event::<T>("jobs"),
                json_of(&JobsEvent { upserts, removed }),
            );
        }
        if let Some(m) = meta {
            self.sink.emit(&event::<T>("meta"), json_of(&m));
        }
        if let Some(f) = finished {
            self.sink.emit(&event::<T>("finished"), json_of(&f));
            self.sink.attention();
        }
    }

    fn save_if_dirty(&self) {
        let mut g = self.lock();
        if !std::mem::take(&mut g.dirty) {
            return;
        }
        let data = persist_json(&g);
        drop(g);
        self.write_state(data);
    }

    fn write_state(&self, data: Vec<u8>) {
        let tmp = self.state_file.with_extension("json.tmp");
        if std::fs::write(&tmp, data).is_ok() {
            let _ = std::fs::rename(&tmp, &self.state_file);
        }
    }
}

/// The tool-independent face of an [`Engine`], so the app can keep every
/// tool's engine in one map and route commands by tool id.
/// A queued (or finished, not running) group for editing.
fn editable<T: Tool>(g: &mut Inner<T>, id: u64) -> Result<&mut Job, String> {
    let j = g.jobs.get_mut(&id).ok_or("No such group")?;
    if j.status.is_active() {
        return Err("Can't change a group while it is being merged".into());
    }
    Ok(j)
}

/// Replace a group's files (an empty group is removed), refreshing its
/// representative input and total size; a finished group is queued again.
fn set_group_files<T: Tool>(g: &mut Inner<T>, id: u64, files: Vec<PathBuf>) {
    if files.is_empty() {
        g.jobs.shift_remove(&id);
        g.logs.remove(&id);
        g.changed.remove(&id);
        g.removed.push(id);
        g.dirty = true;
        return;
    }
    let Some(j) = g.jobs.get_mut(&id) else { return };
    j.size_bytes = files
        .iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    j.input = files[0].clone();
    j.inputs = files;
    if j.status.is_finished() {
        j.reset_to_queued();
    }
    g.changed.insert(id);
    g.dirty = true;
}

/// Add Merge groups: in single-merge mode files join the open (queued)
/// group; in bulk mode each folder is a new group. Returns (files added,
/// duplicates).
fn add_groups<T: Tool>(
    g: &mut Inner<T>,
    new: Vec<groups::NewGroup>,
    rule: Grouping,
) -> (usize, usize) {
    let (mut added, mut duplicates) = (0, 0);
    for ng in new {
        let open = (!rule.per_folder)
            .then(|| {
                g.jobs
                    .values()
                    .rev()
                    .find(|j| j.status == JobStatus::Queued && !j.inputs.is_empty())
                    .map(|j| j.id)
            })
            .flatten();
        if let Some(id) = open {
            let mut files = g.jobs[&id].inputs.clone();
            for (p, _) in ng.files {
                if files.contains(&p) {
                    duplicates += 1;
                } else {
                    files.push(p);
                    added += 1;
                }
            }
            set_group_files(g, id, files);
            continue;
        }
        let files: Vec<PathBuf> = ng.files.iter().map(|(p, _)| p.clone()).collect();
        if g.jobs.values().any(|j| j.inputs == files) {
            duplicates += files.len();
            continue;
        }
        let id = g.next_id;
        g.next_id += 1;
        let mut j = Job::new(
            id,
            files[0].clone(),
            ng.base,
            ng.files.iter().map(|f| f.1).sum(),
        );
        j.inputs = files;
        j.name = Some(ng.name);
        j.group_dir = ng.group_dir;
        added += j.inputs.len();
        g.jobs.insert(id, j);
        g.changed.insert(id);
    }
    (added, duplicates)
}

pub trait QueueControl: Send + Sync {
    fn tool_id(&self) -> &'static str;
    fn start(&self) -> Result<(), String>;
    fn pause(&self);
    fn stop(&self);
    fn cancel(&self, ids: &[u64]);
    fn retry(&self, ids: &[u64]);
    fn retry_failed(&self);
    fn remove(&self, ids: &[u64]);
    fn prioritize(&self, ids: &[u64]);
    fn clear(&self, statuses: &[JobStatus]);
    /// [`Snapshot`] as JSON (its settings type differs per tool).
    fn snapshot(&self) -> Value;
    fn job_log(&self, id: u64) -> Vec<String>;
    fn add_paths(&self, paths: Vec<PathBuf>) -> AddResult;
    /// Merge groups; see [`Engine::set_inputs`].
    fn set_inputs(&self, id: u64, inputs: Vec<PathBuf>) -> Result<(), String>;
    fn move_inputs(&self, from: u64, to: Option<u64>, paths: Vec<PathBuf>) -> Result<(), String>;
    fn set_target(&self, id: u64, target: Option<PathBuf>) -> Result<(), String>;
    /// Replace the settings with the UI's JSON; missing keys take defaults.
    fn set_settings_json(&self, settings: Value) -> Result<(), String>;
    fn is_busy(&self) -> bool;
    fn shutdown(&self);
}

impl<T: Tool> QueueControl for Engine<T> {
    fn tool_id(&self) -> &'static str {
        T::ID
    }
    fn start(&self) -> Result<(), String> {
        Engine::start(self)
    }
    fn pause(&self) {
        Engine::pause(self)
    }
    fn stop(&self) {
        Engine::stop(self)
    }
    fn cancel(&self, ids: &[u64]) {
        Engine::cancel(self, ids)
    }
    fn retry(&self, ids: &[u64]) {
        Engine::retry(self, ids)
    }
    fn retry_failed(&self) {
        Engine::retry_failed(self)
    }
    fn remove(&self, ids: &[u64]) {
        Engine::remove(self, ids)
    }
    fn prioritize(&self, ids: &[u64]) {
        Engine::prioritize(self, ids)
    }
    fn clear(&self, statuses: &[JobStatus]) {
        Engine::remove_with_status(self, statuses)
    }
    fn snapshot(&self) -> Value {
        json_of(&Engine::snapshot(self))
    }
    fn job_log(&self, id: u64) -> Vec<String> {
        Engine::job_log(self, id)
    }
    fn add_paths(&self, paths: Vec<PathBuf>) -> AddResult {
        Engine::add_paths(self, paths)
    }
    fn set_inputs(&self, id: u64, inputs: Vec<PathBuf>) -> Result<(), String> {
        Engine::set_inputs(self, id, inputs)
    }
    fn move_inputs(&self, from: u64, to: Option<u64>, paths: Vec<PathBuf>) -> Result<(), String> {
        Engine::move_inputs(self, from, to, paths)
    }
    fn set_target(&self, id: u64, target: Option<PathBuf>) -> Result<(), String> {
        Engine::set_target(self, id, target)
    }
    fn set_settings_json(&self, settings: Value) -> Result<(), String> {
        let mut base = serde_json::to_value(T::default_settings()).unwrap_or_default();
        if let (Some(b), Value::Object(o)) = (base.as_object_mut(), settings) {
            b.extend(o);
        }
        let s = serde_json::from_value::<ToolSettings<T::Settings>>(base)
            .map_err(|e| format!("Invalid settings: {e}"))?;
        Engine::set_settings(self, s);
        Ok(())
    }
    fn is_busy(&self) -> bool {
        Engine::is_busy(self)
    }
    fn shutdown(&self) {
        Engine::shutdown(self)
    }
}

fn resume_locked<T: Tool>(g: &mut Inner<T>) {
    g.state = QueueState::Running;
    let ids: Vec<u64> = g.procs.keys().copied().collect();
    for id in ids {
        let p = g.procs.get_mut(&id).unwrap();
        if p.suspended {
            proc::resume(p.pid);
            p.suspended = false;
            if let Some(j) = g.jobs.get_mut(&id) {
                j.status = JobStatus::Running;
            }
            g.changed.insert(id);
        }
    }
}

fn meta_of<T: Tool>(g: &Inner<T>) -> Meta<ToolSettings<T::Settings>> {
    Meta {
        state: g.state,
        fatal: g.fatal.clone(),
        settings: g.settings.clone(),
    }
}

fn persist_json<T: Tool>(g: &Inner<T>) -> Vec<u8> {
    let p = Persisted {
        version: 1,
        settings: g.settings.clone(),
        jobs: g.jobs.values().cloned().collect(),
        next_id: g.next_id,
        state: g.state,
        in_flight: g
            .procs
            .values()
            .map(|p| InFlight::V2 {
                pid: p.pid,
                partials: p.plan.partials(),
            })
            .collect(),
    };
    serde_json::to_vec(&p).unwrap_or_default()
}

/// Settings from the UI or a state file: missing keys take the tool's
/// defaults (not the generic ones), then every part sanitizes itself.
pub fn load_settings<T: Tool>(v: Value) -> ToolSettings<T::Settings> {
    let mut base = serde_json::to_value(T::default_settings()).unwrap_or_default();
    if let (Some(b), Value::Object(o)) = (base.as_object_mut(), v) {
        b.extend(o);
    }
    serde_json::from_value::<ToolSettings<T::Settings>>(base)
        .unwrap_or_else(|_| T::default_settings())
        .sanitized()
}

async fn read_lines<R: AsyncRead + Unpin>(r: R, mut f: impl FnMut(String)) {
    let mut reader = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf).trim_end().to_string();
                f(line);
            }
        }
    }
}

/// `engine://{tool}/{name}`: each tool's events are namespaced.
pub fn event<T: Tool>(name: &str) -> String {
    format!("engine://{}/{name}", T::ID)
}

fn json_of<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A state file written by v0.1 (copied from a real install, paths
    /// anonymised): the new settings layout must read it and write back the
    /// same flat shape.
    const V1: &str = include_str!("../tests/fixtures/v1-ocr-queue.json");

    #[test]
    fn reads_and_round_trips_v1_state_file() {
        let raw: Value = serde_json::from_str(V1).unwrap();
        let p: Persisted<crate::model::Settings> = serde_json::from_str(V1).unwrap();
        assert_eq!(p.jobs.len(), 3);
        assert_eq!(p.settings.run.parallel_files, 4);
        assert_eq!(p.settings.tool.jobs_per_file, 4);
        assert_eq!(p.settings.output.suffix, "_ocr");
        assert_eq!(p.in_flight.len(), 1);

        // Settings: same flat keys and values, plus fields added since v0.1
        // with their defaults.
        let mut expected = raw["settings"].clone();
        expected["invalidateSignatures"] = json!(false);
        assert_eq!(serde_json::to_value(&p.settings).unwrap(), expected);

        // Whole file: everything v0.1 wrote survives a save.
        let back = serde_json::to_value(&p).unwrap();
        for key in ["version", "next_id", "state", "in_flight"] {
            assert_eq!(back[key], raw[key], "{key}");
        }
        for (a, b) in back["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .zip(raw["jobs"].as_array().unwrap())
        {
            for (k, v) in b.as_object().unwrap() {
                assert_eq!(&a[k], v, "job field {k}");
            }
        }
    }

    #[test]
    fn missing_settings_take_the_tools_defaults() {
        let s =
            load_settings::<crate::tools::ocr::Ocr>(json!({ "parallelFiles": 2, "suffix": "" }));
        assert_eq!(s.run.parallel_files, 2);
        assert_eq!(s.output.suffix, "_ocr");
        assert_eq!(s.tool.languages, vec!["eng".to_string()]);
        // Garbage falls back to defaults instead of losing the queue.
        let s = load_settings::<crate::tools::ocr::Ocr>(json!({ "parallelFiles": "many" }));
        assert_eq!(s.output.suffix, "_ocr");
    }

    #[test]
    fn queue_control_routes_to_the_engine() {
        struct Null;
        impl EventSink for Null {
            fn emit(&self, _: &str, _: Value) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let e: Arc<dyn QueueControl> = Engine::<crate::tools::ocr::Ocr>::new(
            Null,
            dir.path().to_path_buf(),
            Err("none".into()),
        );
        assert_eq!(e.tool_id(), "ocr");
        e.set_settings_json(json!({ "parallelFiles": 5, "suffix": "_x" }))
            .unwrap();
        let snap = e.snapshot();
        assert_eq!(snap["settings"]["parallelFiles"], 5);
        assert_eq!(snap["settings"]["suffix"], "_x");
        assert_eq!(snap["settings"]["mode"], "skip");
        assert!(
            e.set_settings_json(json!({ "parallelFiles": "x" }))
                .is_err()
        );
        assert_eq!(e.start(), Err("none".into()));
        assert!(!e.is_busy());
    }

    #[test]
    fn crash_leftovers_are_deleted_on_next_launch() {
        struct Null;
        impl EventSink for Null {
            fn emit(&self, _: &str, _: Value) {}
        }
        let state = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        let f = files.path();
        let v1 = f.join(".a_ocr.1.bpt-partial.pdf");
        let dir = f.join(".doc.2.bpt-partial");
        std::fs::write(&v1, b"x").unwrap();
        std::fs::write(v1.with_extension("txt"), b"x").unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("doc_1.pdf"), b"x").unwrap();
        // pid 0 never names one of our workers, so nothing is killed.
        let saved = json!({
            "version": 1, "settings": {}, "jobs": [], "next_id": 3, "state": "idle",
            "in_flight": [[0, v1], { "pid": 0, "partials": [dir] }],
        });
        std::fs::write(state.path().join("ocr-queue.json"), saved.to_string()).unwrap();
        let _e = Engine::<crate::tools::ocr::Ocr>::new(
            Null,
            state.path().to_path_buf(),
            Err("x".into()),
        );
        assert!(!v1.exists() && !v1.with_extension("txt").exists());
        assert!(!dir.exists());
    }
}
