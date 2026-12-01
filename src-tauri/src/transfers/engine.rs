use std::{
    collections::VecDeque,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use percent_encoding::percent_decode_str;
use reqwest::{
    Client, Response, StatusCode,
    header::{self, HeaderMap, HeaderValue},
    redirect,
};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, task::JoinSet};
use url::Url;

use crate::{
    fault::{Fault, Result},
    link::{Link, is_http},
    resolvers::Resolver,
};

use super::{
    files::{self, Output, Published},
    throttle::Throttle,
};

/// Segment the response only when all of these hold: known size at least
/// 2 MiB, byte ranges with a resume validator, and more than one requested
/// connection.
const SEGMENT_MIN_TOTAL: u64 = 2 * 1024 * 1024;
const SEGMENT_MIN_PART: u64 = 1024 * 1024;
const STEAL_MIN: u64 = 512 * 1024;
const MAX_RESOLVE_HOPS: u8 = 2;
const HTML_LIMIT: usize = 2 * 1024 * 1024;
#[cfg(not(test))]
const BACKOFF: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
#[cfg(test)]
const BACKOFF: [Duration; 3] = [Duration::from_millis(10); 3];

/// A dropped or stalled transfer reconnects on its own this many times in a
/// row, waiting longer each time (about eight minutes in all), before it
/// fails. Any progress resets the count. Like IDM and aria2, the job keeps
/// its downloaded bytes either way, so a later Resume continues.
pub(crate) const RETRY_LIMIT: u8 = 12;
#[cfg(not(test))]
const RETRY_DELAYS: [Duration; 6] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
#[cfg(test)]
const RETRY_DELAYS: [Duration; 6] = [Duration::from_millis(20); 6];
/// How often a running transfer records how far it got, so a crash or
/// power loss still resumes from close to where it stopped.
#[cfg(not(test))]
const SAVE_INTERVAL: Duration = Duration::from_secs(5);
#[cfg(test)]
const SAVE_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Run,
    Pause,
    Cancel,
    Interrupt,
}

#[derive(Clone, Copy, Default)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub resumable: bool,
}

const SPEED_WINDOW: Duration = Duration::from_secs(2);
/// Progress arrives per network chunk (thousands per second across many
/// connections); one speed sample per interval is plenty.
const SAMPLE_INTERVAL: Duration = Duration::from_millis(100);

/// Shared progress plus a rolling window of byte samples used to estimate the
/// current transfer rate.
pub struct Meter {
    progress: Progress,
    samples: VecDeque<(Instant, u64)>,
    retry: Option<Retrying>,
}

/// A transfer waiting to reconnect after a dropped or stalled connection.
#[derive(Clone, Copy)]
pub struct Retrying {
    pub attempt: u8,
    pub limit: u8,
    pub at: Instant,
}

impl Meter {
    pub(crate) fn new(progress: Progress) -> Self {
        let mut samples = VecDeque::new();
        samples.push_back((Instant::now(), progress.downloaded));
        Self {
            progress,
            samples,
            retry: None,
        }
    }

    pub(crate) fn retrying(&self) -> Option<Retrying> {
        self.retry
    }

    fn update(&mut self, progress: Progress) {
        self.progress = progress;
        let now = Instant::now();
        if self.samples.back().is_some_and(|(at, bytes)| {
            *bytes == progress.downloaded || now.duration_since(*at) < SAMPLE_INTERVAL
        }) {
            return;
        }
        self.prune(now);
        self.samples.push_back((now, progress.downloaded));
    }

    pub(crate) fn inspect(&mut self) -> (Progress, u64) {
        let now = Instant::now();
        self.prune(now);
        let speed = match (self.samples.front(), self.samples.back()) {
            (Some((start, from)), Some((end, to))) if end > start && to > from => {
                (*to - *from) as f64 / end.duration_since(*start).as_secs_f64()
            }
            _ => 0.0,
        };
        (self.progress, speed as u64)
    }

    fn prune(&mut self, now: Instant) {
        while self
            .samples
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > SPEED_WINDOW)
        {
            self.samples.pop_front();
        }
    }
}

/// In-memory request headers handed over by the browser companion for a
/// user-confirmed takeover. Never persisted or logged.
pub struct Session {
    /// Host the cookies were captured for (the confirmed URL's host): Cookie
    /// is sent only to that exact host, never to the original link or
    /// resolver targets on other hosts. UA/Referer still apply everywhere.
    pub(crate) cookie_host: Option<String>,
    pub(crate) cookie: Option<HeaderValue>,
    pub(crate) user_agent: Option<HeaderValue>,
    pub(crate) referer: Option<HeaderValue>,
}

fn apply_session(
    request: reqwest::RequestBuilder,
    session: Option<&Session>,
    url: &Url,
) -> reqwest::RequestBuilder {
    let Some(session) = session else {
        return request;
    };
    let mut request = request;
    if let (Some(cookie), Some(expected)) = (&session.cookie, &session.cookie_host)
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case(expected))
    {
        request = request.header(header::COOKIE, cookie.clone());
    }
    if let Some(agent) = &session.user_agent {
        request = request.header(header::USER_AGENT, agent.clone());
    }
    if let Some(referer) = &session.referer {
        request = request.header(header::REFERER, referer.clone());
    }
    request
}

#[derive(Clone)]
enum Validator {
    ETag(HeaderValue),
    LastModified(HeaderValue),
}

impl Validator {
    fn value(&self) -> &HeaderValue {
        match self {
            Self::ETag(value) | Self::LastModified(value) => value,
        }
    }

    fn matches(&self, response: &Response) -> bool {
        let key = match self {
            Self::ETag(_) => header::ETAG,
            Self::LastModified(_) => header::LAST_MODIFIED,
        };
        response.headers().get(key) == Some(self.value())
    }
}

/// One range of the file owned by at most one connection at a time.
/// `position` advances as bytes are written; `end` may shrink when another
/// connection steals this segment's tail.
#[derive(Clone, Copy)]
struct Segment {
    start: u64,
    end: u64,
    position: u64,
    held: bool,
}

/// The shared segment table, file handle, and byte counter for a segmented
/// transfer. Kept inside the Partial so a paused segmented download resumes
/// exactly where each connection stopped.
struct Segments {
    table: Mutex<Vec<Segment>>,
    file: std::fs::File,
    downloaded: AtomicU64,
    total: u64,
}

impl Segments {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Segment>> {
        self.table.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn bounds(&self, index: usize) -> (u64, u64) {
        let table = self.lock();
        let segment = table[index];
        (segment.position, segment.end)
    }

