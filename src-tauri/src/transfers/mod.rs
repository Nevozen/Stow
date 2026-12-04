mod engine;
pub mod files;
mod history;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(test)]
mod tests;
mod throttle;

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use tokio::sync::{Notify, watch};

use crate::{
    fault::{Fault, Result},
    library::{Library, Settings},
};

use engine::{Checkpoint, Flow, HttpEngine, Meter, Outcome, Partial, Request, Saver, Signal};
pub(crate) use engine::{Opened, Progress, Session};
pub(crate) use history::End;
#[cfg(test)]
pub use history::Source;
use history::Work;
pub use history::{Enqueued, Intent, Job, JobState, Preview, Priority, RetryInfo};
use throttle::Throttle;

struct Running {
    signal: watch::Sender<Signal>,
    meter: Arc<Mutex<Meter>>,
    rename: engine::Rename,
}

impl Running {
    fn inspect(&self) -> (Progress, u64) {
        self.meter
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .inspect()
    }

    fn retry(&self) -> Option<RetryInfo> {
        let retry = self
            .meter
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retrying()?;
        let wait = retry
            .at
            .saturating_duration_since(std::time::Instant::now());
        Some(RetryInfo {
            attempt: retry.attempt,
            limit: retry.limit,
            in_seconds: wait.as_millis().div_ceil(1000) as u64,
        })
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Work>,
    running: HashMap<String, Running>,
    paused: HashMap<String, Work>,
    /// Failed or interrupted jobs whose partial stays in memory because their
    /// address may not be stored. They can resume until Stow quits.
    stalled: HashMap<String, Work>,
    closing: bool,
    failure: Option<Fault>,
}

/// An opened browser takeover ready to adopt: the validated request URL, its
/// download directory, and the live response plus partial output.
pub(crate) struct Takeover {
    directory: PathBuf,
    url: String,
    opened: Opened,
}

pub struct Transfers {
    library: Arc<Library>,
    engine: Result<HttpEngine>,
    default_directory: Option<PathBuf>,
    queue: Mutex<Queue>,
    throttle: Arc<Throttle>,
    idle: Notify,
}

impl Transfers {
    pub fn open(library: Arc<Library>, default_directory: Option<PathBuf>) -> Result<Arc<Self>> {
        Self::start(library, default_directory, HttpEngine::new())
    }

    #[cfg(test)]
    pub(crate) fn open_with_engine(
        library: Arc<Library>,
        default_directory: Option<PathBuf>,
        engine: Result<HttpEngine>,
    ) -> Result<Arc<Self>> {
        Self::start(library, default_directory, engine)
    }

    fn start(
        library: Arc<Library>,
        default_directory: Option<PathBuf>,
        engine: Result<HttpEngine>,
    ) -> Result<Arc<Self>> {
        library.reconcile_jobs()?;
        for (id, directory) in library.stale_resumes()? {
            if let Some(checkpoint) = library.load_resume(&id)? {
                files::discard_part(&directory, &checkpoint.part);
            }
            library.delete_resume(&id)?;
        }
        let speed_limit = library.settings()?.speed_limit;
        Ok(Arc::new(Self {
            library,
            default_directory,
            engine,
            queue: Mutex::new(Queue::default()),
            throttle: Arc::new(Throttle::new(speed_limit)),
            idle: Notify::new(),
        }))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Queue>> {
        self.queue.lock().map_err(|_| Fault::ENGINE)
    }

    pub fn default_directory(&self) -> Option<&std::path::Path> {
        self.default_directory.as_deref()
    }

    /// A folder chosen for these downloads, or the download folder.
    fn save_root(&self, chosen: Option<&Path>) -> Result<PathBuf> {
        chosen.map_or_else(|| self.download_root(), files::directory)
    }

    pub fn download_root(&self) -> Result<PathBuf> {
        let settings = self.library.settings()?;
        if let Some(directory) = settings.download_directory {
            let directory = PathBuf::from(directory);
            files::verify_directory(&directory)?;
            Ok(directory)
        } else {
            files::directory(self.default_directory().ok_or(Fault::STORAGE)?)
        }
    }

    pub fn preview(&self, batch: &str, selected: Option<Vec<String>>) -> Result<Preview> {
        self.library.preview(batch, selected)
    }

    pub fn enqueue(
        self: &Arc<Self>,
        batch: Option<&str>,
        ids: &[String],
        intent: Intent,
        priority: Priority,
    ) -> Result<Enqueued> {
        self.enqueue_to(batch, ids, intent, priority, None)
    }

    /// Queue downloads into `directory`, or the download folder when unset.
    pub fn enqueue_to(
        self: &Arc<Self>,
        batch: Option<&str>,
        ids: &[String],
        intent: Intent,
        priority: Priority,
        directory: Option<&Path>,
    ) -> Result<Enqueued> {
        self.engine.as_ref().map_err(|error| *error)?;
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let settings = self.library.settings()?;
        let root = self.save_root(directory)?;
        let mut work =
            self.library
                .enqueue(batch, ids, intent, &root, priority, settings.connections)?;
        for work in &mut work {
            // A new attempt replaces any kept partial of an older one.
            self.discard_item_resumes(&mut queue, &work.item_id, &work.id)?;
            if settings.remember_sessions
                && let Some((url, session)) = self.stored_session(&work.item_id)?
            {
                work.session_url = Some(url);
                work.session = Some(session);
            }
        }
        let started = work.len();
        let job_id = (started == 1).then(|| work[0].id.clone());
        queue.pending.extend(work);
        self.pump(&mut queue, settings.concurrency)?;
        Ok(Enqueued {
            started,
            skipped: ids.len() - started,
            job_id,
        })
    }

    fn stored_session(&self, item: &str) -> Result<Option<(String, Arc<Session>)>> {
        let Some(stored) = self.library.load_item_session(item)? else {
            return Ok(None);
        };
        let cookie_host = url::Url::parse(&stored.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned));
        let session = Arc::new(Session {
            cookie_host,
            cookie: stored.cookie,
            user_agent: stored.user_agent,
            referer: stored.referer,
        });
        Ok(Some((stored.url, session)))
    }

