mod engine;
pub mod files;
mod history;
#[cfg(test)]
pub(crate) mod testkit;
#[cfg(test)]
mod tests;
mod throttle;

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

use tokio::sync::{Notify, watch};

use crate::{
    fault::{Fault, Result},
    library::{Library, Settings},
};

use engine::{Flow, HttpEngine, Meter, Outcome, Signal};
pub(crate) use engine::{Opened, Progress, Session};
pub(crate) use history::End;
#[cfg(test)]
pub use history::Source;
use history::Work;
pub use history::{Enqueued, Intent, Job, JobState, Preview};
use throttle::Throttle;

struct Running {
    signal: watch::Sender<Signal>,
    meter: Arc<Mutex<Meter>>,
}

impl Running {
    fn inspect(&self) -> (Progress, u64) {
        self.meter
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .inspect()
    }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Work>,
    running: HashMap<String, Running>,
    paused: HashMap<String, Work>,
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
        library.reconcile_jobs()?;
        let speed_limit = library.settings()?.speed_limit;
        Ok(Arc::new(Self {
            library,
            default_directory,
            engine: HttpEngine::new(),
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

    fn download_root(&self) -> Result<PathBuf> {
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
    ) -> Result<Enqueued> {
        self.engine.as_ref().map_err(|error| *error)?;
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let settings = self.library.settings()?;
        let root = self.download_root()?;
        let work = self.library.enqueue(batch, ids, intent, &root)?;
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

    /// Validate a browser takeover URL by opening it with the companion's
    /// session headers. Content checks still run, so a web page or error
    /// response makes the caller fall back to tracking the browser download.
    pub(crate) async fn open_takeover(
        &self,
        url: &url::Url,
        session: &Session,
    ) -> Result<Takeover> {
        let engine = self.engine.as_ref().map_err(|error| *error)?;
        let root = self.download_root()?;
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
    pub fn adopt(
        self: &Arc<Self>,
        id: &str,
        item_id: &str,
        host: &str,
        session: Arc<Session>,
        takeover: Takeover,
    ) -> Result<()> {
        let mut queue = self.lock()?;
        if queue.closing {
            return Err(Fault::JOB_STATE);
        }
        let engine = self.engine.as_ref().map_err(|error| *error)?.clone();
        let initial = takeover.opened.partial.progress();
        self.library
            .begin_takeover_job(id, item_id, host, &takeover.directory, initial)?;
        let (signal, listen) = watch::channel(Signal::Run);
        let meter = Arc::new(Mutex::new(Meter::new(initial)));
        queue.running.insert(
            id.to_owned(),
            Running {
                signal,
                meter: Arc::clone(&meter),
            },
        );
        let throttle = Arc::clone(&self.throttle);
        let transfers = Arc::clone(self);
        let job = id.to_owned();
        let work = Work {
            id: job,
            url: takeover.url,
            directory: takeover.directory,
            partial: None,
            session: Some(session),
        };
        tauri::async_runtime::spawn(async move {
            let outcome = engine
                .follow(takeover.opened, &meter, &throttle, listen)
                .await;
            transfers.finish(work, outcome);
        });
        Ok(())
    }

    pub fn jobs(&self) -> Result<Vec<Job>> {
        let mut jobs = {
            let queue = self.lock()?;
            if let Some(fault) = queue.failure {
                return Err(fault);
            }
            let mut jobs = self.library.jobs()?;
            for job in &mut jobs {
                if let Some(running) = queue.running.get(&job.id) {
                    let (progress, speed) = running.inspect();
                    job.downloaded_bytes = progress.downloaded;
                    job.total_bytes = progress.total;
                    job.resumable = progress.resumable;
                    job.can_pause = *running.signal.borrow() == Signal::Run;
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
        for job in jobs
            .iter_mut()
            .filter(|job| job.state == JobState::Completed)
        {
            job.missing = !job
                .path()
                .is_some_and(|path| files::is_managed_file(&job.directory, &path));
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
        if !queue.paused.contains_key(id) {
            return Err(Fault::JOB_STATE);
        }
        self.change(id, JobState::Paused, JobState::Queued, job.progress(), None)?;
        let work = queue.paused.remove(id).expect("checked paused job");
        queue.pending.push_back(work);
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
            for (before, work) in queued
                .drain(..)
                .map(|work| (JobState::Queued, work))
                .chain(paused.drain().map(|(_, work)| (JobState::Paused, work)))
            {
                let progress = work
                    .partial
                    .as_ref()
                    .map_or_else(Progress::default, engine::Partial::progress);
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
            let (signal, listen) = watch::channel(Signal::Run);
            let meter = Arc::new(Mutex::new(Meter::new(initial)));
            queue.running.insert(
                work.id.clone(),
                Running {
                    signal,
                    meter: Arc::clone(&meter),
                },
            );
            let engine = engine.clone();
            let throttle = Arc::clone(&self.throttle);
            let transfers = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                let Work {
                    id,
                    url,
                    directory,
                    partial,
                    session,
                } = work;
                let outcome = engine
                    .receive(
                        &url,
                        &directory,
                        partial,
                        session.as_deref(),
                        &meter,
                        &throttle,
                        listen,
                    )
                    .await;
                transfers.finish(
                    Work {
                        id,
                        url,
                        directory,
                        partial: None,
                        session,
                    },
                    outcome,
                );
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
        let result = match (signal, outcome) {
            (Signal::Cancel, _) => self.change(
                &id,
                JobState::Downloading,
                JobState::Canceled,
                progress,
                None,
            ),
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
                    work.partial = Some(partial);
                    queue.paused.insert(id, work);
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
                    queue.paused.insert(id, work);
                }
                result
            }
            (_, Outcome::Error(error)) => self.change(
                &id,
                JobState::Downloading,
                if error == Fault::BROWSER {
                    JobState::RequiresBrowser
                } else {
                    JobState::Failed
                },
                progress,
                Some(error),
            ),
            (_, Outcome::Stopped) => self.change(
                &id,
                JobState::Downloading,
                JobState::Interrupted,
                progress,
                Some(Fault::INTERRUPTED),
            ),
        };
        if let Err(error) =
            result.and_then(|()| self.pump(&mut queue, self.library.settings()?.concurrency))
        {
            queue.failure = Some(error);
        }
        self.idle.notify_one();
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