    /// Record bytes written at this segment's position. Another connection
    /// may have taken the segment's tail (or the primary absorbed it) while
    /// the write was in flight; bytes past the current end belong to that
    /// connection, which writes the same bytes, so only the part up to the
    /// end counts and the position never passes the end.
    fn advance(&self, index: usize, bytes: u64) {
        let mut table = self.lock();
        let segment = &mut table[index];
        let counted = bytes.min(segment.end.saturating_sub(segment.position));
        segment.position += counted;
        drop(table);
        self.downloaded.fetch_add(counted, Ordering::Relaxed);
    }

    fn downloaded(&self) -> u64 {
        self.downloaded.load(Ordering::Relaxed)
    }

    fn complete(&self) -> bool {
        self.lock()
            .iter()
            .all(|segment| segment.position >= segment.end)
    }

    /// Unhold everything: used when resuming so every unfinished segment can
    /// be reopened, and by the initial split so workers can claim segments.
    fn release_all(&self) {
        for segment in self.lock().iter_mut() {
            segment.held = false;
        }
    }

    /// Claim the next piece of work: the first unheld unfinished segment, or
    /// the second half of the largest segment still being fetched when its
    /// remaining span is at least 2×512 KiB. None when nothing is claimable.
    fn acquire(&self) -> Option<(usize, u64, u64)> {
        let mut table = self.lock();
        if let Some((index, segment)) = table
            .iter_mut()
            .enumerate()
            .find(|(_, segment)| !segment.held && segment.position < segment.end)
        {
            segment.held = true;
            return Some((index, segment.position, segment.end));
        }
        let donor = table
            .iter()
            .enumerate()
            .filter(|(_, segment)| segment.end.saturating_sub(segment.position) >= 2 * STEAL_MIN)
            .max_by_key(|(_, segment)| segment.end.saturating_sub(segment.position))
            .map(|(index, _)| index)?;
        let donor = &mut table[donor];
        let mid = donor.position + (donor.end - donor.position) / 2;
        let end = donor.end;
        donor.end = mid;
        table.push(Segment {
            start: mid,
            end,
            position: mid,
            held: true,
        });
        let index = table.len() - 1;
        Some((index, mid, end))
    }

    /// Give a segment back to the pool after a connection failure.
    fn release(&self, index: usize) {
        self.lock()[index].held = false;
    }

    /// The primary (200-response) connection only: extend this segment's end
    /// over the next contiguous segment when that segment has never written
    /// a byte, so a refused extra connection still completes the file. The
    /// segment may still be held by a retrying worker: once absorbed its
    /// position marks it done and that worker moves on without writing.
    fn absorb_next(&self, index: usize) -> bool {
        let mut table = self.lock();
        let end = table[index].end;
        let Some(next) = table
            .iter()
            .position(|segment| segment.start == end && segment.position == segment.start)
        else {
            return false;
        };
        table[index].end = table[next].end;
        table[next].position = table[next].end;
        true
    }
}

/// Rename slot shared between the queue, the engine task, and publish: the
/// UI can set or change the requested file name until publish.
pub(crate) type Rename = Arc<Mutex<Option<String>>>;

/// What a running job needs beyond its row: optional browser session
/// headers, a saved final URL to try first, the requested connection count,
/// and the rename slot.
pub(crate) struct Request {
    pub(crate) url: String,
    pub(crate) session_url: Option<String>,
    pub(crate) session: Option<Arc<Session>>,
    pub(crate) connections: u8,
    pub(crate) rename: Rename,
    /// Records resume checkpoints while the transfer runs; None for
    /// transfers whose address may not be stored.
    pub(crate) saver: Option<Saver>,
}

pub(crate) type Saver = Arc<dyn Fn(&Checkpoint) + Send + Sync>;

/// Everything needed to resume a partial download after Stow restarts: the
/// kept partial file, the confirmed file URL and validator, and how far each
/// range got. Bytes are recorded only after they were flushed to disk.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub(crate) struct Checkpoint {
    pub(crate) part: PathBuf,
    pub(crate) filename: String,
    pub(crate) url: String,
    pub(crate) validator: SavedValidator,
    pub(crate) total: u64,
    pub(crate) downloaded: u64,
    pub(crate) sparse: bool,
    /// start, end, position of every range of a segmented download.
    pub(crate) segments: Option<Vec<[u64; 3]>>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum SavedValidator {
    Etag(String),
    LastModified(String),
}

pub struct Partial {
    // Declared before `output` so the shared segment handle drops before the
    // temporary file is removed on Windows.
    segments: Option<Arc<Segments>>,
    output: Output,
    downloaded: u64,
    total: Option<u64>,
    validator: Option<Validator>,
    url: Url,
    rename: Option<Rename>,
}

impl Partial {
    /// A resume checkpoint, when this partial can resume at all.
    pub(crate) fn checkpoint(&self) -> Option<Checkpoint> {
        if !self.progress().resumable {
            return None;
        }
        let validator = self.validator.as_ref()?;
        let text = validator.value().to_str().ok()?.to_owned();
        let validator = match validator {
            Validator::ETag(_) => SavedValidator::Etag(text),
            Validator::LastModified(_) => SavedValidator::LastModified(text),
        };
        let (downloaded, segments) = match &self.segments {
            Some(shared) => {
                let table: Vec<[u64; 3]> = shared
                    .lock()
                    .iter()
                    .map(|segment| [segment.start, segment.end, segment.position])
                    .collect();
                let downloaded = table
                    .iter()
                    .map(|[start, _, position]| position - start)
                    .sum();
                (downloaded, Some(table))
            }
            None => (self.downloaded, None),
        };
        Some(Checkpoint {
            part: self.output.part_path().to_owned(),
            filename: self.output.filename().to_owned(),
            url: self.url.to_string(),
            validator,
            total: self.total?,
            downloaded,
            sparse: self.output.sparse(),
            segments,
        })
    }