    /// Delete the kept partials of an item's other attempts.
    fn discard_item_resumes(&self, queue: &mut Queue, item: &str, keep: &str) -> Result<()> {
        queue
            .stalled
            .retain(|id, work| id == keep || work.item_id != item);
        for (id, directory) in self.library.item_resumes(item)? {
            if id != keep {
                self.discard_resume(&id, &directory)?;
            }
        }
        Ok(())
    }

    fn discard_resume(&self, id: &str, directory: &std::path::Path) -> Result<()> {
        if let Some(checkpoint) = self.library.load_resume(id)? {
            files::discard_part(directory, &checkpoint.part);
        }
        self.library.delete_resume(id)
    }

    fn saver(&self, work: &Work) -> Option<Saver> {
        if !work.persist {
            return None;
        }
        let library = Arc::clone(&self.library);
        let id = work.id.clone();
        Some(Arc::new(move |checkpoint: &Checkpoint| {
            let _ = library.save_resume(&id, checkpoint);
        }))
    }

    /// Requeue a failed or interrupted job from its kept partial.
    fn revive(&self, queue: &mut Queue, job: &Job) -> Result<()> {
        if !matches!(job.state, JobState::Failed | JobState::Interrupted)
            || !self.library.is_latest_attempt(&job.id)?
        {
            return Err(Fault::JOB_STATE);
        }
        let work = match queue.stalled.remove(&job.id) {
            Some(work) => work,
            None => {
                let checkpoint = self.library.load_resume(&job.id)?.ok_or(Fault::JOB_STATE)?;
                let partial = match Partial::restore(&job.directory, &checkpoint) {
                    Ok(partial) => partial,
                    Err(error) => {
                        self.discard_resume(&job.id, &job.directory)?;
                        return Err(error);
                    }
                };
                self.resumed_work(job, checkpoint.url, partial)?
            }
        };
        let progress = work
            .partial
            .as_ref()
            .map_or_else(|| job.progress(), Partial::progress);
        if let Err(error) = self.change(&job.id, job.state, JobState::Queued, progress, None) {
            queue.stalled.insert(job.id.clone(), work);
            return Err(error);
        }
        queue.pending.push_back(work);
        Ok(())
    }

    fn resumed_work(&self, job: &Job, file_url: String, partial: Partial) -> Result<Work> {
        let settings = self.library.settings()?;
        let item_id = job.item_id.clone().unwrap_or_default();
        let url = match job.item_id.as_deref() {
            Some(item) => self.library.item_url(item).ok(),
            None => None,
        }
        .unwrap_or(file_url);
        let session = match job.item_id.as_deref() {
            Some(item) if settings.remember_sessions => {
                self.stored_session(item)?.map(|(_, session)| session)
            }
            _ => None,
        };
        let rename = engine::Rename::default();
        *rename.lock().unwrap_or_else(|error| error.into_inner()) = job.requested_name.clone();
        Ok(Work {
            id: job.id.clone(),
            item_id,
            url,
            directory: job.directory.clone(),
            partial: Some(partial),
            session,
            priority: job.priority,
            connections: settings.connections,
            session_url: None,
            rename,
            persist: true,
        })
    }

