#[cfg(windows)]
pub mod setup;
#[cfg(windows)]
pub mod transport;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use tauri::State;
use url::Url;

use crate::{
    fault::{Fault, Result},
    library::{Library, new_id},
    link::{Link, is_http, safe_character},
    transfers::{End, Job, JobState, Priority, Progress, Session, Takeover, Transfers, files},
};

const ARM_TIMEOUT: Duration = Duration::from_secs(180);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(90);
const VALIDATE_TIMEOUT: Duration = Duration::from_secs(30);
const COOKIE_LIMIT: usize = 16 * 1024;
const AGENT_LIMIT: usize = 512;

pub struct BrowserState(pub Result<Arc<Browser>>);

pub struct Browser {
    library: Arc<Library>,
    transfers: Result<Arc<Transfers>>,
    capture: Mutex<Option<Capture>>,
    /// The companion has reached this Stow session at least once.
    seen: std::sync::atomic::AtomicBool,
}

struct Capture {
    id: String,
    item_id: String,
    label: String,
    origin: Url,
    deadline: Instant,
    stage: Stage,
    /// User-requested file name and queue priority chosen at the prompt.
    name: Option<String>,
    priority: Priority,
}

struct Offer {
    prompt: Prompt,
    progress: Progress,
    controls: u8,
    origin: Url,
}

enum Stage {
    Armed,
    Reserved,
    Offered(Offer),
    /// Protocol v2: the user accepted; the extension sends the transfer next.
    Sending(Offer),
    /// Protocol v2: the engine is validating the transferred URL in the
    /// background; a later poll learns the outcome.
    Validating(Offer),
    /// Protocol v2: Stow adopted the download; the next poll releases the
    /// browser's copy, then the capture is cleared.
    Released,
    Tracking {
        progress: Progress,
        paused: bool,
        stop: Option<JobState>,
        /// Protocol v2: the extension understands pause/run tracking control.
        controls: bool,
        want_pause: bool,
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
        #[serde(default)]
        controls: u8,
    },
    Poll,
    Transfer {
        url: String,
        referrer: Option<String>,
        #[serde(rename = "userAgent")]
        user_agent: String,
        cookie: String,
    },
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
    Send,
    Release,
    Pause,
}

