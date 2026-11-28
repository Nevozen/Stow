#[cfg(windows)]
pub mod transport;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::State;
use url::Url;

use crate::{
    fault::{Fault, Result},
    library::{Library, new_id},
    link::{Link, is_http, safe_character},
    transfers::{End, Job, JobState, Progress, files},
};

const ARM_TIMEOUT: Duration = Duration::from_secs(180);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(90);

pub struct BrowserState(pub Result<Arc<Browser>>);

pub struct Browser {
    library: Arc<Library>,
    capture: Mutex<Option<Capture>>,
}

struct Capture {
    id: String,
    item_id: String,
    label: String,
    origin: Url,
    deadline: Instant,
    stage: Stage,
}

enum Stage {
    Armed,
    Reserved,
    Offered(Prompt, Progress),
    Tracking {
        progress: Progress,
        paused: bool,
        stop: Option<JobState>,
    },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Prompt {
    id: String,
    label: String,
    host: String,
    filename: String,
    total_bytes: Option<u64>,
    finished: bool,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Status,
    Probe,
    Claim {
        origins: Vec<String>,
    },
    Offer {
        origin: String,
        filename: String,
        received: u64,
        total: Option<u64>,
        finished: bool,
    },
    Poll,
    Update {
        received: u64,
        total: Option<u64>,
        paused: bool,
        outcome: Outcome,
        path: Option<PathBuf>,
        size: Option<u64>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    InProgress,
    Complete,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Ready,
    Watching,
    Busy,
    Match,
    Hold,
    Wait,
    Run,
    Cancel,
    Done,
    Leave,
}

impl Browser {
    pub fn new(library: Arc<Library>) -> Arc<Self> {
        Arc::new(Self {
            library,
            capture: Mutex::new(None),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Option<Capture>>> {
        self.capture.lock().map_err(|_| Fault::BROWSER_BRIDGE)
    }

    fn arm(&self, item_id: &str) -> Result<(String, String)> {
        let mut capture = self.lock()?;
        if capture.as_ref().is_some_and(|entry| {
            matches!(entry.stage, Stage::Tracking { .. })
                || (!matches!(entry.stage, Stage::Armed) && Instant::now() < entry.deadline)
        }) {
            return Err(Fault::BROWSER_BUSY);
        }
        let (url, label) = {
            let library = self.library.lock()?;
            Library::assert_no_active_job(&library, item_id, false)?;
            library.query_row(
                "SELECT original_url, display_label FROM items WHERE id = ?1",
                [item_id],
                |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
            )?
        };
        let origin = Link::parse(&url)?.parsed;
        let id = new_id();
        *capture = Some(Capture {
            id: id.clone(),
            item_id: item_id.to_owned(),
            label,
            origin,
            deadline: Instant::now() + ARM_TIMEOUT,
            stage: Stage::Armed,
        });
        Ok((id, url))
    }

    fn status(&self) -> Reply {
        let Ok(capture) = self.lock() else {
            return Reply::Leave;
        };
        match capture.as_ref() {
            Some(entry) if matches!(entry.stage, Stage::Tracking { .. }) => Reply::Busy,
            Some(entry) if Instant::now() < entry.deadline => match entry.stage {
                Stage::Armed => Reply::Watching,
                _ => Reply::Busy,
            },
            _ => Reply::Ready,
        }
    }

    fn armed(&self) -> bool {
        self.lock().is_ok_and(|capture| {
            capture.as_ref().is_some_and(|entry| {
                matches!(entry.stage, Stage::Armed) && Instant::now() < entry.deadline
            })
        })
    }

    fn claim(&self, origins: &[String]) -> Result<Option<String>> {
        let mut capture = self.lock()?;
        let Some(entry) = capture
            .as_mut()
            .filter(|entry| matches!(entry.stage, Stage::Armed) && Instant::now() < entry.deadline)
        else {
            return Ok(None);
        };
        if origins.len() > 3 || !origins.iter().any(|origin| related(&entry.origin, origin)) {
            return Ok(None);
        }
        entry.stage = Stage::Reserved;
        Ok(Some(entry.id.clone()))
    }

    fn message(&self, id: &str, request: Request) -> Result<(Reply, Option<Prompt>)> {
        let mut capture = self.lock()?;
        let Some(entry) = capture.as_mut().filter(|entry| entry.id == id) else {
            return Ok((Reply::Leave, None));
        };
        if !matches!(entry.stage, Stage::Tracking { .. }) && Instant::now() >= entry.deadline {
            *capture = None;
            return Ok((Reply::Leave, None));
        }
        let reply = match (&mut entry.stage, request) {
            (
                Stage::Reserved,
                Request::Offer {
                    origin,
                    filename,
                    received,
                    total,
                    finished,
                },
            ) => {
                let origin = parse_origin(&origin).ok_or(Fault::BROWSER_BRIDGE)?;
                let progress = progress(received, total)?;
                let filename: String = filename
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .filter(|&c| safe_character(c))
                    .take(255)
                    .collect();
                let prompt = Prompt {
                    id: id.to_owned(),
                    label: entry.label.clone(),
                    host: origin.host_str().unwrap_or_default().to_owned(),
                    filename,
                    total_bytes: total,
                    finished,
                };
                entry.deadline = Instant::now() + PROMPT_TIMEOUT;
                entry.stage = Stage::Offered(prompt.clone(), progress);
                return Ok((Reply::Wait, Some(prompt)));
            }
            (Stage::Offered(..), Request::Poll) => Reply::Wait,
            (Stage::Tracking { stop, .. }, Request::Poll) => control(*stop),
            (
                Stage::Tracking {
                    progress: current,
                    paused: is_paused,
                    stop,
                },
                Request::Update {
                    received,
                    total,
                    paused,
                    outcome,
                    path,
                    size,
                },
            ) => {
                *current = progress(received, total)?;
                *is_paused = paused;
                if matches!(outcome, Outcome::InProgress) {
                    control(*stop)
                } else {
                    let file = match outcome {
                        Outcome::Complete => {
                            path.as_deref().and_then(|path| completed_file(path, size))
                        }
                        _ => None,
                    };
                    let (state, fault) = match outcome {
                        Outcome::Complete if file.is_some() => (JobState::Completed, None),
                        Outcome::Complete => (JobState::Failed, Some(Fault::STORAGE)),
                        Outcome::Interrupted => match stop {
                            Some(JobState::Canceled) => (JobState::Canceled, None),
                            Some(JobState::Interrupted) => {
                                (JobState::Interrupted, Some(Fault::INTERRUPTED))
                            }
                            _ => (JobState::Failed, Some(Fault::BROWSER_FAILED)),
                        },
                        Outcome::InProgress => unreachable!("handled active browser updates"),
                    };
                    let progress = file.as_ref().map_or(*current, |file| Progress {
                        downloaded: file.bytes,
                        total: Some(file.bytes),
                        can_pause: false,
                    });
                    self.finish(id, state, progress, fault, file.as_ref())?;
                    *capture = None;
                    Reply::Done
                }
            }
            _ => Reply::Leave,
        };
        Ok((reply, None))
    }

    fn decide(&self, id: &str, accept: bool) -> Result<()> {
        let mut capture = self.lock()?;
        let entry = capture
            .as_mut()
            .filter(|entry| entry.id == id && Instant::now() < entry.deadline)
            .ok_or(Fault::JOB_STATE)?;
        let Stage::Offered(prompt, progress) = &entry.stage else {
            return Err(Fault::JOB_STATE);
        };
        if accept {
            self.library
                .begin_browser_job(id, &entry.item_id, &prompt.host, *progress)?;
            entry.stage = Stage::Tracking {
                progress: *progress,
                paused: false,
                stop: None,
            };
        } else {
            *capture = None;
        }
        Ok(())
    }

    fn disconnect(&self, id: &str) {
        if let Ok(mut capture) = self.lock()
            && let Some(entry) = capture.as_mut().filter(|entry| entry.id == id)
        {
            if matches!(entry.stage, Stage::Reserved) && Instant::now() < entry.deadline {
                entry.stage = Stage::Armed;
                return;
            }
            if let Stage::Tracking { progress, .. } = entry.stage {
                let _ = self.finish(
                    id,
                    JobState::Interrupted,
                    progress,
                    Some(Fault::BROWSER_LOST),
                    None,
                );
            }
            *capture = None;
        }
    }

    fn finish(
        &self,
        id: &str,
        state: JobState,
        progress: Progress,
        fault: Option<Fault>,
        file: Option<&files::Published>,
    ) -> Result<()> {
        self.library.transition(
            id,
            JobState::Downloading,
            End {
                state,
                progress,
                file,
                fault,
            },
        )
    }

    pub fn update_jobs(&self, jobs: &mut [Job]) {
        if let Ok(capture) = self.lock()
            && let Some(entry) = capture.as_ref()
            && let Stage::Tracking {
                progress, paused, ..
            } = entry.stage
            && let Some(job) = jobs
                .iter_mut()
                .find(|job| job.id == entry.id && job.state == JobState::Downloading)
        {
            job.downloaded_bytes = progress.downloaded;
            job.total_bytes = progress.total;
            if paused {
                job.state = JobState::Paused;
            }
        }
    }

    pub fn has_work(&self) -> bool {
        self.lock().is_ok_and(|capture| {
            capture
                .as_ref()
                .is_some_and(|entry| matches!(entry.stage, Stage::Tracking { .. }))
        })
    }

    fn stop(&self, id: Option<&str>, state: JobState) -> Result<Option<String>> {
        let mut capture = self.lock()?;
        if let Some(entry) = capture
            .as_mut()
            .filter(|entry| id.is_none_or(|id| entry.id == id))
            && let Stage::Tracking { stop, .. } = &mut entry.stage
        {
            *stop = Some(state);
            return Ok(Some(entry.id.clone()));
        }
        Ok(None)
    }

    pub fn cancel(&self, id: &str) -> Result<bool> {
        Ok(self.stop(Some(id), JobState::Canceled)?.is_some())
    }

    pub async fn shutdown(&self) -> Result<()> {
        if let Some(id) = self.stop(None, JobState::Interrupted)? {
            tokio::time::timeout(Duration::from_secs(5), async {
                while self.has_work() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_| Fault::BROWSER_LOST)?;
            if self.library.job(&id)?.message.as_deref() == Some(Fault::BROWSER_LOST.message) {
                return Err(Fault::BROWSER_LOST);
            }
        }
        Ok(())
    }
}

fn control(stop: Option<JobState>) -> Reply {
    if stop.is_some() {
        Reply::Cancel
    } else {
        Reply::Run
    }
}

fn progress(downloaded: u64, total: Option<u64>) -> Result<Progress> {
    if downloaded > i64::MAX as u64
        || total.is_some_and(|size| size < downloaded || size > i64::MAX as u64)
    {
        return Err(Fault::BROWSER_BRIDGE);
    }
    Ok(Progress {
        downloaded,
        total,
        can_pause: false,
    })
}

fn parse_origin(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (is_http(&url) && value == url.origin().ascii_serialization()).then_some(url)
}

fn related(saved: &Url, candidate: &str) -> bool {
    let Some(candidate) = parse_origin(candidate) else {
        return false;
    };
    let drive = [
        "drive.google.com",
        "drive.usercontent.google.com",
        "docs.google.com",
    ];
    saved.origin() == candidate.origin()
        || (saved.scheme() == "https"
            && candidate.scheme() == "https"
            && saved.port().is_none()
            && candidate.port().is_none()
            && saved.host_str().is_some_and(|host| drive.contains(&host))
            && candidate
                .host_str()
                .is_some_and(|host| drive.contains(&host)))
}

fn completed_file(path: &Path, reported: Option<u64>) -> Option<files::Published> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
        {
            return None;
        }
    }
    let directory = path.parent()?;
    let filename = path.file_name()?.to_str()?;
    if !path.is_absolute()
        || filename.contains([':', '\\', '/'])
        || !filename.chars().all(safe_character)
        || !files::is_managed_file(directory, path)
    {
        return None;
    }
    let bytes = std::fs::metadata(path).ok()?.len();
    (bytes <= i64::MAX as u64 && reported.is_none_or(|size| bytes == size)).then(|| {
        files::Published {
            path: path.to_owned(),
            bytes,
        }
    })
}

#[tauri::command]
pub fn continue_browser_download(state: State<'_, BrowserState>, item_id: String) -> Result<()> {
    let bridge = state.0.as_ref().map_err(|error| *error)?;
    let (id, url) = bridge.arm(&item_id)?;
    #[cfg(debug_assertions)]
    if std::env::var_os("STOW_TEST_DATA_DIR").is_some() {
        return Ok(());
    }
    if tauri_plugin_opener::open_url(url, None::<&str>).is_err() {
        bridge.disconnect(&id);
        return Err(Fault::OPEN_BROWSER);
    }
    Ok(())
}

#[tauri::command]
pub fn decide_browser_download(
    state: State<'_, BrowserState>,
    id: String,
    accept: bool,
) -> Result<()> {
    state
        .0
        .as_ref()
        .map_err(|error| *error)?
        .decide(&id, accept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfers::Intent;

    fn fixture() -> (Arc<Library>, Arc<Browser>, String) {
        let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
        let batch = library.create_batch().unwrap();
        let item = library
            .add_item(
                &batch.id,
                "https://drive.usercontent.google.com/download?id=fixture",
                "Course archive",
                false,
            )
            .unwrap();
        (Arc::clone(&library), Browser::new(library), item.id)
    }

    fn offer(bridge: &Browser, item: &str) -> String {
        let (id, _) = bridge.arm(item).unwrap();
        assert_eq!(
            bridge
                .claim(&["https://drive.google.com".to_owned()])
                .unwrap(),
            Some(id.clone())
        );
        assert_eq!(
            bridge
                .message(
                    &id,
                    Request::Offer {
                        origin: "https://drive.usercontent.google.com".to_owned(),
                        filename: "course.zip".to_owned(),
                        received: 4,
                        total: Some(8),
                        finished: false,
                    }
                )
                .unwrap()
                .0,
            Reply::Wait
        );
        id
    }

    #[test]
    fn offers_are_one_shot_and_declining_does_not_create_a_job() {
        let (library, bridge, item) = fixture();
        let (id, _) = bridge.arm(&item).unwrap();
        for wrong in [
            "https://drive.google.com.example",
            "http://drive.google.com",
            "https://drive.google.com:8443",
            "https://drive.google.com/?token=fixture",
        ] {
            assert_eq!(bridge.claim(&[wrong.to_owned()]).unwrap(), None);
        }
        assert_eq!(
            bridge
                .claim(&["https://drive.google.com".to_owned()])
                .unwrap(),
            Some(id.clone())
        );
        assert!(!bridge.armed());
        bridge.disconnect(&id);
        assert!(bridge.armed());
        let id = offer(&bridge, &item);
        bridge.decide(&id, false).unwrap();
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Leave);
        assert!(library.jobs().unwrap().is_empty());
    }

    #[test]
    fn accepted_handoff_blocks_duplicate_jobs_and_records_disconnect() {
        let (library, bridge, item) = fixture();
        let id = offer(&bridge, &item);
        bridge.decide(&id, true).unwrap();
        let root = tempfile::tempdir().unwrap();
        assert!(
            library
                .enqueue(None, &[item], Intent::Start, root.path())
                .unwrap()
                .is_empty()
        );
        bridge
            .message(
                &id,
                Request::Update {
                    received: 7,
                    total: Some(8),
                    paused: false,
                    outcome: Outcome::InProgress,
                    path: None,
                    size: None,
                },
            )
            .unwrap();
        bridge.disconnect(&id);
        let job = library.job(&id).unwrap();
        assert_eq!(job.state, JobState::Interrupted);
        assert_eq!(job.downloaded_bytes, 7);
        assert_eq!(job.message.as_deref(), Some(Fault::BROWSER_LOST.message));
        assert!(!bridge.has_work());
    }

    #[test]
    fn completion_rejects_mismatched_files_without_modifying_them() {
        let (library, bridge, item) = fixture();
        let root = tempfile::tempdir().unwrap();
        let path = files::directory(root.path()).unwrap().join("course.zip");
        std::fs::write(&path, b"1234").unwrap();
        let id = offer(&bridge, &item);
        bridge.decide(&id, true).unwrap();
        assert_eq!(
            bridge
                .message(
                    &id,
                    Request::Update {
                        received: 8,
                        total: Some(8),
                        paused: false,
                        outcome: Outcome::Complete,
                        path: Some(path.clone()),
                        size: Some(8),
                    }
                )
                .unwrap()
                .0,
            Reply::Done
        );
        assert_eq!(library.job(&id).unwrap().state, JobState::Failed);
        assert_eq!(std::fs::read(path).unwrap(), b"1234");
    }
}
