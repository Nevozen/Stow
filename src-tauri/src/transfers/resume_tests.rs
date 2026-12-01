//! Reconnecting dropped transfers and resuming kept partial files.

use std::{
    collections::VecDeque,
    fs,
    io::Write,
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use super::{testkit::*, *};
use crate::library::Library;

type Seen = Arc<Mutex<Vec<(Option<String>, Option<String>)>>>;

/// A server for reconnect tests: each response can be cut after some bytes,
/// the server can go down (503), and the file's ETag can change.
struct Unstable {
    address: std::net::SocketAddr,
    /// Bytes to send before dropping each next response; None sends it all.
    cuts: Arc<Mutex<VecDeque<Option<usize>>>>,
    down: Arc<AtomicBool>,
    /// Range and If-Range of every request, in order.
    seen: Seen,
}

impl Unstable {
    fn url(&self) -> String {
        format!("http://{}/movie.bin", self.address)
    }

    /// Go down once `count` requests have arrived.
    fn down_after(&self, count: usize) {
        let (down, seen) = (Arc::clone(&self.down), Arc::clone(&self.seen));
        std::thread::spawn(move || {
            while seen.lock().unwrap().len() < count {
                std::thread::sleep(Duration::from_millis(1));
            }
            down.store(true, Ordering::SeqCst);
        });
    }

    fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    fn last_offset(&self) -> usize {
        offset(self.seen.lock().unwrap().last().unwrap().0.as_deref())
    }
}

fn unstable(
    body: Vec<u8>,
    ranges: bool,
    pace: Duration,
    changes_to: Option<&'static str>,
) -> Unstable {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let fixture = Unstable {
        address: server.local_addr().unwrap(),
        cuts: Arc::default(),
        down: Arc::default(),
        seen: Arc::default(),
    };
    let etag = Arc::new(Mutex::new("\"v1\""));
    let (cuts, down, seen) = (
        Arc::clone(&fixture.cuts),
        Arc::clone(&fixture.down),
        Arc::clone(&fixture.seen),
    );
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let Ok(mut connection) = connection else {
                break;
            };
            let (cuts, down, etag, seen, body) = (
                Arc::clone(&cuts),
                Arc::clone(&down),
                Arc::clone(&etag),
                Arc::clone(&seen),
                body.clone(),
            );
            std::thread::spawn(move || {
                connection
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .ok();
                let request = read_request(&connection);
                let range = request.header("range").map(str::to_owned);
                let if_range = request.header("if-range").map(str::to_owned);
                seen.lock().unwrap().push((range.clone(), if_range.clone()));
                if down.load(Ordering::SeqCst) {
                    let _ = connection.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                let tag = *etag.lock().unwrap();
                let span = range
                    .as_deref()
                    .and_then(|value| value.strip_prefix("bytes="))
                    .and_then(|value| value.split_once('-'))
                    .filter(|_| ranges && if_range.as_deref().is_none_or(|value| value == tag))
                    .map(|(start, end)| {
                        let start: usize = start.parse().unwrap();
                        let end = match end {
                            "" => body.len(),
                            end => end.parse::<usize>().unwrap() + 1,
                        };
                        (start, end)
                    });
                let (status, slice) = match span {
                    Some((start, end)) => ("206 Partial Content", &body[start..end]),
                    None => ("200 OK", &body[..]),
                };
                let mut head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\n\
                     Content-Length: {}\r\nConnection: close\r\n",
                    slice.len()
                );
                if ranges {
                    head.push_str(&format!("Accept-Ranges: bytes\r\nETag: {tag}\r\n"));
                }
                if let Some((start, end)) = span {
                    head.push_str(&format!(
                        "Content-Range: bytes {start}-{}/{}\r\n",
                        end - 1,
                        body.len()
                    ));
                }
                head.push_str("\r\n");
                if connection.write_all(head.as_bytes()).is_err() {
                    return;
                }
                let cut = cuts.lock().unwrap().pop_front().flatten();
                let mut sent = 0;
                for chunk in slice.chunks(8 * 1024) {
                    if cut.is_some_and(|limit| sent >= limit) {
                        if let Some(next) = changes_to {
                            *etag.lock().unwrap() = next;
                        }
                        let _ = connection.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                    std::thread::sleep(pace);
                    if connection.write_all(chunk).is_err() {
                        return;
                    }
                    sent += chunk.len();
                }
            });
        }
    });
    fixture
}