impl Browser {
    pub fn new(library: Arc<Library>, transfers: Result<Arc<Transfers>>) -> Arc<Self> {
        Arc::new(Self {
            library,
            transfers,
            capture: Mutex::new(None),
            seen: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub fn mark_seen(&self) {
        self.seen.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn extension_seen(&self) -> bool {
        self.seen.load(std::sync::atomic::Ordering::Relaxed)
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
            name: None,
            priority: Priority::Normal,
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

    fn message(self: &Arc<Self>, id: &str, request: Request) -> Result<(Reply, Option<Prompt>)> {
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
                    controls,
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
                entry.stage = Stage::Offered(Offer {
                    prompt: prompt.clone(),
                    progress,
                    controls,
                    origin,
                });
                return Ok((Reply::Wait, Some(prompt)));
            }
            (Stage::Offered(..), Request::Poll) => Reply::Wait,
            (Stage::Sending(..), Request::Poll) => Reply::Send,
            (Stage::Validating(..), Request::Poll) => Reply::Wait,
            (Stage::Released, Request::Poll) => {
                *capture = None;
                Reply::Release
            }
            (
                Stage::Sending(offer),
                Request::Transfer {
                    url,
                    referrer,
                    user_agent,
                    cookie,
                },
            ) => {
                let session =
                    session_request(offer, &url, referrer.as_deref(), &user_agent, &cookie)
                        .filter(|_| self.transfers.is_ok());
                match session {
                    Some((target, session)) => {
                        entry.deadline = Instant::now() + VALIDATE_TIMEOUT + PROMPT_TIMEOUT;
                        entry.stage = Stage::Validating(Offer {
                            prompt: offer.prompt.clone(),
                            progress: offer.progress,
                            controls: offer.controls,
                            origin: offer.origin.clone(),
                        });
                        self.validate(id.to_owned(), target, session);
                        Reply::Wait
                    }
                    None => {
                        self.fallback(id, entry)?;
                        Reply::Wait
                    }
                }
            }
            (
                Stage::Tracking {
                    stop,
                    controls,
                    want_pause,
                    ..
                },
                Request::Poll,
            ) => control(*stop, *controls && *want_pause),
            (
                Stage::Tracking {
                    progress: current,
                    paused: is_paused,
                    stop,
                    controls,
                    want_pause,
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
                    control(*stop, *controls && *want_pause)
                } else {
                    let file = match outcome {
                        Outcome::Complete => {
                            path.as_deref().and_then(|path| completed_file(path, size))
                        }
                        _ => None,
                    };
                    // A name chosen at the prompt applies to the completed
                    // file in place; on any collision/failure the browser's
                    // own name stays.
                    let file = file.map(|file| {
                        let name = entry.name.as_deref().map(files::safe_filename);
                        let Some(name) = name.filter(|name| !name.is_empty()) else {
                            return file;
                        };
                        if file.path.file_name().and_then(|name| name.to_str()) == Some(&name) {
                            return file;
                        }
                        let directory = match file.path.parent() {
                            Some(directory) => directory.to_owned(),
                            None => return file,
                        };
                        match files::relocate(&file.path, &directory, &name) {
                            Ok(path) => files::Published {
                                path,
                                bytes: file.bytes,
                            },
                            Err(_) => file,
                        }
                    });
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
                        resumable: false,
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

    /// Validation failed or the transfer was refused: keep tracking the
    /// browser's own download instead, with pause control if the companion
    /// speaks protocol v2.
    fn fallback(&self, id: &str, entry: &mut Capture) -> Result<()> {
        let offer = match &entry.stage {
            Stage::Sending(offer) | Stage::Validating(offer) => offer,
            _ => return Err(Fault::JOB_STATE),
        };
        self.library.begin_browser_job(
            id,
            &entry.item_id,
            &offer.prompt.host,
            offer.progress,
            entry.priority,
        )?;
        entry.stage = Stage::Tracking {
            progress: offer.progress,
            paused: false,
            stop: None,
            controls: true,
            want_pause: false,
        };
        Ok(())
    }

    fn validate(self: &Arc<Self>, id: String, url: Url, session: Arc<Session>) {
        let Ok(transfers) = &self.transfers else {
            return;
        };
        let transfers = Arc::clone(transfers);
        let bridge = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            let takeover =
                tokio::time::timeout(VALIDATE_TIMEOUT, transfers.open_takeover(&url, &session))
                    .await
                    .ok()
                    .and_then(std::result::Result::ok);
            bridge.takeover_result(&id, takeover, session);
        });
    }

    fn takeover_result(&self, id: &str, takeover: Option<Takeover>, session: Arc<Session>) {
        let Ok(mut capture) = self.lock() else {
            return;
        };
        let Some(entry) = capture.as_mut().filter(|entry| entry.id == id) else {
            return;
        };
        let Stage::Validating(offer) = &entry.stage else {
            return;
        };
        let adopted = takeover.is_some_and(|takeover| {
            self.transfers.as_ref().is_ok_and(|transfers| {
                transfers
                    .adopt(
                        id,
                        &entry.item_id,
                        &offer.prompt.host,
                        session,
                        takeover,
                        entry.name.clone(),
                        entry.priority,
                    )
                    .is_ok()
            })
        });
        if adopted {
            entry.stage = Stage::Released;
        } else if self.fallback(id, entry).is_err() {
            *capture = None;
        }
    }

    fn decide(
        &self,
        id: &str,
        accept: bool,
        filename: Option<String>,
        priority: Option<Priority>,
    ) -> Result<()> {
        let mut capture = self.lock()?;
        let entry = capture
            .as_mut()
            .filter(|entry| entry.id == id && Instant::now() < entry.deadline)
            .ok_or(Fault::JOB_STATE)?;
        let Stage::Offered(offer) = &entry.stage else {
            return Err(Fault::JOB_STATE);
        };
        if !accept {
            *capture = None;
            return Ok(());
        }
        entry.name = filename;
        entry.priority = priority.unwrap_or(Priority::Normal);
        if offer.controls >= 2 {
            entry.deadline = Instant::now() + VALIDATE_TIMEOUT + PROMPT_TIMEOUT;
            entry.stage = Stage::Sending(Offer {
                prompt: offer.prompt.clone(),
                progress: offer.progress,
                controls: offer.controls,
                origin: offer.origin.clone(),
            });
        } else {
            self.library.begin_browser_job(
                id,
                &entry.item_id,
                &offer.prompt.host,
                offer.progress,
                entry.priority,
            )?;
            entry.stage = Stage::Tracking {
                progress: offer.progress,
                paused: false,
                stop: None,
                controls: false,
                want_pause: false,
            };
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
                progress,
                paused,
                stop,
                controls,
                want_pause,
            } = entry.stage
            && let Some(job) = jobs
                .iter_mut()
                .find(|job| job.id == entry.id && job.state == JobState::Downloading)
        {
            job.downloaded_bytes = progress.downloaded;
            job.total_bytes = progress.total;
            job.can_pause = controls && !paused && stop.is_none();
            job.can_resume = controls && want_pause;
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

    fn set_pause(&self, id: Option<&str>, want: bool) -> Result<bool> {
        let mut capture = self.lock()?;
        Ok(capture
            .as_mut()
            .filter(|entry| id.is_none_or(|id| entry.id == id))
            .is_some_and(|entry| match &mut entry.stage {
                Stage::Tracking {
                    controls: true,
                    want_pause,
                    ..
                } => {
                    *want_pause = want;
                    true
                }
                _ => false,
            }))
    }

    pub fn pause(&self, id: &str) -> Result<bool> {
        self.set_pause(Some(id), true)
    }

    pub fn resume(&self, id: &str) -> Result<bool> {
        self.set_pause(Some(id), false)
    }

    pub fn pause_tracked(&self) -> Result<bool> {
        self.set_pause(None, true)
    }

    pub fn resume_tracked(&self) -> Result<bool> {
        self.set_pause(None, false)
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

fn control(stop: Option<JobState>, want_pause: bool) -> Reply {
    if stop.is_some() {
        Reply::Cancel
    } else if want_pause {
        Reply::Pause
    } else {
        Reply::Run
    }
}

/// Build the request session for a protocol v2 takeover. Anything invalid —
/// wrong origin, oversized or unencodable headers — means no takeover; the
/// caller falls back to tracking the browser download.
fn session_request(
    offer: &Offer,
    url: &str,
    referrer: Option<&str>,
    user_agent: &str,
    cookie: &str,
) -> Option<(Url, Arc<Session>)> {
    let link = Link::parse(url).ok()?;
    if link.parsed.origin() != offer.origin.origin() {
        return None;
    }
    let cookie = if cookie.is_empty() {
        None
    } else {
        if cookie.len() > COOKIE_LIMIT {
            return None;
        }
        let mut value = HeaderValue::from_str(cookie).ok()?;
        value.set_sensitive(true);
        Some(value)
    };
    let user_agent = if user_agent.is_empty() {
        None
    } else {
        if user_agent.chars().count() > AGENT_LIMIT {
            return None;
        }
        Some(HeaderValue::from_str(user_agent).ok()?)
    };
    let referer = match referrer {
        None => None,
        Some(value) => {
            let origin = parse_origin(value)?;
            Some(HeaderValue::from_str(&origin.origin().ascii_serialization()).ok()?)
        }
    };
    let cookie_host = link.parsed.host_str().map(str::to_owned);
    Some((
        link.parsed,
        Arc::new(Session {
            cookie_host,
            cookie,
            user_agent,
            referer,
        }),
    ))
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
        resumable: false,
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
    filename: Option<String>,
    priority: Option<Priority>,
) -> Result<()> {
    state
        .0
        .as_ref()
        .map_err(|error| *error)?
        .decide(&id, accept, filename, priority)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfers::{
        Intent, Priority, Source,
        testkit::{dribble, payload, read_request, wait_job},
    };
    use std::{io::Write, net::TcpListener};

    const DRIVE_ITEM: &str = "https://drive.usercontent.google.com/download?id=fixture";
    const DRIVE_CLAIM: &str = "https://drive.google.com";
    const DRIVE_ORIGIN: &str = "https://drive.usercontent.google.com";

    struct Fixture {
        library: Arc<Library>,
        bridge: Arc<Browser>,
        transfers: Arc<Transfers>,
        item: String,
    }

    fn fixture() -> Fixture {
        fixture_with(DRIVE_ITEM, "Course archive")
    }

    fn fixture_with(url: &str, label: &str) -> Fixture {
        let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
        let batch = library.create_batch().unwrap();
        let item = library.add_item(&batch.id, url, label, false).unwrap();
        let root = tempfile::tempdir().unwrap().keep();
        let transfers = Transfers::open(Arc::clone(&library), Some(root)).unwrap();
        Fixture {
            library: Arc::clone(&library),
            bridge: Browser::new(library, Ok(Arc::clone(&transfers))),
            transfers,
            item: item.id,
        }
    }

    fn offer(bridge: &Arc<Browser>, item: &str) -> String {
        offer_at(bridge, item, DRIVE_CLAIM, DRIVE_ORIGIN, 0)
    }

    fn offer_at(
        bridge: &Arc<Browser>,
        item: &str,
        claim: &str,
        origin: &str,
        controls: u8,
    ) -> String {
        let (id, _) = bridge.arm(item).unwrap();
        assert_eq!(bridge.claim(&[claim.to_owned()]).unwrap(), Some(id.clone()));
        assert_eq!(
            bridge
                .message(
                    &id,
                    Request::Offer {
                        origin: origin.to_owned(),
                        filename: "course.zip".to_owned(),
                        received: 4,
                        total: Some(8),
                        finished: false,
                        controls,
                    }
                )
                .unwrap()
                .0,
            Reply::Wait
        );
        id
    }

    /// Accept a protocol v2 prompt and send the transfer; returns the first
    /// non-wait poll reply (Release on adoption, Run on fallback).
    fn transfer(bridge: &Arc<Browser>, id: &str, url: &str, cookie: &str) -> Reply {
        bridge.decide(id, true, None, None).unwrap();
        assert_eq!(bridge.message(id, Request::Poll).unwrap().0, Reply::Send);
        assert_eq!(
            bridge
                .message(
                    id,
                    Request::Transfer {
                        url: url.to_owned(),
                        referrer: None,
                        user_agent: "fixture-agent/1.0".to_owned(),
                        cookie: cookie.to_owned(),
                    }
                )
                .unwrap()
                .0,
            Reply::Wait
        );
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match bridge.message(id, Request::Poll).unwrap().0 {
                        Reply::Wait => tokio::time::sleep(Duration::from_millis(10)).await,
                        reply => return reply,
                    }
                }
            })
            .await
            .expect("timed out waiting for takeover validation")
        })
    }

    #[test]
    fn offers_are_one_shot_and_declining_does_not_create_a_job() {
        let Fixture {
            library,
            bridge,
            item,
            ..
        } = fixture();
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
        bridge.decide(&id, false, None, None).unwrap();
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Leave);
        assert!(library.jobs().unwrap().is_empty());
    }

    #[test]
    fn accepted_handoff_blocks_duplicate_jobs_and_records_disconnect() {
        let Fixture {
            library,
            bridge,
            item,
            ..
        } = fixture();
        let id = offer(&bridge, &item);
        bridge.decide(&id, true, None, None).unwrap();
        let root = tempfile::tempdir().unwrap();
        assert!(
            library
                .enqueue(
                    None,
                    &[item],
                    Intent::Start,
                    root.path(),
                    Priority::Normal,
                    8
                )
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
        let Fixture {
            library,
            bridge,
            item,
            ..
        } = fixture();
        let root = tempfile::tempdir().unwrap();
        let path = files::directory(root.path()).unwrap().join("course.zip");
        std::fs::write(&path, b"1234").unwrap();
        let id = offer(&bridge, &item);
        bridge.decide(&id, true, None, None).unwrap();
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

    /// First request must carry the takeover cookie; dribbles so the test can
    /// pause, then serves the remainder on a Range request which must carry
    /// the same cookie.
    fn cookie_server() -> (std::net::SocketAddr, Vec<u8>, std::thread::JoinHandle<()>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let body = payload(96 * 1024);
        let fixture_body = body.clone();
        let fixture = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            let request = read_request(&connection);
            assert!(request.line.starts_with("GET /file "));
            assert_eq!(request.header("cookie"), Some("session=fixture-token"));
            assert_eq!(request.header("user-agent"), Some("fixture-agent/1.0"));
            connection
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\n\r\n",
                        fixture_body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            dribble(&mut connection, &fixture_body, 8 * 1024);
            let (mut resumed, _) = server.accept().unwrap();
            let request = read_request(&resumed);
            assert_eq!(request.header("cookie"), Some("session=fixture-token"));
            assert_eq!(request.header("if-range"), Some("\"v1\""));
            let range = request.header("range").unwrap();
            let offset: usize = range["bytes=".len()..range.len() - 1].parse().unwrap();
            assert!(offset > 0);
            resumed
                .write_all(
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\n\r\n",
                        fixture_body.len() - offset,
                        offset,
                        fixture_body.len() - 1,
                        fixture_body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            resumed.write_all(&fixture_body[offset..]).unwrap();
        });
        (address, body, fixture)
    }

    #[test]
    fn takeover_completes_with_session_cookies_and_range_resume() {
        let (address, body, fixture) = cookie_server();
        let origin = format!("http://{address}");
        let Fixture {
            library,
            bridge,
            transfers,
            item,
            ..
        } = fixture_with(&format!("{origin}/confirm"), "Course file");
        let id = offer_at(&bridge, &item, &origin, &origin, 2);
        assert_eq!(
            transfer(
                &bridge,
                &id,
                &format!("{origin}/file"),
                "session=fixture-token"
            ),
            Reply::Release
        );
        // The adopted job is a normal http job — pausable, not browser-tracked.
        let running = wait_job(&transfers, |job| {
            job.state == JobState::Downloading && job.downloaded_bytes >= 8 * 1024
        });
        assert_eq!(running.source, Source::Http);
        assert!(running.can_pause);
        transfers.pause(&running.id).unwrap();
        let paused = wait_job(&transfers, |job| job.state == JobState::Paused);
        assert!(paused.resumable);
        assert!(paused.can_resume);
        transfers.resume(&paused.id).unwrap();
        let done = wait_job(&transfers, |job| job.state == JobState::Completed);
        fixture.join().unwrap();
        assert_eq!(std::fs::read(done.path().unwrap()).unwrap(), body);
        assert_eq!(library.jobs().unwrap().len(), 1);
        #[cfg(windows)]
        assert!(
            library.load_item_session(&item).unwrap().is_some(),
            "a successful takeover should save the session"
        );
    }

    #[test]
    fn an_html_takeover_target_falls_back_to_browser_tracking() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let fixture = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            let _ = read_request(&connection);
            connection
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 16\r\n\r\n<html>login pg</html>",
                )
                .unwrap();
        });
        let origin = format!("http://{address}");
        let Fixture {
            library,
            bridge,
            item,
            ..
        } = fixture_with(&format!("{origin}/confirm"), "Course file");
        let id = offer_at(&bridge, &item, &origin, &origin, 2);
        assert_eq!(
            transfer(&bridge, &id, &format!("{origin}/page"), ""),
            Reply::Run
        );
        fixture.join().unwrap();
        // Fallback created exactly one browser job; no http row was left behind.
        let mut jobs = library.jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].id, id);
        assert_eq!(jobs[0].source, Source::Browser);
        // Browser-tracked pause/resume through the poll loop.
        assert!(bridge.pause(&id).unwrap());
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Pause);
        bridge.update_jobs(&mut jobs);
        assert!(jobs[0].can_resume);
        assert!(bridge.resume(&id).unwrap());
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Run);
        bridge.update_jobs(&mut jobs);
        assert!(jobs[0].can_pause);
        assert!(!jobs[0].can_resume);
    }

    #[test]
    fn a_transfer_from_another_origin_falls_back() {
        let origin = "https://drive.usercontent.google.com";
        let Fixture {
            library,
            bridge,
            item,
            ..
        } = fixture_with(DRIVE_ITEM, "Course archive");
        let id = offer_at(&bridge, &item, DRIVE_CLAIM, origin, 2);
        bridge.decide(&id, true, None, None).unwrap();
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Send);
        assert_eq!(
            bridge
                .message(
                    &id,
                    Request::Transfer {
                        url: "https://example.invalid/file".to_owned(),
                        referrer: None,
                        user_agent: "fixture-agent/1.0".to_owned(),
                        cookie: String::new(),
                    }
                )
                .unwrap()
                .0,
            Reply::Wait
        );
        // Validation rejects the origin mismatch without contacting it.
        assert_eq!(bridge.message(&id, Request::Poll).unwrap().0, Reply::Run);
        let job = library.job(&id).unwrap();
        assert_eq!(job.source, Source::Browser);
    }

    #[test]
    fn an_adopted_takeover_starts_while_the_queue_is_full() {
        // Slow fixture holding the one allowed concurrency slot.
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let holder_address = server.local_addr().unwrap();
        let holder_body = payload(256 * 1024);
        let holder = std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            let _ = read_request(&connection);
            connection
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n\r\n",
                        holder_body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            dribble(&mut connection, &holder_body, 4 * 1024);
        });
        let (address, _body, _fixture) = cookie_server();
        let origin = format!("http://{address}");
        let Fixture {
            library,
            bridge,
            transfers,
            item,
            ..
        } = fixture_with(&format!("{origin}/confirm"), "Course file");
        transfers.update_concurrency(1).unwrap();
        let batch = library.batches().unwrap().remove(0).id;
        let queued = library
            .add_item(
                &batch,
                &format!("http://{holder_address}/slow"),
                "Slow",
                false,
            )
            .unwrap()
            .id;
        transfers
            .enqueue(
                None,
                std::slice::from_ref(&queued),
                Intent::Start,
                Priority::Normal,
            )
            .unwrap();
        wait_job(&transfers, |job| job.state == JobState::Downloading);
        // With concurrency 1 occupied, the takeover still starts immediately.
        let id = offer_at(&bridge, &item, &origin, &origin, 2);
        assert_eq!(
            transfer(
                &bridge,
                &id,
                &format!("{origin}/file"),
                "session=fixture-token"
            ),
            Reply::Release
        );
        let downloading = wait_job(&transfers, |job| job.id == id && job.downloaded_bytes > 0);
        assert_eq!(downloading.state, JobState::Downloading);
        let _ = transfers.cancel(&downloading.id);
        let _ = transfers.cancel(&queued);
        holder.join().unwrap();
    }
}
