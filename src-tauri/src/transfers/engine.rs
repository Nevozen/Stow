use std::{
    collections::VecDeque,
    future::Future,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

use percent_encoding::percent_decode_str;
use reqwest::{
    Client, Response, StatusCode,
    header::{self, HeaderMap, HeaderValue},
    redirect,
};
use tokio::sync::watch;
use url::Url;

use crate::{
    fault::{Fault, Result},
    link::{Link, is_http},
};

use super::{
    files::{self, Output, Published},
    throttle::Throttle,
};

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

/// Shared progress plus a rolling window of byte samples used to estimate the
/// current transfer rate.
pub struct Meter {
    progress: Progress,
    samples: VecDeque<(Instant, u64)>,
}

impl Meter {
    pub(crate) fn new(progress: Progress) -> Self {
        let mut samples = VecDeque::new();
        samples.push_back((Instant::now(), progress.downloaded));
        Self { progress, samples }
    }

    fn update(&mut self, progress: Progress) {
        let now = Instant::now();
        self.prune(now);
        if self
            .samples
            .back()
            .is_none_or(|(_, bytes)| *bytes != progress.downloaded)
        {
            self.samples.push_back((now, progress.downloaded));
        }
        self.progress = progress;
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
    pub(crate) cookie: Option<HeaderValue>,
    pub(crate) user_agent: Option<HeaderValue>,
    pub(crate) referer: Option<HeaderValue>,
}

fn apply_session(
    request: reqwest::RequestBuilder,
    session: Option<&Session>,
) -> reqwest::RequestBuilder {
    let Some(session) = session else {
        return request;
    };
    let mut request = request;
    if let Some(cookie) = &session.cookie {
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

pub struct Partial {
    output: Output,
    downloaded: u64,
    total: Option<u64>,
    validator: Option<Validator>,
    url: Url,
}

impl Partial {
    pub fn progress(&self) -> Progress {
        Progress {
            downloaded: self.downloaded,
            total: self.total,
            resumable: self.validator.is_some()
                && self.downloaded > 0
                && self.total.is_some_and(|total| self.downloaded < total),
        }
    }

    pub fn publish(self) -> Result<Published> {
        self.output.publish(self.downloaded)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let count = self.downloaded.saturating_add(bytes.len() as u64);
        if count > self.total.unwrap_or(i64::MAX as u64) {
            return Err(Fault::INCOMPLETE);
        }
        self.output.write(bytes)?;
        self.downloaded = count;
        Ok(())
    }
}

pub enum Outcome {
    Ready(Partial),
    Paused(Partial),
    Restart,
    Stopped,
    Error(Fault),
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
}

impl HttpEngine {
    pub fn new() -> Result<Self> {
        let builder = || {
            Client::builder()
                .no_proxy()
                .referer(false)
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
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn receive(
        &self,
        original_url: &str,
        root: &Path,
        mut partial: Option<Partial>,
        session: Option<&Session>,
        meter: &Mutex<Meter>,
        throttle: &Throttle,
        mut signal: watch::Receiver<Signal>,
    ) -> Outcome {
        let result = self
            .stream(
                original_url,
                root,
                &mut partial,
                session,
                meter,
                throttle,
                &mut signal,
            )
            .await;
        match result {
            Ok(()) => Outcome::Ready(partial.expect("successful transfer has an output")),
            Err(Flow::Error(error)) => Outcome::Error(error),
            Err(Flow::Stop(Signal::Pause)) => match partial {
                Some(part) if part.progress().resumable => Outcome::Paused(part),
                _ => Outcome::Restart,
            },
            Err(Flow::Stop(_)) => Outcome::Stopped,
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
        self.open(&self.capture_client, url, root, Some(session), signal)
            .await
    }

    /// Continue streaming an already open takeover response.
    pub async fn follow(
        &self,
        opened: Opened,
        meter: &Mutex<Meter>,
        throttle: &Throttle,
        mut signal: watch::Receiver<Signal>,
    ) -> Outcome {
        let Opened {
            mut response,
            mut partial,
        } = opened;
        let result = drain(&mut response, &mut partial, meter, throttle, &mut signal).await;
        match result {
            Ok(()) => Outcome::Ready(partial),
            Err(Flow::Error(error)) => Outcome::Error(error),
            Err(Flow::Stop(Signal::Pause)) => match partial.progress().resumable {
                true => Outcome::Paused(partial),
                false => Outcome::Restart,
            },
            Err(Flow::Stop(_)) => Outcome::Stopped,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn stream(
        &self,
        original_url: &str,
        root: &Path,
        partial: &mut Option<Partial>,
        session: Option<&Session>,
        meter: &Mutex<Meter>,
        throttle: &Throttle,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        let link = Link::parse(original_url)?;
        if session.is_none() && is_share_page(&link.parsed) {
            return Err(Fault::BROWSER.into());
        }
        files::verify_directory(root)?;
        let mut opened = if let Some(part) = partial.take() {
            let request = apply_session(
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
            );
            let response = request_or_stop(request.send(), signal).await?;
            validate_range(&response, &part)?;
            Opened {
                response,
                partial: part,
            }
        } else {
            self.open(&self.client, link.parsed, root, session, signal)
                .await?
        };
        let result = drain(
            &mut opened.response,
            &mut opened.partial,
            meter,
            throttle,
            signal,
        )
        .await;
        *partial = Some(opened.partial);
        result
    }

    /// Fresh GET with status, content, and sniffing checks; returns the open
    /// response and the freshly written partial.
    async fn open(
        &self,
        client: &Client,
        url: Url,
        root: &Path,
        session: Option<&Session>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<Opened, Flow> {
        let request = apply_session(
            client.get(url).header(header::ACCEPT_ENCODING, "identity"),
            session,
        );
        let mut response = request_or_stop(request.send(), signal).await?;
        match response.status() {
            StatusCode::OK => (),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(Fault::HTTP_PERMISSION.into());
            }
            StatusCode::NOT_FOUND | StatusCode::GONE => return Err(Fault::HTTP_MISSING.into()),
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
            return Err(Fault::BROWSER.into());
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
            return Err(Fault::BROWSER.into());
        }
        let mut partial = Partial {
            output: Output::create(root, &suggested)?,
            downloaded: 0,
            total,
            validator,
            url: response.url().clone(),
        };
        partial.write(&prefix)?;
        if let Some(bytes) = remaining {
            partial.write(&bytes)?;
        }
        Ok(Opened { response, partial })
    }
}

async fn drain(
    response: &mut Response,
    part: &mut Partial,
    meter: &Mutex<Meter>,
    throttle: &Throttle,
    signal: &mut watch::Receiver<Signal>,
) -> std::result::Result<(), Flow> {
    update(meter, part.progress());
    while let Some(chunk) = request_or_stop(response.chunk(), signal).await? {
        part.write(&chunk)?;
        update(meter, part.progress());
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