    /// Validate a browser takeover URL by opening it with the companion's
    /// session headers. Content checks still run, so a web page or error
    /// response makes the caller fall back to tracking the browser download.
    pub(crate) async fn open_takeover(
        &self,
        url: &url::Url,
        session: &Session,
        directory: Option<&Path>,
    ) -> Result<Takeover> {
        let engine = self.engine.as_ref().map_err(|error| *error)?;
        let root = self.save_root(directory)?;
        let (_sender, mut signal) = watch::channel(Signal::Run);
        let opened = match engine
            .capture(url.clone(), &root, session, &mut signal)
            .await
        {
            Ok(opened) => opened,
            Err(Flow::Error(fault)) => return Err(fault),
            Err(Flow::Stop(_)) => return Err(Fault::ENGINE),
        };
        Ok(Takeover {
            directory: root,
            url: url.to_string(),
            opened,
        })
    }

    /// Adopt an opened browser takeover as a real download that starts
    /// immediately, bypassing the concurrency limit: the user already
    /// confirmed this exact file while the browser holds its copy.
    #[allow(clippy::too_many_arguments)]
    pub fn adopt(
        self: &Arc<Self>,
        id: &str,
        item_id: &str,
        host: &str,
        session: Arc<Session>,
        takeover: Takeover,
        name: Option<String>,
        priority: Priority,
    ) -> Result<()> {
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let engine = self.engine.as_ref().map_err(|error| *error)?.clone();
        let settings = self.library.settings()?;
        let name = name
            .as_deref()
            .map(files::safe_filename)
            .filter(|name| !name.is_empty());
        let initial = takeover.opened.partial.progress();
        self.library.begin_takeover_job(
            id,
            item_id,
            host,
            &takeover.directory,
            initial,
            priority,
            name.as_deref(),
        )?;
        if settings.remember_sessions {
            self.library.save_item_session(
                item_id,
                &takeover.url,
                &crate::sessions::SessionValues {
                    cookie: session
                        .cookie
                        .as_ref()
                        .and_then(|value| value.to_str().ok().map(str::to_owned)),
                    user_agent: session
                        .user_agent
                        .as_ref()
                        .and_then(|value| value.to_str().ok().map(str::to_owned)),
                    referer: session
                        .referer
                        .as_ref()
                        .and_then(|value| value.to_str().ok().map(str::to_owned)),
                },
            )?;
        }
        let rename = engine::Rename::default();
        *rename.lock().unwrap_or_else(|error| error.into_inner()) = name.clone();
        let (signal, listen) = watch::channel(Signal::Run);
        let meter = Arc::new(Mutex::new(Meter::new(initial)));
        queue.running.insert(
            id.to_owned(),
            Running {
                signal,
                meter: Arc::clone(&meter),
                rename: rename.clone(),
            },
        );
        let throttle = Arc::clone(&self.throttle);
        let transfers = Arc::clone(self);
        let work = Work {
            id: id.to_owned(),
            item_id: item_id.to_owned(),
            url: takeover.url.clone(),
            directory: takeover.directory,
            partial: None,
            session: Some(Arc::clone(&session)),
            priority,
            connections: settings.connections,
            session_url: None,
            rename: rename.clone(),
            persist: settings.remember_sessions,
        };
        let request = Request {
            url: takeover.url,
            session_url: None,
            session: Some(session),
            connections: settings.connections,
            rename,
            saver: self.saver(&work),
        };
        tauri::async_runtime::spawn(async move {
            let outcome = engine
                .follow(takeover.opened, &request, &meter, &throttle, listen)
                .await;
            transfers.finish(work, settle(outcome).await);
        });
        Ok(())
    }

    /// Fetch one job row (no live overlay) for file operations.
    pub fn job(&self, id: &str) -> Result<Job> {
        self.library.job(id)
    }