    /// Reopen a partial file from its checkpoint. Bytes past the recorded
    /// progress are dropped; a missing or resized file can't resume.
    pub(crate) fn restore(root: &Path, checkpoint: &Checkpoint) -> Result<Self> {
        let output = Output::reopen(
            root,
            &checkpoint.part,
            &checkpoint.filename,
            checkpoint.sparse,
        )?;
        let url = Url::parse(&checkpoint.url).map_err(|_| Fault::PARTIAL_MISSING)?;
        let validator = match &checkpoint.validator {
            SavedValidator::Etag(value) => HeaderValue::from_str(value).map(Validator::ETag),
            SavedValidator::LastModified(value) => {
                HeaderValue::from_str(value).map(Validator::LastModified)
            }
        }
        .map_err(|_| Fault::PARTIAL_MISSING)?;
        let total = checkpoint.total;
        let length = output.len()?;
        let (segments, downloaded) = match &checkpoint.segments {
            Some(table) => {
                let valid = length == total
                    && !table.is_empty()
                    && table.iter().all(|&[start, end, position]| {
                        start <= position && position <= end && end <= total
                    });
                if !valid {
                    return Err(Fault::PARTIAL_MISSING);
                }
                let downloaded = table
                    .iter()
                    .map(|[start, _, position]| position - start)
                    .sum();
                let shared = Segments {
                    table: Mutex::new(
                        table
                            .iter()
                            .map(|&[start, end, position]| Segment {
                                start,
                                end,
                                position,
                                held: false,
                            })
                            .collect(),
                    ),
                    file: output.handle()?,
                    downloaded: AtomicU64::new(downloaded),
                    total,
                };
                (Some(Arc::new(shared)), downloaded)
            }
            None => {
                let downloaded = checkpoint.downloaded;
                if downloaded == 0 || downloaded >= total || length < downloaded {
                    return Err(Fault::PARTIAL_MISSING);
                }
                output.truncate(downloaded)?;
                (None, downloaded)
            }
        };
        Ok(Self {
            segments,
            output,
            downloaded,
            total: Some(total),
            validator: Some(validator),
            url,
            rename: None,
        })
    }

    /// Keep the partial file on disk for a later resume.
    pub(crate) fn retain(&mut self) {
        self.output.retain();
    }

    /// Flush written bytes to disk before recording a checkpoint.
    pub(crate) fn sync(&self) -> Result<()> {
        self.output
            .handle()?
            .sync_data()
            .map_err(|_| Fault::STORAGE)
    }

    fn downloaded_total(&self) -> u64 {
        self.segments
            .as_ref()
            .map_or(self.downloaded, |segments| segments.downloaded())
    }

    pub fn progress(&self) -> Progress {
        let downloaded = self.downloaded_total();
        Progress {
            downloaded,
            total: self.total,
            resumable: self.validator.is_some()
                && downloaded > 0
                && self.total.is_some_and(|total| downloaded < total),
        }
    }

    pub fn publish(mut self) -> Result<Published> {
        if let Some(name) = self
            .rename
            .as_ref()
            .and_then(|rename| rename.lock().ok().and_then(|slot| slot.clone()))
        {
            self.output.set_name(&name);
        }
        let downloaded = self.downloaded_total();
        self.output.publish(downloaded)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let count = self.downloaded.saturating_add(bytes.len() as u64);
        if count > self.total.unwrap_or(i64::MAX as u64) {
            return Err(Fault::INCOMPLETE);
        }
        self.output.write_at(self.downloaded, bytes)?;
        self.downloaded = count;
        Ok(())
    }
}

pub enum Outcome {
    Ready(Partial),
    /// A finished file already flushed and moved into place off the queue
    /// lock by `settle` in the transfers module.
    Published(Result<Published>),
    Paused(Partial),
    Restart,
    /// Stopped by a signal, with the partial when it can resume.
    Stopped(Option<Partial>),
    /// Failed, with the partial when it can still resume.
    Error(Fault, Option<Partial>),
}

/// Faults a reconnect may fix: the connection dropped, stalled, or the
/// server was briefly unavailable.
fn transient(fault: Fault) -> bool {
    fault == Fault::NETWORK || fault == Fault::SERVER_BUSY || fault == Fault::INCOMPLETE
}

/// Map a finished attempt to its outcome, keeping the partial file whenever
/// its bytes are still good for a resume.
fn conclude(result: std::result::Result<(), Flow>, partial: Option<Partial>) -> Outcome {
    let resumable = |part: &Partial| part.progress().resumable;
    match result {
        Ok(()) => Outcome::Ready(partial.expect("successful transfer has an output")),
        Err(Flow::Error(error)) => Outcome::Error(
            error,
            partial.filter(|part| {
                resumable(part)
                    && !matches!(
                        error,
                        Fault::RANGE_CHANGED | Fault::PARTIAL_MISSING | Fault::DIRECTORY_CHANGED
                    )
            }),
        ),
        Err(Flow::Stop(Signal::Pause)) => match partial {
            Some(part) if resumable(&part) => Outcome::Paused(part),
            _ => Outcome::Restart,
        },
        Err(Flow::Stop(_)) => Outcome::Stopped(partial.filter(resumable)),
    }
}

/// Flush the partial and record its checkpoint on the blocking pool.
async fn save(partial: &Partial, saver: Option<&Saver>) {
    let Some(saver) = saver else { return };
    let Some(checkpoint) = partial.checkpoint() else {
        return;
    };
    let Ok(file) = partial.output.handle() else {
        return;
    };
    let saver = Arc::clone(saver);
    let _ = tokio::task::spawn_blocking(move || {
        if file.sync_data().is_ok() {
            saver(&checkpoint);
        }
    })
    .await;
}

pub struct Opened {
    pub(crate) response: Response,
    pub(crate) partial: Partial,
}

pub(crate) enum Flow {
    Error(Fault),
    Stop(Signal),
}

impl From<Fault> for Flow {
    fn from(error: Fault) -> Self {
        Self::Error(error)
    }
}

#[derive(Clone)]
pub struct HttpEngine {
    client: Client,
    capture_client: Client,
    range_client: Client,
    resolver: Arc<Resolver>,
}

impl HttpEngine {
    pub fn new() -> Result<Self> {
        Self::with_resolver(Resolver::new())
    }

    #[cfg(test)]
    pub(crate) fn for_test(hosts: Vec<String>) -> Result<Self> {
        Self::with_resolver(Resolver::for_test(hosts))
    }

    fn with_resolver(resolver: Resolver) -> Result<Self> {
        let builder = || {
            Client::builder()
                .no_proxy()
                .referer(false)
                .tcp_nodelay(true)
                .connect_timeout(Duration::from_secs(12))
                .read_timeout(Duration::from_secs(30))
        };
        let follow = |share_pages: bool| {
            redirect::Policy::custom(move |attempt| {
                let url = attempt.url();
                if attempt.previous().len() >= 8
                    || !is_http(url)
                    || (share_pages && is_share_page(url))
                    || (url.scheme() == "http"
                        && attempt
                            .previous()
                            .last()
                            .is_some_and(|old| old.scheme() == "https"))
                {
                    attempt.error("unsupported redirect")
                } else {
                    attempt.follow()
                }
            })
        };
        let client = builder()
            .redirect(follow(true))
            .build()
            .map_err(|_| Fault::ENGINE)?;
        // Browser takeovers target the browser's confirmed final URL, which can
        // legitimately live on a file host that the share-page rule covers.
        let capture_client = builder()
            .redirect(follow(false))
            .build()
            .map_err(|_| Fault::ENGINE)?;
        let range_client = builder()
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|_| Fault::ENGINE)?;
        Ok(Self {
            client,
            capture_client,
            range_client,
            resolver: Arc::new(resolver),
        })
    }

