mod engine;
pub mod files;
mod history;
#[cfg(test)]
mod tests;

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

pub(crate) use engine::Progress;
use engine::{HttpEngine, Outcome, Signal};
pub(crate) use history::End;
use history::Work;
pub use history::{Enqueued, Intent, Job, JobState, Preview};

struct Running {
    signal: watch::Sender<Signal>,
    progress: Arc<Mutex<Progress>>,
}

impl Running {
    fn inspect(&self) -> Progress {
        let mut progress = *self
            .progress
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        progress.can_pause &= *self.signal.borrow() == Signal::Run;
        progress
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

pub struct Transfers {
    library: Arc<Library>,
    engine: Result<HttpEngine>,
    default_directory: Option<PathBuf>,
    queue: Mutex<Queue>,
    idle: Notify,
}

impl Transfers {
    pub fn open(library: Arc<Library>, default_directory: Option<PathBuf>) -> Result<Arc<Self>> {
        library.reconcile_jobs()?;
        Ok(Arc::new(Self {
            library,
            default_directory,
            engine: HttpEngine::new(),
            queue: Mutex::new(Queue::default()),
            idle: Notify::new(),
        }))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Queue>> {
        self.queue.lock().map_err(|_| Fault::ENGINE)
    }

    pub fn default_directory(&self) -> Option<&std::path::Path> {
        self.default_directory.as_deref()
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
        let root = if let Some(directory) = settings.download_directory {
            let directory = PathBuf::from(directory);
            files::verify_directory(&directory)?;
            directory
        } else {
            files::directory(self.default_directory().ok_or(Fault::STORAGE)?)?
        };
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

    pub fn jobs(&self) -> Result<Vec<Job>> {
        let mut jobs = {
            let queue = self.lock()?;
            if let Some(fault) = queue.failure {
                return Err(fault);
            }
            let mut jobs = self.library.jobs()?;
            for job in &mut jobs {
                if let Some(running) = queue.running.get(&job.id) {
                    let progress = running.inspect();
                    job.downloaded_bytes = progress.downloaded;
                    job.total_bytes = progress.total;
                    job.can_pause = progress.can_pause;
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
        let queue = self.lock()?;
        let running = queue.running.get(id).ok_or(Fault::JOB_STATE)?;
        if !running.inspect().can_pause {
            return Err(Fault::CANNOT_PAUSE);
        }
        running.signal.send_replace(Signal::Pause);
        Ok(())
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
            let progress = Arc::new(Mutex::new(initial));
            queue.running.insert(
                work.id.clone(),
                Running {
                    signal,
                    progress: Arc::clone(&progress),
                },
            );
            let engine = engine.clone();
            let transfers = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                let Work {
                    id,
                    url,
                    directory,
                    partial,
                } = work;
                let outcome = engine
                    .receive(&url, &directory, partial, &progress, listen)
                    .await;
                transfers.finish(
                    Work {
                        id,
                        url,
                        directory,
                        partial: None,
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
        let progress = running.inspect();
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