    pub fn jobs(&self) -> Result<Vec<Job>> {
        let mut jobs = {
            let queue = self.lock()?;
            if let Some(fault) = queue.failure {
                return Err(fault);
            }
            let mut jobs = self.library.jobs()?;
            let resumes = self.library.resume_ids()?;
            for job in &mut jobs {
                if matches!(job.state, JobState::Failed | JobState::Interrupted)
                    && (queue.stalled.contains_key(&job.id) || resumes.contains(&job.id))
                {
                    job.can_resume = true;
                    job.resumable = true;
                }
                if let Some(running) = queue.running.get(&job.id) {
                    job.retry = running.retry();
                    let (progress, speed) = running.inspect();
                    job.downloaded_bytes = progress.downloaded;
                    job.total_bytes = progress.total;
                    job.resumable = progress.resumable;
                    let signal = *running.signal.borrow();
                    job.can_pause = signal == Signal::Run;
                    job.stopping = match signal {
                        Signal::Run => None,
                        Signal::Pause => Some(history::Stopping::Pausing),
                        Signal::Cancel | Signal::Interrupt => Some(history::Stopping::Canceling),
                    };
                    job.speed_bytes = Some(speed);
                } else if queue.pending.iter().any(|work| work.id == job.id) {
                    job.can_pause = true;
                } else if let Some(work) = queue.paused.get(&job.id) {
                    job.resumable = work.partial.is_some();
                    job.can_resume = true;
                }
            }
            jobs
        };
        // Polled twice a second: resolve each download directory once per
        // call instead of once per completed file.
        let mut directories: HashMap<PathBuf, bool> = HashMap::new();
        for job in jobs
            .iter_mut()
            .filter(|job| job.state == JobState::Completed)
        {
            let directory_ok = *directories
                .entry(job.directory.clone())
                .or_insert_with(|| files::verify_directory(&job.directory).is_ok());
            job.missing = !(directory_ok
                && job.path().is_some_and(|path| {
                    path.parent() == Some(job.directory.as_path()) && files::is_plain_file(&path)
                }));
        }
        Ok(jobs)
    }

    pub fn pause(&self, id: &str) -> Result<()> {
        let mut queue = self.lock()?;
        if let Some(running) = queue.running.get(id) {
            if *running.signal.borrow() != Signal::Run {
                return Err(Fault::JOB_STATE);
            }
            running.signal.send_replace(Signal::Pause);
            return Ok(());
        }
        if let Some(index) = queue.pending.iter().position(|work| work.id == id) {
            let job = self.library.job(id)?;
            self.change(id, JobState::Queued, JobState::Paused, job.progress(), None)?;
            let work = queue.pending.remove(index).expect("checked pending job");
            queue.paused.insert(id.to_owned(), work);
            return Ok(());
        }
        Err(Fault::JOB_STATE)
    }

    pub fn pause_all(&self) -> Result<u32> {
        let mut queue = self.lock()?;
        let mut paused = 0;
        for running in queue.running.values() {
            if *running.signal.borrow() == Signal::Run {
                running.signal.send_replace(Signal::Pause);
                paused += 1;
            }
        }
        let mut failure = None;
        for work in std::mem::take(&mut queue.pending) {
            let result = self.library.job(&work.id).and_then(|job| {
                self.change(
                    &work.id,
                    JobState::Queued,
                    JobState::Paused,
                    job.progress(),
                    None,
                )
            });
            if result.is_ok() {
                paused += 1;
                queue.paused.insert(work.id.clone(), work);
            } else {
                failure = failure.or(result.err());
                queue.pending.push_back(work);
            }
        }
        if let Some(error) = failure {
            queue.failure = Some(error);
        }
        Ok(paused)
    }

    pub fn resume_all(self: &Arc<Self>) -> Result<u32> {
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let order: Vec<String> = self
            .library
            .jobs()?
            .into_iter()
            .rev()
            .filter_map(|job| queue.paused.contains_key(&job.id).then_some(job.id))
            .collect();
        let mut resumed = 0;
        let resumes = self.library.resume_ids()?;
        let stopped: Vec<Job> = self
            .library
            .jobs()?
            .into_iter()
            .rev()
            .filter(|job| {
                matches!(job.state, JobState::Failed | JobState::Interrupted)
                    && (queue.stalled.contains_key(&job.id) || resumes.contains(&job.id))
            })
            .collect();
        for job in stopped {
            if self.revive(&mut queue, &job).is_ok() {
                resumed += 1;
            }
        }
        for id in order {
            let job = self.library.job(&id)?;
            if self
                .change(
                    &id,
                    JobState::Paused,
                    JobState::Queued,
                    job.progress(),
                    None,
                )
                .is_ok()
                && let Some(work) = queue.paused.remove(&id)
            {
                queue.pending.push_back(work);
                resumed += 1;
            }
        }
        self.pump(&mut queue, self.library.settings()?.concurrency)?;
        Ok(resumed)
    }