    pub async fn receive(
        &self,
        request: Request,
        root: &Path,
        mut partial: Option<Partial>,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        mut signal: watch::Receiver<Signal>,
    ) -> Outcome {
        let mut failures = 0u8;
        let mut reached = partial.as_ref().map_or(0, Partial::downloaded_total);
        loop {
            let result = self
                .attempt(&request, root, &mut partial, meter, throttle, &mut signal)
                .await;
            let Err(Flow::Error(error)) = result else {
                return conclude(result, partial);
            };
            let downloaded = partial.as_ref().map_or(0, Partial::downloaded_total);
            // Reconnect only when no byte is lost: nothing arrived yet, or the
            // partial can resume. A server without resume support fails
            // instead of silently starting over.
            let keeps_bytes = partial
                .as_ref()
                .is_none_or(|part| part.progress().resumable || downloaded == 0);
            if !transient(error) || !keeps_bytes || *signal.borrow() != Signal::Run {
                return conclude(result, partial);
            }
            if downloaded > reached {
                failures = 0;
                reached = downloaded;
            }
            if failures >= RETRY_LIMIT {
                return conclude(result, partial);
            }
            failures += 1;
            if partial
                .as_ref()
                .is_some_and(|part| !part.progress().resumable)
            {
                partial = None;
            }
            if let Some(part) = &partial {
                save(part, request.saver.as_ref()).await;
            }
            let delay = RETRY_DELAYS[usize::from(failures - 1).min(RETRY_DELAYS.len() - 1)];
            set_retry(
                meter,
                Some(Retrying {
                    attempt: failures,
                    limit: RETRY_LIMIT,
                    at: Instant::now() + delay,
                }),
            );
            let waited = take_or_stop(tokio::time::sleep(delay), &mut signal).await;
            set_retry(meter, None);
            if let Err(flow) = waited {
                return conclude(Err(flow), partial);
            }
        }
    }

    /// One try at the transfer: a saved browser session first when there is
    /// one, then the link itself (or the partial's confirmed file URL).
    async fn attempt(
        &self,
        request: &Request,
        root: &Path,
        partial: &mut Option<Partial>,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        let session = request.session.as_deref();
        let mut result = None;
        // A saved browser session tries its confirmed final URL first, then
        // the saved original link with the same headers. If both return a
        // page or an auth error, the job becomes requires_browser and the
        // caller drops the stale session.
        if partial.is_none()
            && let Some(saved) = request.session_url.as_deref()
            && session.is_some()
        {
            match self
                .stream(saved, root, partial, request, meter, throttle, signal)
                .await
            {
                Err(Flow::Error(Fault::BROWSER | Fault::HTTP_PERMISSION | Fault::HTTP_MISSING)) => {
                    partial.take();
                }
                other => result = Some(other),
            }
        }
        match result {
            Some(result) => result,
            None => {
                self.stream(
                    &request.url,
                    root,
                    partial,
                    request,
                    meter,
                    throttle,
                    signal,
                )
                .await
            }
        }
    }

