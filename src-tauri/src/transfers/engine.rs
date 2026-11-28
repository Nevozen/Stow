use std::{future::Future, path::Path, sync::Mutex, time::Duration};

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

use super::files::{self, Output, Published};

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
    pub can_pause: bool,
}

pub struct Partial {
    output: Output,
    downloaded: u64,
    total: Option<u64>,
    validator: Option<HeaderValue>,
    url: Url,
}

impl Partial {
    pub fn progress(&self) -> Progress {
        Progress {
            downloaded: self.downloaded,
            total: self.total,
            can_pause: self.validator.is_some()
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
    Stopped,
    Error(Fault),
}

enum Flow {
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
        let client = builder()
            .redirect(redirect::Policy::custom(|attempt| {
                let url = attempt.url();
                if attempt.previous().len() >= 8
                    || !is_http(url)
                    || is_share_page(url)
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
            }))
            .build()
            .map_err(|_| Fault::ENGINE)?;
        let range_client = builder()
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|_| Fault::ENGINE)?;
        Ok(Self {
            client,
            range_client,
        })
    }

    pub async fn receive(
        &self,
        original_url: &str,
        root: &Path,
        mut partial: Option<Partial>,
        progress: &Mutex<Progress>,
        mut signal: watch::Receiver<Signal>,
    ) -> Outcome {
        let result = self
            .stream(original_url, root, &mut partial, progress, &mut signal)
            .await;
        match result {
            Ok(()) => Outcome::Ready(partial.expect("successful transfer has an output")),
            Err(Flow::Error(error)) => Outcome::Error(error),
            Err(Flow::Stop(Signal::Pause)) => match partial {
                Some(part) if part.progress().can_pause => Outcome::Paused(part),
                _ => Outcome::Error(Fault::RANGE_CHANGED),
            },
            Err(Flow::Stop(_)) => Outcome::Stopped,
        }
    }

    async fn stream(
        &self,
        original_url: &str,
        root: &Path,
        partial: &mut Option<Partial>,
        progress: &Mutex<Progress>,
        signal: &mut watch::Receiver<Signal>,
    ) -> std::result::Result<(), Flow> {
        let link = Link::parse(original_url)?;
        if is_share_page(&link.parsed) {
            return Err(Fault::BROWSER.into());
        }
        files::verify_directory(root)?;
        let mut response = if let Some(part) = partial.as_ref() {
            let request = self
                .range_client
                .get(part.url.clone())
                .header(header::RANGE, format!("bytes={}-", part.downloaded))
                .header(
                    header::IF_RANGE,
                    part.validator.clone().ok_or(Fault::RANGE_CHANGED)?,
                )
                .header(header::ACCEPT_ENCODING, "identity");
            let response = request_or_stop(request.send(), signal).await?;
            validate_range(&response, part)?;
            response
        } else {
            let request = self
                .client
                .get(link.parsed)
                .header(header::ACCEPT_ENCODING, "identity");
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
            let validator = strong_validator(response.headers());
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
            let unidentified_text = (mime.is_empty()
                || mime == "application/octet-stream"
                || mime == "application/json")
                && !has_name
                && !attachment
                && std::str::from_utf8(&prefix).is_ok()
                && prefix.iter().all(|&b| b >= b' ' || b.is_ascii_whitespace());
            if looks_like_html(&prefix) || unidentified_text {
                return Err(Fault::BROWSER.into());
            }
            let mut part = Partial {
                output: Output::create(root, &suggested)?,
                downloaded: 0,
                total,
                validator,
                url: response.url().clone(),
            };
            part.write(&prefix)?;
            if let Some(bytes) = remaining {
                part.write(&bytes)?;
            }
            *partial = Some(part);
            response
        };

        let part = partial.as_mut().expect("checked partial");
        update(progress, part.progress());
        while let Some(chunk) = request_or_stop(response.chunk(), signal).await? {
            part.write(&chunk)?;
            update(progress, part.progress());
        }
        if part.total.is_some_and(|total| part.downloaded != total) {
            return Err(Fault::INCOMPLETE.into());
        }
        Ok(())
    }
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

fn update(progress: &Mutex<Progress>, value: Progress) {
    *progress.lock().unwrap_or_else(|error| error.into_inner()) = value;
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

fn strong_validator(headers: &HeaderMap) -> Option<HeaderValue> {
    text(headers, header::ACCEPT_RANGES)
        .split(',')
        .any(|value| value.trim().eq_ignore_ascii_case("bytes"))
        .then(|| headers.get(header::ETAG).cloned())
        .flatten()
        .filter(|value| {
            let bytes = value.as_bytes();
            bytes.len() >= 2 && bytes.starts_with(b"\"") && bytes.ends_with(b"\"")
        })
}

fn validate_range(response: &Response, part: &Partial) -> Result<()> {
    let total = part.total.ok_or(Fault::RANGE_CHANGED)?;
    let expected = format!("bytes {}-{}/{total}", part.downloaded, total - 1);
    if response.status() != StatusCode::PARTIAL_CONTENT
        || text(response.headers(), header::CONTENT_RANGE) != expected
        || response.headers().get(header::ETAG) != part.validator.as_ref()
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