    pub fn resume(self: &Arc<Self>, id: &str) -> Result<()> {
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let job = self.library.job(id)?;
        if queue.paused.contains_key(id) {
            self.change(id, JobState::Paused, JobState::Queued, job.progress(), None)?;
            let work = queue.paused.remove(id).expect("checked paused job");
            queue.pending.push_back(work);
        } else {
            self.revive(&mut queue, &job)?;
        }
        self.pump(&mut queue, self.library.settings()?.concurrency)
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        if let Some(running) = queue.running.get(id) {
            running.signal.send_replace(Signal::Cancel);
            return Ok(());
        }
        if let Some(index) = queue.pending.iter().position(|entry| entry.id == id) {
            let job = self.library.job(id)?;
            self.change(
                id,
                JobState::Queued,
                JobState::Canceled,
                job.progress(),
                None,
            )?;
            queue.pending.remove(index);
            return Ok(());
        }
        if queue.paused.contains_key(id) {
            let job = self.library.job(id)?;
            self.change(
                id,
                JobState::Paused,
                JobState::Canceled,
                job.progress(),
                None,
            )?;
            queue.paused.remove(id);
            return Ok(());
        }
        Err(Fault::JOB_STATE)
    }

    pub fn has_work(&self) -> bool {
        self.lock().is_ok_and(|queue| {
            !queue.running.is_empty() || !queue.pending.is_empty() || !queue.paused.is_empty()
        })
    }

    pub async fn shutdown(&self) -> Result<()> {
        {
            let mut queue = self.lock()?;
            queue.closing = true;
            let mut queued = std::mem::take(&mut queue.pending);
            let mut paused = std::mem::take(&mut queue.paused);
            for running in queue.running.values() {
                running.signal.send_replace(Signal::Interrupt);
            }
            // Partials that only lived in memory can't resume after quitting.
            queue.stalled.clear();
            for (before, mut work) in queued
                .drain(..)
                .map(|work| (JobState::Queued, work))
                .chain(paused.drain().map(|(_, work)| (JobState::Paused, work)))
            {
                let progress = work
                    .partial
                    .as_ref()
                    .map_or_else(Progress::default, engine::Partial::progress);
                if let Some(partial) = work.partial.take() {
                    self.keep(&work, partial);
                }
                if let Err(error) = self.change(
                    &work.id,
                    before,
                    JobState::Interrupted,
                    progress,
                    Some(Fault::INTERRUPTED),
                ) {
                    queue.failure = Some(error);
                }
            }
        }
        loop {
            let done = self.idle.notified();
            if self.lock()?.running.is_empty() {
                return Ok(());
            }
            done.await;
        }
    }

    pub fn update_concurrency(self: &Arc<Self>, limit: u8) -> Result<Settings> {
        if !(1..=5).contains(&limit) {
            return Err(Fault::new(
                "invalid_concurrency",
                "Choose between 1 and 5 simultaneous downloads.",
            ));
        }
        let mut queue = self.lock()?;
        self.library.write(|tx| {
            tx.execute(
                "UPDATE settings SET concurrency = ?1 WHERE singleton = 1",
                [limit],
            )?;
            Ok(())
        })?;
        self.pump(&mut queue, limit)?;
        self.library.settings()
    }

    /// Max parallel connections per download; applies to jobs started after
    /// the change.
    pub fn update_connections(&self, value: u8) -> Result<Settings> {
        if !(1..=16).contains(&value) {
            return Err(Fault::new(
                "invalid_connections",
                "Choose between 1 and 16 connections per download.",
            ));
        }
        self.library.write(|tx| {
            tx.execute(
                "UPDATE settings SET connections = ?1 WHERE singleton = 1",
                [value],
            )?;
            Ok(())
        })?;
        self.library.settings()
    }

    /// Reorder pending work: queued, downloading (no-op for the engine), and
    /// paused http jobs. Persisted so the next pump sees it.
    pub fn set_job_priority(&self, id: &str, priority: Priority) -> Result<()> {
        self.library.set_job_priority(id, priority)?;
        let mut queue = self.lock()?;
        if let Some(work) = queue.pending.iter_mut().find(|work| work.id == id) {
            work.priority = priority;
        }
        if let Some(work) = queue.paused.get_mut(id) {
            work.priority = priority;
        }
        Ok(())
    }