fn parts(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".stow-") && name.ends_with(".part"))
        })
        .collect()
}

fn start_one(library: &Arc<Library>, transfers: &Arc<Transfers>, url: &str) -> String {
    let batch = library.create_batch().unwrap();
    let item = library.add_item(&batch.id, url, "", false).unwrap();
    transfers
        .enqueue(
            None,
            std::slice::from_ref(&item.id),
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    item.id
}

fn offset(range: Option<&str>) -> usize {
    range
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|value| value.split('-').next())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn memory() -> Arc<Library> {
    Arc::new(Library::open(Path::new(":memory:")).unwrap())
}

fn open_transfers(library: &Arc<Library>, root: &Path) -> Arc<Transfers> {
    Transfers::open(Arc::clone(library), Some(root.to_owned())).unwrap()
}

#[test]
fn a_dropped_connection_reconnects_and_finishes_from_where_it_stopped() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(256 * 1024);
    let server = unstable(body.clone(), true, Duration::ZERO, None);
    server.cuts.lock().unwrap().push_back(Some(64 * 1024));
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    let done = wait_job(&transfers, |job| !job.state.is_active());
    assert_eq!(done.state, JobState::Completed, "{:?}", done.message);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = server.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "one reconnect, no restart: {seen:?}");
    assert!(offset(seen[1].0.as_deref()) >= 64 * 1024);
    assert_eq!(seen[1].1.as_deref(), Some("\"v1\""));
    assert!(parts(files.path()).is_empty());
    assert!(library.load_resume(&done.id).unwrap().is_none());
}

#[test]
fn a_failed_download_keeps_its_part_and_resumes_the_same_job_later() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(256 * 1024);
    let server = unstable(body.clone(), true, Duration::ZERO, None);
    // The first response drops, then the server stays down past every reconnect.
    server.cuts.lock().unwrap().push_back(Some(64 * 1024));
    server.down_after(1);
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    let failed = wait_job(&transfers, |job| job.state == JobState::Failed);
    assert!(
        failed.can_resume && failed.resumable,
        "{:?}",
        failed.message
    );
    assert!(failed.downloaded_bytes >= 64 * 1024);
    assert_eq!(
        server.requests(),
        1 + usize::from(engine::RETRY_LIMIT),
        "every reconnect is tried before failing"
    );
    let kept = parts(files.path());
    assert_eq!(kept.len(), 1);
    assert_eq!(
        fs::metadata(&kept[0]).unwrap().len(),
        failed.downloaded_bytes
    );
    assert!(library.load_resume(&failed.id).unwrap().is_some());

    server.down.store(false, Ordering::SeqCst);
    transfers.resume(&failed.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(done.id, failed.id, "Resume continues the same job");
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    assert_eq!(server.last_offset() as u64, failed.downloaded_bytes);
    assert!(parts(files.path()).is_empty());
    assert!(library.load_resume(&done.id).unwrap().is_none());
}