    /// Open a browser-takeover request. Content checks still apply; the
    /// share-page host rule does not (the browser confirmed this download).
    pub(crate) async fn capture(
        &self,
        url: Url,
        root: &Path,
        session: &Session,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<Opened, Flow> {
        self.open(
            &self.capture_client,
            url,
            root,
            Some(session),
            signal,
            MAX_RESOLVE_HOPS,
            None,
        )
        .await
    }

    /// Continue streaming an already open takeover response.
    pub async fn follow(
        &self,
        opened: Opened,
        request: &Request,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        mut signal: watch::Receiver<Signal>,
    ) -> Outcome {
        let Opened {
            response,
            mut partial,
        } = opened;
        partial.rename = Some(request.rename.clone());
        let result = match self.segment(&mut partial, request.connections) {
            Ok(true) => {
                self.drain_shared(
                    Some(response),
                    &mut partial,
                    request,
                    meter,
                    throttle,
                    &mut signal,
                )
                .await
            }
            Ok(false) => {
                let mut response = response;
                drain(
                    &mut response,
                    &mut partial,
                    meter,
                    throttle,
                    &mut signal,
                    request.saver.as_ref(),
                )
                .await
            }
            Err(flow) => Err(flow),
        };
        match result {
            // A takeover that drops mid-way reconnects like any download.
            Err(Flow::Error(error)) if transient(error) && partial.progress().resumable => {
                let root = partial.output.root().to_path_buf();
                self.receive(
                    Request {
                        url: request.url.clone(),
                        session_url: None,
                        session: request.session.clone(),
                        connections: request.connections,
                        rename: request.rename.clone(),
                        saver: request.saver.clone(),
                    },
                    &root,
                    Some(partial),
                    meter,
                    throttle,
                    signal,
                )
                .await
            }
            result => conclude(result, Some(partial)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream(
        &self,
        original_url: &str,
        root: &Path,
        partial: &mut Option<Partial>,
        request: &Request,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        let link = Link::parse(original_url)?;
        let session = request.session.as_deref();
        let mut url = link.parsed;
        if session.is_none() && is_share_page(&url) {
            // Known share pages get one resolution pass: Drive links rewrite
            // to their download endpoint directly; Drive/MediaFire pages are
            // fetched once and resolved from the returned HTML inside `open`.
            // Anything else is still requires_browser.
            match self.resolver.rewrite(&url) {
                Some(resolved) => url = resolved,
                None if self.resolver.resolvable_page(&url) => {}
                None => return Err(Fault::BROWSER.into()),
            }
        }
        files::verify_directory(root)?;
        let mut opened = if let Some(part) = partial.take() {
            if part.segments.is_some() {
                // Segmented resume: every unfinished segment reopens with a
                // closed range plus If-Range inside drain_shared.
                return self
                    .resume_segmented(part, request, root, partial, meter, throttle, signal)
                    .await;
            }
            let resume = apply_session(
                self.range_client
                    .get(part.url.clone())
                    .header(header::RANGE, format!("bytes={}-", part.downloaded))
                    .header(
                        header::IF_RANGE,
                        part.validator
                            .as_ref()
                            .ok_or(Fault::RANGE_CHANGED)?
                            .value()
                            .clone(),
                    )
                    .header(header::ACCEPT_ENCODING, "identity"),
                session,
                &part.url,
            );
            let response = match request_or_stop(resume.send(), signal).await {
                Ok(response) => response,
                Err(flow) => {
                    *partial = Some(part);
                    return Err(flow);
                }
            };
            if let Err(error) =
                resume_status(&response).and_then(|()| validate_range(&response, &part))
            {
                // Keep the bytes unless the server proved the file changed.
                *partial = Some(part);
                return Err(error.into());
            }
            Opened {
                response,
                partial: part,
            }
        } else {
            self.open(
                &self.client,
                url,
                root,
                session,
                signal,
                MAX_RESOLVE_HOPS,
                Some(&request.rename),
            )
            .await?
        };
        opened.partial.rename = Some(request.rename.clone());
        let segmented = self.segment(&mut opened.partial, request.connections)?;
        let result = if segmented {
            self.drain_shared(
                Some(opened.response),
                &mut opened.partial,
                request,
                meter,
                throttle,
                signal,
            )
            .await
        } else {
            drain(
                &mut opened.response,
                &mut opened.partial,
                meter,
                throttle,
                signal,
                request.saver.as_ref(),
            )
            .await
        };
        *partial = Some(opened.partial);
        result
    }

    /// Resume a paused segmented transfer: reopen every unfinished segment.
    #[allow(clippy::too_many_arguments)]
    async fn resume_segmented(
        &self,
        mut partial: Partial,
        request: &Request,
        root: &Path,
        slot: &mut Option<Partial>,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        files::verify_directory(root)?;
        let Some(shared) = partial.segments.clone() else {
            return Err(Fault::ENGINE.into());
        };
        shared.release_all();
        partial.rename = Some(request.rename.clone());
        let result = self
            .drain_shared(None, &mut partial, request, meter, throttle, signal)
            .await;
        *slot = Some(partial);
        result
    }

    /// Fresh GET with status, content, and sniffing checks; returns the open
    /// response and the freshly written partial. When the response is a web
    /// page on a resolvable provider, up to `hops` resolution passes try to
    /// turn it into the real file URL before giving up as requires_browser.
    #[allow(clippy::too_many_arguments)]
    async fn open(
        &self,
        client: &Client,
        url: Url,
        root: &Path,
        session: Option<&Session>,
        signal: &mut watch::Receiver<Signal>,
        hops: u8,
        rename: Option<&Rename>,
    ) -> std::result::Result<Opened, Flow> {
        let request = apply_session(
            client
                .get(url.clone())
                .header(header::ACCEPT_ENCODING, "identity"),
            session,
            &url,
        );
        let mut response = request_or_stop(request.send(), signal).await?;
        match response.status() {
            StatusCode::OK => (),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(Fault::HTTP_PERMISSION.into());
            }
            StatusCode::NOT_FOUND | StatusCode::GONE => return Err(Fault::HTTP_MISSING.into()),
            status if busy(status) => return Err(Fault::SERVER_BUSY.into()),
            _ => return Err(Fault::HTTP_STATUS.into()),
        }
        let mime = text(response.headers(), header::CONTENT_TYPE)
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if matches!(
            mime.as_str(),
            "text/html" | "application/xhtml+xml" | "application/html"
        ) {
            let body = html_body(&mut response, Vec::new(), signal).await?;
            return self
                .resolve(
                    client, &response, &body, root, session, signal, hops, rename,
                )
                .await;
        }
        if encoded(&response) {
            return Err(Fault::HTTP_ENCODING.into());
        }
        let total = response.content_length();
        if total.is_some_and(|size| size > i64::MAX as u64) {
            return Err(Fault::STORAGE.into());
        }
        let disposition = text(response.headers(), header::CONTENT_DISPOSITION);
        let attachment = disposition
            .split(';')
            .next()
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"));
        let path_name = response
            .url()
            .path_segments()
            .and_then(|mut segments| segments.rfind(|segment| !segment.is_empty()))
            .map(|name| percent_decode_str(name).decode_utf8_lossy().into_owned())
            .unwrap_or_else(|| "download".to_owned());
        let suggested = disposition_filename(disposition).unwrap_or(path_name);
        let suggested = rename
            .and_then(|rename| rename.lock().ok().and_then(|slot| slot.clone()))
            .unwrap_or(suggested);
        let validator = resume_validator(response.headers());
        let mut prefix = Vec::with_capacity(1024);
        let mut remaining = None;
        while prefix.len() < 1024 {
            let Some(chunk) = request_or_stop(response.chunk(), signal).await? else {
                break;
            };
            let sampled = (1024 - prefix.len()).min(chunk.len());
            prefix.extend_from_slice(&chunk[..sampled]);
            if sampled < chunk.len() {
                remaining = Some(chunk.slice(sampled..));
            }
        }
        let has_name = suggested
            .rsplit_once('.')
            .is_some_and(|(_, extension)| !extension.is_empty());
        let unidentified_text =
            (mime.is_empty() || mime == "application/octet-stream" || mime == "application/json")
                && !has_name
                && !attachment
                && std::str::from_utf8(&prefix).is_ok()
                && prefix.iter().all(|&b| b >= b' ' || b.is_ascii_whitespace());
        if looks_like_html(&prefix) || unidentified_text {
            let body = html_body(&mut response, prefix, signal).await?;
            return self
                .resolve(
                    client, &response, &body, root, session, signal, hops, rename,
                )
                .await;
        }
        let mut partial = Partial {
            segments: None,
            output: Output::create(root, &suggested)?,
            downloaded: 0,
            total,
            validator,
            url: response.url().clone(),
            rename: rename.cloned(),
        };
        partial.write(&prefix)?;
        if let Some(bytes) = remaining {
            partial.write(&bytes)?;
        }
        Ok(Opened { response, partial })
    }

    /// One resolution hop: turn a returned HTML page into the file URL, or
    /// report requires_browser. The resolved URL still goes through every
    /// normal open check.
    #[allow(clippy::too_many_arguments)]
    async fn resolve(
        &self,
        client: &Client,
        response: &Response,
        html: &str,
        root: &Path,
        session: Option<&Session>,
        signal: &mut watch::Receiver<Signal>,
        hops: u8,
        rename: Option<&Rename>,
    ) -> std::result::Result<Opened, Flow> {
        if hops == 0 {
            return Err(Fault::BROWSER.into());
        }
        let Some(target) = self.resolver.resolve(response.url(), html) else {
            return Err(Fault::BROWSER.into());
        };
        Box::pin(self.open(client, target, root, session, signal, hops - 1, rename)).await
    }

    /// Decide whether this fresh partial should download over multiple
    /// connections, and if so preallocate the file and build the segment
    /// table: segment 0 covers the already-open 200 response, the rest are
    /// split evenly (never smaller than 1 MiB).
    fn segment(&self, partial: &mut Partial, connections: u8) -> std::result::Result<bool, Flow> {
        if partial.segments.is_some() {
            return Ok(true);
        }
        let Some(total) = partial.total else {
            return Ok(false);
        };
        if connections < 2 || total < SEGMENT_MIN_TOTAL || partial.validator.is_none() {
            return Ok(false);
        }
        let count = (usize::from(connections))
            .min((total / SEGMENT_MIN_PART) as usize)
            .max(1);
        if count < 2 || !partial.output.preallocate(total)? {
            return Ok(false);
        }
        let mut list = Vec::with_capacity(count + 8);
        let step = total / count as u64;
        for index in 0..count {
            let start = index as u64 * step;
            let end = if index == count - 1 {
                total
            } else {
                (index as u64 + 1) * step
            };
            list.push(Segment {
                start,
                end,
                position: if index == 0 {
                    partial.downloaded
                } else {
                    start
                },
                held: index == 0,
            });
        }
        partial.segments = Some(Arc::new(Segments {
            table: Mutex::new(list),
            file: partial.output.handle()?,
            downloaded: AtomicU64::new(partial.downloaded),
            total,
        }));
        Ok(true)
    }

    /// Drive every segment connection until the file is complete or the
    /// signal stops the transfer. `response` is the already-open 200 stream
    /// for segment 0 on a fresh start (None on a segmented resume). After
    /// all workers exit, a single cleaner connection finishes whatever is
    /// left — the job fails only when no connection can make progress.
    async fn drain_shared(
        &self,
        response: Option<Response>,
        partial: &mut Partial,
        request: &Request,
        meter: &Arc<Mutex<Meter>>,
        throttle: &Arc<Throttle>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        let Some(shared) = partial.segments.clone() else {
            return Err(Fault::ENGINE.into());
        };
        let url = partial.url.clone();
        let Some(validator) = partial.validator.clone() else {
            return Err(Fault::RANGE_CHANGED.into());
        };
        // Connections listen to a local stop signal that mirrors the job's,
        // so one failing connection can stop its siblings gracefully: each
        // finishes its in-flight write and records its position instead of
        // being aborted mid-write.
        let (stop, listen) = watch::channel(*signal.borrow());
        let mut set = JoinSet::new();
        let workers =
            usize::from(request.connections).saturating_sub(usize::from(response.is_some()));
        if let Some(response) = response {
            set.spawn(run_primary(
                response,
                Arc::clone(&shared),
                Arc::clone(meter),
                Arc::clone(throttle),
                listen.clone(),
            ));
        }
        for _ in 0..workers.min(16) {
            let mut worker = Worker {
                engine: self.clone(),
                shared: Arc::clone(&shared),
                url: url.clone(),
                session: request.session.clone(),
                validator: validator.clone(),
                meter: Arc::clone(meter),
                throttle: Arc::clone(throttle),
                signal: listen.clone(),
                strict: false,
            };
            set.spawn(async move { worker.run().await });
        }
        drop(listen);
        let mut failure = None;
        let mut forwarding = true;
        let mut saving = tokio::time::interval(SAVE_INTERVAL);
        saving.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        saving.tick().await;
        loop {
            tokio::select! {
                _ = saving.tick(), if request.saver.is_some() => {
                    save(partial, request.saver.as_ref()).await;
                }
                joined = set.join_next() => {
                    let Some(result) = joined else { break };
                    let flow = match result {
                        Ok(Ok(())) => None,
                        Ok(Err(flow)) => Some(flow),
                        Err(_) => Some(Flow::Error(Fault::ENGINE)),
                    };
                    if let Some(flow) = flow
                        && failure.is_none()
                    {
                        failure = Some(flow);
                        stop.send_if_modified(|value| {
                            let idle = *value == Signal::Run;
                            if idle {
                                *value = Signal::Interrupt;
                            }
                            idle
                        });
                    }
                }
                changed = signal.changed(), if forwarding => {
                    if changed.is_err() {
                        forwarding = false;
                        stop.send_replace(Signal::Interrupt);
                    } else {
                        let value = *signal.borrow_and_update();
                        if value != Signal::Run {
                            stop.send_replace(value);
                        }
                    }
                }
            }
        }
        if let Some(flow) = failure {
            return Err(flow);
        }
        // No connection left alive but work remains: a single cleaner
        // connection grinds through the remaining segments. The transfer
        // fails only when even that cannot make progress.
        let mut worker = Worker {
            engine: self.clone(),
            shared: Arc::clone(&shared),
            url,
            session: request.session.clone(),
            validator,
            meter: Arc::clone(meter),
            throttle: Arc::clone(throttle),
            signal: signal.clone(),
            strict: true,
        };
        while !shared.complete() {
            let before = shared.downloaded();
            worker.run().await?;
            if shared.complete() || shared.downloaded() == before {
                break;
            }
        }
        if shared.complete() {
            Ok(())
        } else {
            Err(Fault::NETWORK.into())
        }
    }
}

/// Everything one range-connection worker needs, owned so it can run inside
/// a JoinSet.
struct Worker {
    engine: HttpEngine,
    shared: Arc<Segments>,
    url: Url,
    session: Option<Arc<Session>>,
    validator: Validator,
    meter: Arc<Mutex<Meter>>,
    throttle: Arc<Throttle>,
    signal: watch::Receiver<Signal>,
    /// The lone cleaner connection treats a refused range as a job failure;
    /// parallel connections just stop and leave the work to the others.
    strict: bool,
}

impl Worker {
    /// Claim segments and fetch them until no work is claimable. Each failed
    /// segment gets up to three retries with backoff; a segment that still
    /// fails, or that the server refuses outright, is released and this
    /// connection stops.
    async fn run(&mut self) -> std::result::Result<(), Flow> {
        while let Some((index, _, _)) = self.shared.acquire() {
            let mut failures = 0usize;
            loop {
                match self.attempt(index).await {
                    Ok(()) => break,
                    Err(SegmentFail::Retry) => {
                        failures += 1;
                        if failures > 3 {
                            self.shared.release(index);
                            return Ok(());
                        }
                        take_or_stop(
                            tokio::time::sleep(BACKOFF[failures.saturating_sub(1)]),
                            &mut self.signal,
                        )
                        .await?;
                    }
                    Err(SegmentFail::Refused) => {
                        self.shared.release(index);
                        return Ok(());
                    }
                    Err(SegmentFail::Flow(flow)) => return Err(flow),
                }
            }
        }
        Ok(())
    }

    /// One range request for a segment, streaming until it reaches the
    /// segment's current end — which work stealing may shrink mid-flight.
    async fn attempt(&mut self, index: usize) -> std::result::Result<(), SegmentFail> {
        let (position, end) = self.shared.bounds(index);
        if position >= end {
            return Ok(());
        }
        let request = apply_session(
            self.engine
                .range_client
                .get(self.url.clone())
                .header(header::RANGE, format!("bytes={position}-{}", end - 1))
                .header(header::IF_RANGE, self.validator.value().clone())
                .header(header::ACCEPT_ENCODING, "identity"),
            self.session.as_deref(),
            &self.url,
        );
        let mut response = request_or_stop(request.send(), &mut self.signal)
            .await
            .map_err(SegmentFail::classify)?;
        match response.status() {
            StatusCode::PARTIAL_CONTENT => {
                validate_segment(&response, position, end, self.shared.total, &self.validator)
                    .map_err(SegmentFail::Flow)?;
            }
            status if busy(status) => return Err(SegmentFail::Retry),
            // A full 200 body means If-Range found a different file.
            StatusCode::OK if !self.validator.matches(&response) => {
                return Err(SegmentFail::Flow(Flow::Error(Fault::RANGE_CHANGED)));
            }
            status if self.strict => {
                return Err(SegmentFail::Flow(Flow::Error(match status {
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Fault::HTTP_PERMISSION,
                    StatusCode::NOT_FOUND | StatusCode::GONE => Fault::HTTP_MISSING,
                    _ => Fault::RANGE_CHANGED,
                })));
            }
            // Many hosts cap connections per client and answer extras with
            // 403/416 or a plain 200; the remaining connections finish.
            _ => return Err(SegmentFail::Refused),
        }
        loop {
            let Some(mut chunk) = request_or_stop(response.chunk(), &mut self.signal)
                .await
                .map_err(SegmentFail::classify)?
            else {
                return Ok(());
            };
            while !chunk.is_empty() {
                let (position, end) = self.shared.bounds(index);
                if position >= end {
                    return Ok(());
                }
                let count = ((end - position).min(chunk.len() as u64)) as usize;
                write_segment(&self.shared, position, chunk.slice(..count))
                    .await
                    .map_err(|error| SegmentFail::Flow(Flow::Error(error)))?;
                self.shared.advance(index, count as u64);
                chunk = chunk.slice(count..);
                update(&self.meter, segment_progress(&self.shared));
                take_or_stop(self.throttle.take(count), &mut self.signal)
                    .await
                    .map_err(SegmentFail::classify)?;
            }
        }
    }
}

/// Classify a segment-attempt failure: retryable transport/status problems
/// versus job-level Flow (signal stop, RANGE_CHANGED, storage).
enum SegmentFail {
    Retry,
    Refused,
    Flow(Flow),
}

impl SegmentFail {
    fn classify(flow: Flow) -> Self {
        match flow {
            Flow::Error(Fault::NETWORK) => Self::Retry,
            other => Self::Flow(other),
        }
    }
}

fn segment_progress(shared: &Segments) -> Progress {
    let downloaded = shared.downloaded();
    Progress {
        downloaded,
        total: Some(shared.total),
        resumable: downloaded > 0 && downloaded < shared.total,
    }
}

impl Segments {
    fn file_write(&self, position: u64, bytes: &[u8]) -> Result<()> {
        files::positional_write(&self.file, position, bytes)
    }
}

/// Write one chunk on the blocking pool so a slow disk, antivirus scan, or
/// network drive never stalls the async runtime that also serves the UI.
async fn write_segment(
    shared: &Arc<Segments>,
    position: u64,
    bytes: impl AsRef<[u8]> + Send + 'static,
) -> Result<()> {
    let shared = Arc::clone(shared);
    tokio::task::spawn_blocking(move || shared.file_write(position, bytes.as_ref()))
        .await
        .map_err(|_| Fault::ENGINE)?
}

/// The first connection: stream the already-open 200 response, writing its
/// segment positionally. When it reaches its segment end and the next
/// contiguous segment is still idle, absorb it and keep streaming — this is
/// what lets the file finish on one connection when the server refuses all
/// extra range connections.
async fn run_primary(
    mut response: Response,
    shared: Arc<Segments>,
    meter: Arc<Mutex<Meter>>,
    throttle: Arc<Throttle>,
    mut signal: watch::Receiver<Signal>,
) -> std::result::Result<(), Flow> {
    while let Some(mut chunk) = request_or_stop(response.chunk(), &mut signal).await? {
        while !chunk.is_empty() {
            let (position, end) = shared.bounds(0);
            if position >= end && !shared.absorb_next(0) {
                return Ok(());
            }
            let (position, end) = shared.bounds(0);
            let count = ((end - position).min(chunk.len() as u64)) as usize;
            write_segment(&shared, position, chunk.slice(..count)).await?;
            shared.advance(0, count as u64);
            chunk = chunk.slice(count..);
            update(&meter, segment_progress(&shared));
            take_or_stop(throttle.take(count), &mut signal).await?;
        }
    }
    Ok(())
}

/// Read up to 2 MiB of an HTML body for resolver parsing.
async fn html_body(
    response: &mut Response,
    mut body: Vec<u8>,
    signal: &mut watch::Receiver<Signal>,
) -> std::result::Result<String, Flow> {
    while body.len() < HTML_LIMIT {
        let Some(chunk) = request_or_stop(response.chunk(), signal).await? else {
            break;
        };
        let take = (HTML_LIMIT - body.len()).min(chunk.len());
        body.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// A range segment's response must match exactly: 206, the precise
/// Content-Range, the same resume validator, matching length, no encoding.
fn validate_segment(
    response: &Response,
    position: u64,
    end: u64,
    total: u64,
    validator: &Validator,
) -> std::result::Result<(), Flow> {
    let expected = format!("bytes {position}-{}/{total}", end - 1);
    if text(response.headers(), header::CONTENT_RANGE) != expected
        || !validator.matches(response)
        || response
            .content_length()
            .is_some_and(|size| size != end - position)
        || encoded(response)
    {
        return Err(Flow::Error(Fault::RANGE_CHANGED));
    }
    Ok(())
}

async fn drain(
    response: &mut Response,
    part: &mut Partial,
    meter: &Mutex<Meter>,
    throttle: &Throttle,
    signal: &mut watch::Receiver<Signal>,
    saver: Option<&Saver>,
) -> std::result::Result<(), Flow> {
    update(meter, part.progress());
    let mut saved = Instant::now();
    while let Some(chunk) = request_or_stop(response.chunk(), signal).await? {
        part.write(&chunk)?;
        update(meter, part.progress());
        if saver.is_some() && saved.elapsed() >= SAVE_INTERVAL {
            save(part, saver).await;
            saved = Instant::now();
        }
        take_or_stop(throttle.take(chunk.len()), signal).await?;
    }
    if part.total.is_some_and(|total| part.downloaded != total) {
        return Err(Fault::INCOMPLETE.into());
    }
    Ok(())
}

async fn request_or_stop<T>(
    future: impl Future<Output = std::result::Result<T, reqwest::Error>>,
    signal: &mut watch::Receiver<Signal>,
) -> std::result::Result<T, Flow> {
    tokio::select! {
        biased;
        changed = signal.wait_for(|value| *value != Signal::Run) => {
            Err(Flow::Stop(changed.map_or(Signal::Interrupt, |value| *value)))
        }
        received = future => received.map_err(|error| Flow::Error(
            if error.is_redirect() { Fault::BROWSER } else { Fault::NETWORK }
        )),
    }
}

async fn take_or_stop(
    future: impl Future<Output = ()>,
    signal: &mut watch::Receiver<Signal>,
) -> std::result::Result<(), Flow> {
    tokio::select! {
        biased;
        changed = signal.wait_for(|value| *value != Signal::Run) => {
            Err(Flow::Stop(changed.map_or(Signal::Interrupt, |value| *value)))
        }
        _ = future => Ok(()),
    }
}

fn set_retry(meter: &Mutex<Meter>, retry: Option<Retrying>) {
    meter
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .retry = retry;
}

/// Statuses that mean "try again shortly" rather than "this link is wrong".
fn busy(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::REQUEST_TIMEOUT
            | StatusCode::TOO_MANY_REQUESTS
            | StatusCode::INTERNAL_SERVER_ERROR
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    )
}

/// What a resume request's status says before its range is checked.
fn resume_status(response: &Response) -> Result<()> {
    match response.status() {
        StatusCode::PARTIAL_CONTENT => Ok(()),
        status if busy(status) => Err(Fault::SERVER_BUSY),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Fault::HTTP_PERMISSION),
        StatusCode::NOT_FOUND | StatusCode::GONE => Err(Fault::HTTP_MISSING),
        _ => Err(Fault::RANGE_CHANGED),
    }
}

fn update(meter: &Mutex<Meter>, value: Progress) {
    meter
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .update(value);
}

fn text(headers: &HeaderMap, key: header::HeaderName) -> &str {
    headers
        .get(key)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

fn encoded(response: &Response) -> bool {
    response
        .headers()
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
}

fn resume_validator(headers: &HeaderMap) -> Option<Validator> {
    let ranges = text(headers, header::ACCEPT_RANGES)
        .split(',')
        .any(|value| value.trim().eq_ignore_ascii_case("bytes"));
    if !ranges {
        return None;
    }
    if let Some(etag) = headers.get(header::ETAG).filter(|value| {
        let bytes = value.as_bytes();
        bytes.len() >= 2 && bytes.starts_with(b"\"") && bytes.ends_with(b"\"")
    }) {
        return Some(Validator::ETag(etag.clone()));
    }
    headers
        .get(header::LAST_MODIFIED)
        .cloned()
        .map(Validator::LastModified)
}

fn validate_range(response: &Response, part: &Partial) -> Result<()> {
    let total = part.total.ok_or(Fault::RANGE_CHANGED)?;
    let expected = format!("bytes {}-{}/{total}", part.downloaded, total - 1);
    if response.status() != StatusCode::PARTIAL_CONTENT
        || text(response.headers(), header::CONTENT_RANGE) != expected
        || !part
            .validator
            .as_ref()
            .is_some_and(|validator| validator.matches(response))
        || response
            .content_length()
            .is_some_and(|size| size != total - part.downloaded)
        || encoded(response)
    {
        return Err(Fault::RANGE_CHANGED);
    }
    Ok(())
}

fn looks_like_html(prefix: &[u8]) -> bool {
    let decoded = if prefix.starts_with(b"\xff\xfe") || prefix.starts_with(b"\xfe\xff") {
        let little_endian = prefix.starts_with(b"\xff\xfe");
        let chars: Vec<_> = prefix[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| {
                if little_endian {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&chars)
    } else {
        String::from_utf8_lossy(prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix)).into_owned()
    };
    let lower = decoded.to_ascii_lowercase();
    let mut markup = lower.trim_start();
    while markup.starts_with("<!--") {
        let Some((_, rest)) = markup.split_once("-->") else {
            return true;
        };
        markup = rest.trim_start();
    }
    if markup.starts_with("<?xml") {
        markup = markup
            .split_once("?>")
            .map_or(markup, |(_, tail)| tail.trim_start());
    }
    [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<title",
        "<script",
        "<meta",
        "<h1",
        "<h2",
        "<form",
        "<div",
        "<iframe",
        "<link",
        "<p>",
        "<a ",
    ]
    .iter()
    .any(|start| markup.starts_with(start))
}

fn disposition_filename(disposition: &str) -> Option<String> {
    let mut fallback = None;
    for param in disposition.split(';').skip(1) {
        let Some((key, value)) = param.trim().split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key.eq_ignore_ascii_case("filename*")
            && let Some((charset, rest)) = value.split_once('\'')
            && charset.eq_ignore_ascii_case("utf-8")
            && let Some((_, encoded)) = rest.split_once('\'')
            && let Ok(name) = percent_decode_str(encoded).decode_utf8()
        {
            return Some(name.into_owned());
        }
        if key.eq_ignore_ascii_case("filename") && !value.is_empty() {
            fallback = Some(value.to_owned());
        }
    }
    fallback
}

fn is_share_page(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.');
    [
        "drive.google.com",
        "docs.google.com",
        "mediafire.com",
        "dropbox.com",
        "onedrive.live.com",
        "1drv.ms",
        "mega.nz",
    ]
    .iter()
    .any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}