    /// Rename: a completed managed file is renamed on disk in place (error
    /// on collision); an active http job takes the name as its requested
    /// name applied at publish. Returns the final or requested name.
    pub fn rename_job(&self, id: &str, name: &str) -> Result<String> {
        if name.trim().is_empty() {
            return Err(Fault::new("invalid_name", "That name cannot be used."));
        }
        let name = files::safe_filename(name);
        let job = self.library.job(id)?;
        if job.state == JobState::Completed {
            let path = job.path().ok_or(Fault::STORAGE)?;
            if !files::is_managed_file(&job.directory, &path) {
                return Err(Fault::STORAGE);
            }
            let target = path.parent().ok_or(Fault::STORAGE)?.join(&name);
            if target != path {
                // A case-only change (File.zip -> file.zip) names the same
                // file on a case-insensitive file system; allow it.
                let same_file = target
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy());
                if !same_file && target.exists() {
                    return Err(Fault::new(
                        "name_taken",
                        "A file with that name already exists.",
                    ));
                }
                std::fs::rename(&path, &target).map_err(files::storage)?;
                self.library.update_job_location(id, &target)?;
            }
            return Ok(name);
        }
        if job.state.is_active() && job.source == history::Source::Http {
            self.library.set_requested_name(id, &name)?;
            let queue = self.lock()?;
            if let Some(running) = queue.running.get(id) {
                *running
                    .rename
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(name.clone());
            } else if let Some(work) = queue.pending.iter().find(|work| work.id == id) {
                *work
                    .rename
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(name.clone());
            } else if let Some(work) = queue.paused.get(id) {
                *work
                    .rename
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(name.clone());
            }
            return Ok(name);
        }
        Err(Fault::JOB_STATE)
    }