#[test]
fn an_interrupted_download_resumes_after_stow_restarts() {
    let files = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let database = data.path().join("stow.sqlite3");
    let body = payload(512 * 1024);
    let server = unstable(body.clone(), true, Duration::from_millis(15), None);
    let library = Arc::new(Library::open(&database).unwrap());
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    wait_job(&transfers, |job| job.downloaded_bytes >= 64 * 1024);
    tauri::async_runtime::block_on(transfers.shutdown()).unwrap();
    let stopped = library.jobs().unwrap().remove(0);
    assert_eq!(stopped.state, JobState::Interrupted);
    assert_eq!(parts(files.path()).len(), 1);
    drop(transfers);
    drop(library);

    let library = Arc::new(Library::open(&database).unwrap());
    let transfers = open_transfers(&library, files.path());
    let reopened = wait_job(&transfers, |job| job.state == JobState::Interrupted);
    assert!(reopened.can_resume, "{:?}", reopened.message);
    transfers.resume(&reopened.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    assert!(server.last_offset() as u64 >= stopped.downloaded_bytes);
    assert!(parts(files.path()).is_empty());
}

#[test]
fn a_segmented_download_resumes_every_unfinished_range_after_failing() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(4 * 1024 * 1024);
    let server = unstable(body.clone(), true, Duration::from_millis(1), None);
    // Every first connection drops early, then the server stays down.
    server
        .cuts
        .lock()
        .unwrap()
        .extend(std::iter::repeat_n(Some(128 * 1024), 8));
    server.down_after(8);
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    let failed = wait_job(&transfers, |job| job.state == JobState::Failed);
    assert!(failed.can_resume, "{:?}", failed.message);
    let checkpoint = library.load_resume(&failed.id).unwrap().unwrap();
    assert!(checkpoint.segments.is_some_and(|table| table.len() > 1));

    server.down.store(false, Ordering::SeqCst);
    transfers.resume(&failed.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    assert!(parts(files.path()).is_empty());
}

#[test]
fn a_file_that_changed_on_the_server_is_not_mixed_with_the_kept_part() {
    let files = tempfile::tempdir().unwrap();
    let server = unstable(payload(256 * 1024), true, Duration::ZERO, Some("\"v2\""));
    server.cuts.lock().unwrap().push_back(Some(64 * 1024));
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    let failed = wait_job(&transfers, |job| !job.state.is_active());
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(
        failed.message.as_deref(),
        Some(Fault::RANGE_CHANGED.message)
    );
    assert!(!failed.can_resume);
    assert!(parts(files.path()).is_empty());
    assert!(library.load_resume(&failed.id).unwrap().is_none());
}

#[test]
fn without_resume_support_a_dropped_download_fails_without_restarting() {
    let files = tempfile::tempdir().unwrap();
    let server = unstable(payload(256 * 1024), false, Duration::ZERO, None);
    server.cuts.lock().unwrap().push_back(Some(64 * 1024));
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    start_one(&library, &transfers, &server.url());
    let failed = wait_job(&transfers, |job| !job.state.is_active());
    assert_eq!(failed.state, JobState::Failed);
    assert!(!failed.can_resume);
    assert_eq!(server.requests(), 1, "never restarts silently");
    assert!(parts(files.path()).is_empty());
}

#[test]
fn starting_over_or_removing_a_failed_job_deletes_its_kept_part() {
    let files = tempfile::tempdir().unwrap();
    let server = unstable(payload(256 * 1024), true, Duration::ZERO, None);
    let library = memory();
    let transfers = open_transfers(&library, files.path());
    let fail = |item: Option<&str>| {
        server.down.store(false, Ordering::SeqCst);
        server.cuts.lock().unwrap().push_back(Some(64 * 1024));
        server.down_after(server.requests() + 1);
        let item = match item {
            Some(item) => {
                transfers
                    .enqueue(None, &[item.to_owned()], Intent::Retry, Priority::Normal)
                    .unwrap();
                item.to_owned()
            }
            None => start_one(&library, &transfers, &server.url()),
        };
        let failed = wait_job(&transfers, |job| {
            job.item_id.as_deref() == Some(item.as_str())
                && job.state == JobState::Failed
                && job.can_resume
        });
        (item, failed)
    };
    let (item, first) = fail(None);
    assert_eq!(parts(files.path()).len(), 1);
    let (_, second) = fail(Some(&item));
    assert_ne!(first.id, second.id);
    assert!(
        library.load_resume(&first.id).unwrap().is_none(),
        "starting over drops the old part"
    );
    assert_eq!(parts(files.path()).len(), 1);
    transfers
        .remove_jobs(&[first.id, second.id.clone()], false)
        .unwrap();
    assert!(parts(files.path()).is_empty());
    assert!(library.load_resume(&second.id).unwrap().is_none());
}