    /// Move a completed managed file to a chosen directory, numbering on
    /// collision, then point the job at its new location.
    pub fn move_job_file(&self, id: &str, destination: &std::path::Path) -> Result<Job> {
        let job = self.library.job(id)?;
        if job.state != JobState::Completed {
            return Err(Fault::JOB_STATE);
        }
        let path = job.path().ok_or(Fault::STORAGE)?;
        if !files::is_managed_file(&job.directory, &path) {
            return Err(Fault::STORAGE);
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(Fault::STORAGE)?
            .to_owned();
        let target = files::relocate(&path, destination, &name)?;
        self.library.update_job_location(id, &target)
    }

    /// Remove non-active jobs from the list. With `delete_files`, managed
    /// completed files go to the Recycle Bin; a job whose file cannot be
    /// recycled keeps its row and the call reports the error.
    pub fn remove_jobs(&self, ids: &[String], delete_files: bool) -> Result<u32> {
        let mut queue = self.lock()?;
        let candidates = self.library.removable_jobs(ids)?;
        let mut removed = Vec::with_capacity(candidates.len());
        let mut failure = None;
        for job in candidates {
            if delete_files
                && job.state == JobState::Completed
                && let Some(path) = job.path()
                && files::is_managed_file(&job.directory, &path)
                && let Err(error) = files::recycle(&path)
            {
                failure = failure.or(Some(error));
                continue;
            }
            // A removed job can't resume, so its downloaded part goes too.
            queue.stalled.remove(&job.id);
            self.discard_resume(&job.id, &job.directory)?;
            removed.push(job.id);
        }
        self.library.delete_jobs(&removed)?;
        match failure {
            Some(error) => Err(error),
            None => Ok(removed.len() as u32),
        }
    }

    pub fn update_speed_limit(&self, value: Option<u64>) -> Result<Settings> {
        if value.is_some_and(|rate| !(16_384..=1_073_741_824).contains(&rate)) {
            return Err(Fault::new(
                "invalid_speed_limit",
                "Choose a speed limit between 16 KiB/s and 1 GiB/s.",
            ));
        }
        self.library.write(|tx| {
            tx.execute(
                "UPDATE settings SET speed_limit = ?1 WHERE singleton = 1",
                [value.map(|rate| rate as i64)],
            )?;
            Ok(())
        })?;
        self.throttle.set_rate(value);
        self.library.settings()
    }

    fn pump(self: &Arc<Self>, queue: &mut Queue, limit: u8) -> Result<()> {
        if queue.closing || queue.pending.is_empty() {
            return Ok(());
        }
        let engine = self.engine.as_ref().map_err(|error| *error)?;
        // Highest priority first, FIFO within a priority — a stable sort.
        // Running jobs are never preempted.
        queue
            .pending
            .make_contiguous()
            .sort_by_key(|work| std::cmp::Reverse(work.priority.value()));
        while queue.running.len() < usize::from(limit) {
            let Some(work) = queue.pending.pop_front() else {
                break;
            };
            let initial = work
                .partial
                .as_ref()
                .map_or_else(Progress::default, engine::Partial::progress);
            if let Err(error) = self.change(
                &work.id,
                JobState::Queued,
                JobState::Downloading,
                initial,
                None,
            ) {
                queue.pending.push_front(work);
                return Err(error);
            }
            // A name requested while queued/paused applies at publish.
            if let Ok(job) = self.library.job(&work.id)
                && let Some(name) = job.requested_name
            {
                *work
                    .rename
                    .lock()
                    .unwrap_or_else(|error| error.into_inner()) = Some(name);
            }
            let (signal, listen) = watch::channel(Signal::Run);
            let meter = Arc::new(Mutex::new(Meter::new(initial)));
            queue.running.insert(
                work.id.clone(),
                Running {
                    signal,
                    meter: Arc::clone(&meter),
                    rename: work.rename.clone(),
                },
            );
            let engine = engine.clone();
            let throttle = Arc::clone(&self.throttle);
            let transfers = Arc::clone(self);
            let saver = self.saver(&work);
            tauri::async_runtime::spawn(async move {
                let mut work = work;
                let request = Request {
                    url: work.url.clone(),
                    session_url: work.session_url.clone(),
                    session: work.session.clone(),
                    connections: work.connections,
                    rename: work.rename.clone(),
                    saver,
                };
                let directory = work.directory.clone();
                let outcome = engine
                    .receive(
                        request,
                        &directory,
                        work.partial.take(),
                        &meter,
                        &throttle,
                        listen,
                    )
                    .await;
                transfers.finish(work, settle(outcome).await);
            });
        }
        Ok(())
    }

    fn finish(self: &Arc<Self>, mut work: Work, outcome: Outcome) {
        let Ok(mut queue) = self.lock() else { return };
        let Some(running) = queue.running.remove(&work.id) else {
            return;
        };
        let signal = *running.signal.borrow();
        let (progress, _) = running.inspect();
        let id = work.id.clone();
        // Whether this attempt keeps a partial for a later resume.
        let mut kept = false;
        let result = match (signal, outcome) {
            // Complete on disk: a Cancel that lost the race can't undo it.
            (_, Outcome::Published(Ok(file))) => self.library.transition(
                &id,
                JobState::Downloading,
                End {
                    state: JobState::Completed,
                    progress,
                    file: Some(&file),
                    fault: None,
                },
            ),
            (_, Outcome::Published(Err(error))) => self.change(
                &id,
                JobState::Downloading,
                JobState::Failed,
                progress,
                Some(error),
            ),
            (Signal::Cancel, _) => self.change(
                &id,
                JobState::Downloading,
                JobState::Canceled,
                progress,
                None,
            ),
            (
                Signal::Interrupt,
                Outcome::Stopped(Some(partial))
                | Outcome::Error(_, Some(partial))
                | Outcome::Paused(partial),
            ) => {
                let progress = partial.progress();
                kept = self.shelve(&mut queue, work, partial);
                self.change(
                    &id,
                    JobState::Downloading,
                    JobState::Interrupted,
                    progress,
                    Some(Fault::INTERRUPTED),
                )
            }
            (Signal::Interrupt, _) => self.change(
                &id,
                JobState::Downloading,
                JobState::Interrupted,
                progress,
                Some(Fault::INTERRUPTED),
            ),
            (_, Outcome::Ready(partial)) => match partial.publish() {
                Ok(file) => self.library.transition(
                    &id,
                    JobState::Downloading,
                    End {
                        state: JobState::Completed,
                        progress,
                        file: Some(&file),
                        fault: None,
                    },
                ),
                Err(error) => self.change(
                    &id,
                    JobState::Downloading,
                    JobState::Failed,
                    progress,
                    Some(error),
                ),
            },
            (_, Outcome::Paused(partial)) => {
                let result = self.change(
                    &id,
                    JobState::Downloading,
                    JobState::Paused,
                    partial.progress(),
                    None,
                );
                if result.is_ok() {
                    // Recorded so a crash while paused can still resume.
                    if work.persist
                        && let Some(checkpoint) = partial.checkpoint()
                    {
                        let _ = self.library.save_resume(&id, &checkpoint);
                    }
                    kept = true;
                    work.partial = Some(partial);
                    queue.paused.insert(id.clone(), work);
                }
                result
            }
            (_, Outcome::Restart) => {
                let result = self.change(
                    &id,
                    JobState::Downloading,
                    JobState::Paused,
                    Progress {
                        downloaded: 0,
                        total: progress.total,
                        resumable: false,
                    },
                    None,
                );
                if result.is_ok() {
                    queue.paused.insert(id.clone(), work);
                }
                result
            }
            (_, Outcome::Error(error, partial)) => {
                // A saved or adopted session that now yields a web page is
                // stale: drop it so the next start asks the browser again.
                if error == Fault::BROWSER && work.session.is_some() {
                    let _ = self.library.forget_sessions(Some(&work.item_id));
                }
                let progress = partial.as_ref().map_or(progress, Partial::progress);
                if let Some(partial) = partial {
                    kept = self.shelve(&mut queue, work, partial);
                }
                self.change(
                    &id,
                    JobState::Downloading,
                    if error == Fault::BROWSER {
                        JobState::RequiresBrowser
                    } else {
                        JobState::Failed
                    },
                    progress,
                    Some(error),
                )
            }
            (_, Outcome::Stopped(partial)) => {
                let progress = partial.as_ref().map_or(progress, Partial::progress);
                if let Some(partial) = partial {
                    kept = self.shelve(&mut queue, work, partial);
                }
                self.change(
                    &id,
                    JobState::Downloading,
                    JobState::Interrupted,
                    progress,
                    Some(Fault::INTERRUPTED),
                )
            }
        };
        if !kept {
            let _ = self.library.delete_resume(&id);
        }
        if let Err(error) =
            result.and_then(|()| self.pump(&mut queue, self.library.settings()?.concurrency))
        {
            queue.failure = Some(error);
        }
        self.idle.notify_one();
    }

    /// Keep a stopped job's partial for a later resume: on disk with a stored
    /// checkpoint, or in memory when its address may not be stored. Returns
    /// whether anything was kept.
    fn shelve(&self, queue: &mut Queue, mut work: Work, partial: Partial) -> bool {
        if !work.persist {
            work.partial = Some(partial);
            queue.stalled.insert(work.id.clone(), work);
            return true;
        }
        self.keep(&work, partial)
    }

    /// Store the checkpoint and leave the partial file on disk.
    fn keep(&self, work: &Work, mut partial: Partial) -> bool {
        if !work.persist {
            return false;
        }
        let Some(checkpoint) = partial.checkpoint() else {
            return false;
        };
        if self.library.save_resume(&work.id, &checkpoint).is_err() {
            return false;
        }
        partial.retain();
        true
    }

    fn change(
        &self,
        id: &str,
        from: JobState,
        to: JobState,
        progress: Progress,
        fault: Option<Fault>,
    ) -> Result<()> {
        self.library.transition(
            id,
            from,
            End {
                state: to,
                progress,
                file: None,
                fault,
            },
        )
    }
}

/// Publish a finished download on the blocking pool before `finish` takes
/// the queue lock: flushing a multi-gigabyte file can take seconds, and the
/// UI's list polling, pause, and cancel all need that lock.
async fn settle(outcome: Outcome) -> Outcome {
    match outcome {
        Outcome::Ready(partial) => Outcome::Published(
            tokio::task::spawn_blocking(move || partial.publish())
                .await
                .unwrap_or(Err(Fault::ENGINE)),
        ),
        // Flush a kept partial before its checkpoint is recorded.
        Outcome::Error(error, Some(partial)) => Outcome::Error(error, flush(partial).await),
        Outcome::Stopped(Some(partial)) => Outcome::Stopped(flush(partial).await),
        Outcome::Paused(partial) => match flush(partial).await {
            Some(partial) => Outcome::Paused(partial),
            None => Outcome::Restart,
        },
        other => other,
    }
}

async fn flush(partial: Partial) -> Option<Partial> {
    tokio::task::spawn_blocking(move || partial.sync().is_ok().then_some(partial))
        .await
        .ok()
        .flatten()
}
