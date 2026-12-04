use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use super::{testkit::*, *};
use crate::library::Library;

#[test]
fn actual_http_transfer_retains_history_without_overwriting_a_file() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    fs::write(root.join("test.bin"), b"existing").unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture = std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        connection
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut connection);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /test.bin?token=preserved "));
        while line != "\r\n" {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
        }
        connection.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 5\r\nConnection: close\r\n\r\n\x00stow").unwrap();
    });
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let url = format!("http://{address}/test.bin?token=preserved");
    let item = library
        .add_item(&batch.id, &url, "Fixture archive", false)
        .unwrap();
    let transfers = Transfers::open(Arc::clone(&library), Some(root.clone())).unwrap();
    let ids = vec![item.id.clone(), item.id.clone()];
    let queued = transfers
        .enqueue(Some(&batch.id), &ids, Intent::Start, Priority::Normal)
        .unwrap();
    assert_eq!((queued.started, queued.skipped), (1, 1));
    let job = tauri::async_runtime::block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(job) = transfers
                    .jobs()
                    .unwrap()
                    .into_iter()
                    .find(|job| !job.state.is_active())
                {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .unwrap()
    });
    fixture.join().unwrap();
    assert_eq!(job.state, JobState::Completed, "{:?}", job.message);
    assert_eq!(job.downloaded_bytes, 5);
    assert_eq!(job.filename.as_deref(), Some("test (1).bin"));
    assert_eq!(fs::read(job.path().unwrap()).unwrap(), b"\x00stow");
    assert_eq!(fs::read(root.join("test.bin")).unwrap(), b"existing");
    assert!(library.preview(&batch.id, None).unwrap().ids.is_empty());
    assert_eq!(library.detail(&batch.id).unwrap().batch.completed_count, 1);
    library.remove_item(&item.id).unwrap();
    assert!(library.job(&job.id).unwrap().item_id.is_none());
    assert!(job.path().unwrap().is_file());
}

#[test]
fn startup_interrupts_pending_attempts_without_dispatching_them() {
    let temp = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let database = temp.path().join("stow.sqlite3");
    let library = Library::open(&database).unwrap();
    let batch = library.create_batch().unwrap();
    let url = format!("http://{}/file.zip", server.local_addr().unwrap());
    let item = library.add_item(&batch.id, &url, "", false).unwrap();
    let work = library
        .enqueue(
            None,
            std::slice::from_ref(&item.id),
            Intent::Start,
            temp.path(),
            Priority::Normal,
            8,
        )
        .unwrap();
    assert_eq!(library.remove_item(&item.id), Err(Fault::ITEM_BUSY));
    drop(library);
    let library = Arc::new(Library::open(&database).unwrap());
    let coordinator = Transfers::open(Arc::clone(&library), Some(temp.path().to_owned())).unwrap();
    assert_eq!(
        library.job(&work[0].id).unwrap().state,
        JobState::Interrupted
    );
    assert!(!coordinator.has_work());
    assert!(library.preview(&batch.id, None).unwrap().ids.is_empty());
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn pausing_keeps_progress_when_only_last_modified_validates_the_range() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    let body = payload(48 * 1024);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture = {
        let body = body.clone();
        std::thread::spawn(move || {
            const MODIFIED: &str = "Wed, 21 Oct 2015 07:28:00 GMT";
            let (mut connection, _) = server.accept().unwrap();
            let request = read_request(&connection);
            assert!(request.header("range").is_none());
            connection
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                         Content-Length: {}\r\nAccept-Ranges: bytes\r\n\
                         Last-Modified: {MODIFIED}\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            dribble(&mut connection, &body, 8 * 1024);
            let (mut resumed, _) = server.accept().unwrap();
            let request = read_request(&resumed);
            let offset: usize = request
                .header("range")
                .and_then(|range| range.strip_prefix("bytes="))
                .and_then(|rest| rest.strip_suffix('-'))
                .unwrap()
                .parse()
                .unwrap();
            assert!(offset > 0);
            assert_eq!(request.header("if-range"), Some(MODIFIED));
            resumed
                .write_all(
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\n\
                         Content-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\n\
                         Last-Modified: {MODIFIED}\r\n\r\n",
                        body.len() - offset,
                        offset,
                        body.len() - 1,
                        body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            resumed.write_all(&body[offset..]).unwrap();
        })
    };
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/archive.bin"),
            "",
            false,
        )
        .unwrap();
    let transfers = Transfers::open(Arc::clone(&library), Some(root.clone())).unwrap();
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let running = wait_job(&transfers, |job| {
        job.state == JobState::Downloading && job.downloaded_bytes > 0
    });
    transfers.pause(&running.id).unwrap();
    let paused = wait_job(&transfers, |job| job.state == JobState::Paused);
    assert!(paused.resumable);
    assert_eq!(paused.downloaded_bytes, running.downloaded_bytes);
    transfers.resume(&paused.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    fixture.join().unwrap();
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
}

#[test]
fn pausing_without_resume_support_discards_the_partial_and_restarts() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    let body = payload(32 * 1024);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture = {
        let body = body.clone();
        std::thread::spawn(move || {
            let (mut connection, _) = server.accept().unwrap();
            read_request(&connection);
            connection
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                      Connection: close\r\n\r\n",
                )
                .unwrap();
            dribble(&mut connection, &body, 8 * 1024);
            let (mut restarted, _) = server.accept().unwrap();
            let request = read_request(&restarted);
            assert_eq!(request.line, "GET /stream.bin HTTP/1.1");
            assert!(request.header("range").is_none());
            restarted
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            restarted.write_all(&body).unwrap();
        })
    };
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/stream.bin"),
            "",
            false,
        )
        .unwrap();
    let transfers = Transfers::open(Arc::clone(&library), Some(root.clone())).unwrap();
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let running = wait_job(&transfers, |job| {
        job.state == JobState::Downloading && job.downloaded_bytes > 0
    });
    transfers.pause(&running.id).unwrap();
    let paused = wait_job(&transfers, |job| job.state == JobState::Paused);
    assert_eq!(paused.downloaded_bytes, 0);
    assert_eq!(paused.total_bytes, None);
    assert!(!paused.resumable);
    assert!(fs::read_dir(&root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".part")
    }));
    transfers.resume(&paused.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    fixture.join().unwrap();
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
}

#[test]
fn queued_and_running_jobs_pause_and_resume_in_bulk() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    let body = payload(48 * 1024);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture = {
        let body = body.clone();
        std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut connection, _) = server.accept().unwrap();
                let request = read_request(&connection);
                let offset: usize = request
                    .header("range")
                    .and_then(|range| range.strip_prefix("bytes="))
                    .and_then(|rest| rest.strip_suffix('-'))
                    .map_or(0, |value| value.parse().unwrap());
                if offset == 0 {
                    connection
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
                                 Content-Length: {}\r\nAccept-Ranges: bytes\r\n\
                                 ETag: \"fixture-v2\"\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .unwrap();
                } else {
                    assert_eq!(request.header("if-range"), Some("\"fixture-v2\""));
                    connection
                        .write_all(
                            format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\n\
                                 Content-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\n\
                                 ETag: \"fixture-v2\"\r\n\r\n",
                                body.len() - offset,
                                offset,
                                body.len() - 1,
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .unwrap();
                }
                dribble(&mut connection, &body[offset..], 4 * 1024);
            }
        })
    };
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let first = library
        .add_item(&batch.id, &format!("http://{address}/one.bin"), "", false)
        .unwrap();
    let second = library
        .add_item(&batch.id, &format!("http://{address}/two.bin"), "", false)
        .unwrap();
    let transfers = Transfers::open(Arc::clone(&library), Some(root.clone())).unwrap();
    transfers.update_concurrency(1).unwrap();
    transfers
        .enqueue(
            None,
            &[first.id.clone(), second.id.clone()],
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    let running = wait_job(&transfers, |job| {
        job.state == JobState::Downloading && job.downloaded_bytes > 0
    });
    let queued = wait_job(&transfers, |job| {
        job.state == JobState::Queued && job.item_id.as_deref() == Some(second.id.as_str())
    });
    assert!(queued.can_pause);
    transfers.pause(&queued.id).unwrap();
    let paused = wait_job(&transfers, |job| {
        job.state == JobState::Paused && job.item_id.as_deref() == Some(second.id.as_str())
    });
    assert!(!paused.resumable);
    assert!(!paused.can_pause);
    assert_eq!(transfers.pause_all().unwrap(), 1);
    let held = wait_job(&transfers, |job| {
        job.state == JobState::Paused && job.id == running.id
    });
    assert!(held.resumable);
    assert_eq!(transfers.resume_all().unwrap(), 2);
    let first = wait_job(&transfers, |job| {
        job.state == JobState::Completed && job.item_id.as_deref() == Some(first.id.as_str())
    });
    let second = wait_job(&transfers, |job| {
        job.state == JobState::Completed && job.item_id.as_deref() == Some(second.id.as_str())
    });
    fixture.join().unwrap();
    assert_eq!(fs::read(first.path().unwrap()).unwrap(), body);
    assert_eq!(fs::read(second.path().unwrap()).unwrap(), body);
}

#[test]
fn speed_limit_validates_and_persists_across_reopens() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("stow.sqlite3");
    let library = Arc::new(Library::open(&database).unwrap());
    let transfers = Transfers::open(Arc::clone(&library), Some(temp.path().to_owned())).unwrap();
    assert_eq!(
        transfers
            .update_speed_limit(Some(8 * 1024))
            .unwrap_err()
            .code,
        "invalid_speed_limit"
    );
    assert_eq!(
        transfers
            .update_speed_limit(Some(2 * 1024 * 1024 * 1024))
            .unwrap_err()
            .code,
        "invalid_speed_limit"
    );
    assert_eq!(
        transfers
            .update_speed_limit(Some(256 * 1024))
            .unwrap()
            .speed_limit,
        Some(256 * 1024)
    );
    drop(transfers);
    drop(library);
    let library = Arc::new(Library::open(&database).unwrap());
    assert_eq!(library.settings().unwrap().speed_limit, Some(256 * 1024));
    let transfers = Transfers::open(Arc::clone(&library), Some(temp.path().to_owned())).unwrap();
    assert_eq!(
        transfers.update_speed_limit(None).unwrap().speed_limit,
        None
    );
}

#[test]
fn remove_jobs_removes_every_non_active_attempt() {
    let library = Library::open(Path::new(":memory:")).unwrap();
    library
        .write(|tx| {
            for (index, state) in [
                "failed",
                "completed",
                "queued",
                "canceled",
                "interrupted",
                "requires_browser",
                "downloading",
            ]
            .iter()
            .enumerate()
            {
                tx.execute(
                    "INSERT INTO download_jobs(id, item_id, label, host, state, directory)
                     VALUES (?1, NULL, 'File', 'host', ?2, '')",
                    rusqlite::params![format!("job-{index}"), state],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let ids: Vec<String> = (0..7).map(|index| format!("job-{index}")).collect();
    assert_eq!(library.delete_jobs(&ids).unwrap(), 5);
    let remaining: Vec<String> = library
        .jobs()
        .unwrap()
        .into_iter()
        .map(|job| job.id)
        .collect();
    assert_eq!(remaining, ["job-6", "job-2"]);
    assert_eq!(library.delete_jobs(&ids).unwrap(), 0);
}

/// One recorded connection to the range fixture.
#[derive(Debug)]
struct SeenRequest {
    /// Parsed `Range: bytes=a-b` as (start, end-exclusive); `open` marks an
    /// unbounded `a-` request.
    range: Option<(u64, u64)>,
    open: bool,
    if_range: Option<String>,
}

struct RangeFixture {
    address: std::net::SocketAddr,
    seen: Arc<Mutex<Vec<SeenRequest>>>,
    peak: Arc<AtomicUsize>,
}

/// Serve `body` to any number of connections. With `ranges`, responses carry
/// `Accept-Ranges` plus a strong ETag validator, and Range requests get an
/// exact 206. `slow` makes the given file-offset window write at `slow` rate
/// per 16 KiB chunk (work-stealing tests); `refuse` answers every Range
/// request with 503 so only the original connection can finish the file.
fn range_fixture(
    body: Vec<u8>,
    ranges: bool,
    delay: Duration,
    slow: Option<(u64, u64, Duration)>,
    refuse: Option<&'static str>,
) -> RangeFixture {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::<SeenRequest>::new()));
    let peak = Arc::new(AtomicUsize::new(0));
    let live = Arc::new(AtomicUsize::new(0));
    let fixture_seen = Arc::clone(&seen);
    let fixture_peak = Arc::clone(&peak);
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let Ok(mut connection) = connection else {
                break;
            };
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .ok();
            let (seen, peak, live, body) = (
                Arc::clone(&seen),
                Arc::clone(&peak),
                Arc::clone(&live),
                body.clone(),
            );
            std::thread::spawn(move || {
                let request = read_request(&connection);
                let mut open = false;
                let range = request.header("range").and_then(|value| {
                    let value = value.strip_prefix("bytes=")?;
                    let (start, end) = value.split_once('-')?;
                    let start = start.parse::<u64>().ok()?;
                    let end = if end.is_empty() {
                        open = true;
                        body.len() as u64
                    } else {
                        end.parse::<u64>().ok()?.checked_add(1)?
                    };
                    Some((start, end))
                });
                seen.lock().unwrap().push(SeenRequest {
                    range,
                    open,
                    if_range: request.header("if-range").map(str::to_owned),
                });
                if let Some(status) = refuse
                    && range.is_some()
                {
                    let _ = connection.write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    );
                    return;
                }
                let concurrent = live.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(concurrent, Ordering::SeqCst);
                let (status, offset, slice): (&str, u64, &[u8]) = match range {
                    Some((start, end)) => (
                        "206 Partial Content",
                        start,
                        &body[start as usize..end.min(body.len() as u64) as usize],
                    ),
                    None => ("200 OK", 0, &body),
                };
                let mut head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\n\
                     Content-Length: {}\r\nConnection: close\r\n",
                    slice.len()
                );
                if ranges {
                    head.push_str("Accept-Ranges: bytes\r\nETag: \"stow-v1\"\r\n");
                }
                if let Some((start, end)) = range {
                    head.push_str(&format!(
                        "Content-Range: bytes {}-{}/{}\r\n",
                        start,
                        end - 1,
                        body.len()
                    ));
                }
                head.push_str("\r\n");
                if connection.write_all(head.as_bytes()).is_err() {
                    live.fetch_sub(1, Ordering::SeqCst);
                    return;
                }
                let mut at = offset;
                for chunk in slice.chunks(16 * 1024) {
                    let pause = match slow {
                        Some((from, until, slow)) if at >= from && at < until => slow,
                        _ => delay,
                    };
                    std::thread::sleep(pause);
                    at += chunk.len() as u64;
                    if connection.write_all(chunk).is_err() {
                        break;
                    }
                }
                live.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    RangeFixture {
        address,
        seen: fixture_seen,
        peak: fixture_peak,
    }
}

fn transfers_on(library: &Arc<Library>, root: &Path) -> Arc<Transfers> {
    Transfers::open(Arc::clone(library), Some(root.to_owned())).unwrap()
}

#[test]
fn a_segmented_download_spreads_across_connections_and_matches_bytes() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(8 * 1024 * 1024);
    let fixture = range_fixture(body.clone(), true, Duration::from_millis(12), None, None);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = fixture.seen.lock().unwrap();
    let ranged: Vec<&SeenRequest> = seen
        .iter()
        .filter(|request| request.range.is_some())
        .collect();
    assert!(
        ranged.len() >= 4,
        "expected parallel range connections: {seen:?}"
    );
    assert!(
        ranged
            .iter()
            .all(|request| request.if_range.as_deref() == Some("\"stow-v1\""))
    );
    assert!(
        ranged.iter().all(|request| !request.open),
        "segment requests must use closed ranges"
    );
    assert!(fixture.peak.load(Ordering::SeqCst) >= 4);
}

#[test]
fn pausing_and_resuming_a_segmented_download_reopens_unfinished_segments() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(4 * 1024 * 1024);
    let fixture = range_fixture(body.clone(), true, Duration::from_millis(20), None, None);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let running = wait_job(&transfers, |job| {
        job.state == JobState::Downloading && job.downloaded_bytes >= 512 * 1024
    });
    let asked = std::time::Instant::now();
    transfers.pause(&running.id).unwrap();
    let paused = wait_job(&transfers, |job| job.state == JobState::Paused);
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "pause took {:?}",
        asked.elapsed()
    );
    assert!(paused.resumable);
    let before = fixture.seen.lock().unwrap().len();
    transfers.resume(&paused.id).unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = fixture.seen.lock().unwrap();
    let resumed: Vec<&SeenRequest> = seen[before..]
        .iter()
        .filter(|request| request.range.is_some())
        .collect();
    assert!(!resumed.is_empty(), "resume must reopen range connections");
    assert!(
        resumed
            .iter()
            .all(|request| request.if_range.as_deref() == Some("\"stow-v1\"") && !request.open)
    );
    // Reopened segments continue mid-segment, not at an initial boundary.
    assert!(
        resumed
            .iter()
            .any(|request| request.range.unwrap().0 % (1024 * 1024) != 0)
    );
}

#[test]
fn a_server_refusing_ranges_completes_on_the_first_connection() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(3 * 1024 * 1024);
    let fixture = range_fixture(
        body.clone(),
        true,
        Duration::from_millis(15),
        None,
        Some("503 Service Unavailable"),
    );
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = fixture.seen.lock().unwrap();
    assert!(
        seen.iter().any(|request| request.range.is_some()),
        "a range request must have been refused for this test to mean anything"
    );
}

#[test]
fn extra_connections_answered_with_403_leave_the_first_to_finish() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(3 * 1024 * 1024);
    let fixture = range_fixture(
        body.clone(),
        true,
        Duration::from_millis(5),
        None,
        Some("403 Forbidden"),
    );
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| {
        job.state == JobState::Completed || job.state == JobState::Failed
    });
    assert_eq!(done.state, JobState::Completed, "{:?}", done.message);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    assert!(
        fixture
            .seen
            .lock()
            .unwrap()
            .iter()
            .any(|request| request.range.is_some()),
        "a range request must have been refused for this test to mean anything"
    );
}

#[test]
fn a_file_without_range_support_downloads_over_one_connection() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(3 * 1024 * 1024);
    let fixture = range_fixture(body.clone(), false, Duration::ZERO, None, None);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = fixture.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].range.is_none());
}

#[test]
fn finished_connections_steal_the_largest_unfinished_segment() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(6 * 1024 * 1024);
    // Six 1 MiB segments; segment two is artificially slow so idle workers
    // steal its tail.
    let slow = Some((2 * 1024 * 1024, 3 * 1024 * 1024, Duration::from_millis(100)));
    let fixture = range_fixture(body.clone(), true, Duration::ZERO, slow, None);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = fixture.seen.lock().unwrap();
    // A stolen request starts strictly inside the slow segment's span.
    assert!(
        seen.iter().any(|request| {
            request
                .range
                .is_some_and(|(start, _)| start > 2 * 1024 * 1024 && start < 3 * 1024 * 1024)
        }),
        "no stolen range request: {seen:?}"
    );
}

#[test]
fn the_speed_limit_applies_across_all_connections() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(2 * 1024 * 1024 + 512 * 1024);
    let fixture = range_fixture(body.clone(), true, Duration::ZERO, None, None);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{}/big.bin", fixture.address),
            "",
            false,
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers.update_speed_limit(Some(512 * 1024)).unwrap();
    let started = std::time::Instant::now();
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    let elapsed = started.elapsed();
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    // 2.5 MiB at 512 KiB/s takes ~5 s of throttle time.
    assert!(elapsed >= Duration::from_secs(3), "too fast: {elapsed:?}");
    assert!(elapsed <= Duration::from_secs(15), "too slow: {elapsed:?}");
}

/// Serve sequential jobs and record the request path order: the ground truth
/// for which queued job the pump started first.
fn ordered_server(count: usize) -> (std::net::SocketAddr, Arc<Mutex<Vec<String>>>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let order = Arc::clone(&order);
        std::thread::spawn(move || {
            for index in 0..count {
                let (mut connection, _) = server.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let request = read_request(&connection);
                order.lock().unwrap().push(
                    request
                        .line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .to_owned(),
                );
                let body = payload(if index == 0 { 96 * 1024 } else { 8 * 1024 });
                connection
                    .write_all(
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len())
                            .as_bytes(),
                    )
                    .unwrap();
                if index == 0 {
                    dribble(&mut connection, &body, 8 * 1024);
                } else {
                    connection.write_all(&body).unwrap();
                }
            }
        });
    }
    (address, order)
}

fn all_completed(transfers: &Arc<Transfers>) -> Job {
    wait_job(transfers, |job| {
        job.state == JobState::Completed
            && transfers
                .jobs()
                .unwrap()
                .iter()
                .all(|job| job.state == JobState::Completed)
    })
}

#[test]
fn higher_priority_work_starts_first_within_the_concurrency_limit() {
    let files = tempfile::tempdir().unwrap();
    let (address, order) = ordered_server(3);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let mut item_ids = Vec::new();
    for (name, label) in [
        ("first.bin", "First"),
        ("low.bin", "Low"),
        ("high.bin", "High"),
    ] {
        item_ids.push(
            library
                .add_item(&batch.id, &format!("http://{address}/{name}"), label, false)
                .unwrap()
                .id,
        );
    }
    let transfers = transfers_on(&library, files.path());
    transfers.update_concurrency(1).unwrap();
    transfers
        .enqueue(
            None,
            &[item_ids[0].clone()],
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    wait_job(&transfers, |job| job.state == JobState::Downloading);
    transfers
        .enqueue(None, &[item_ids[1].clone()], Intent::Start, Priority::Low)
        .unwrap();
    transfers
        .enqueue(None, &[item_ids[2].clone()], Intent::Start, Priority::High)
        .unwrap();
    all_completed(&transfers);
    assert_eq!(
        order.lock().unwrap().as_slice(),
        ["/first.bin", "/high.bin", "/low.bin"]
    );
}

#[test]
fn set_job_priority_reorders_queued_work() {
    let files = tempfile::tempdir().unwrap();
    let (address, order) = ordered_server(3);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let mut item_ids = Vec::new();
    for name in ["first.bin", "earlier.bin", "later.bin"] {
        item_ids.push(
            library
                .add_item(&batch.id, &format!("http://{address}/{name}"), "", false)
                .unwrap()
                .id,
        );
    }
    let transfers = transfers_on(&library, files.path());
    transfers.update_concurrency(1).unwrap();
    transfers
        .enqueue(
            None,
            &[item_ids[0].clone()],
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    wait_job(&transfers, |job| job.state == JobState::Downloading);
    transfers
        .enqueue(
            None,
            &[item_ids[1].clone()],
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    transfers
        .enqueue(
            None,
            &[item_ids[2].clone()],
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    // FIFO alone would start earlier.bin; raising later.bin flips the order.
    let later = library
        .jobs()
        .unwrap()
        .into_iter()
        .find(|job| job.item_id.as_deref() == Some(item_ids[2].as_str()))
        .unwrap();
    assert_eq!(later.priority, Priority::Normal);
    transfers
        .set_job_priority(&later.id, Priority::High)
        .unwrap();
    all_completed(&transfers);
    assert_eq!(
        order.lock().unwrap().as_slice(),
        ["/first.bin", "/later.bin", "/earlier.bin"]
    );
}

/// Serve `count` sequential small downloads, the first one slow enough to
/// keep the single concurrency slot busy while other jobs queue.
fn sequential_server(count: usize, body: &[u8]) -> std::net::SocketAddr {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let body = body.to_owned();
    std::thread::spawn(move || {
        for index in 0..count {
            let (mut connection, _) = server.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let _ = read_request(&connection);
            connection
                .write_all(
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(),
                )
                .unwrap();
            if index + 1 < count {
                // Keep earlier requests slow so following jobs stay queued.
                dribble(&mut connection, &body, 4 * 1024);
            } else {
                connection.write_all(&body).unwrap();
            }
        }
    });
    address
}

fn add_and_start(
    library: &Arc<Library>,
    transfers: &Arc<Transfers>,
    batch: &str,
    url: &str,
) -> String {
    let item = library.add_item(batch, url, "", false).unwrap();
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

#[test]
fn rename_move_and_remove_manage_completed_files() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    let body = payload(24 * 1024);
    let address = sequential_server(5, &body);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let transfers = transfers_on(&library, &root);

    // Rename in place; collision is an error, never an overwrite.
    add_and_start(
        &library,
        &transfers,
        &batch.id,
        &format!("http://{address}/one.bin"),
    );
    let job = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(
        transfers
            .rename_job(&job.id, "  renamed report.bin ")
            .unwrap(),
        "renamed report.bin"
    );
    let job = transfers.job(&job.id).unwrap();
    assert_eq!(job.filename.as_deref(), Some("renamed report.bin"));
    assert_eq!(fs::read(job.path().unwrap()).unwrap(), body);
    // A case-only change names the same file on Windows — allowed.
    assert_eq!(
        transfers.rename_job(&job.id, "Renamed Report.BIN").unwrap(),
        "Renamed Report.BIN"
    );
    let job = transfers.job(&job.id).unwrap();
    assert_eq!(job.filename.as_deref(), Some("Renamed Report.BIN"));
    assert!(job.path().unwrap().is_file());
    fs::write(root.join("taken.bin"), b"occupied").unwrap();
    let collision = transfers.rename_job(&job.id, "taken.bin").unwrap_err();
    assert_eq!(collision.code, "name_taken");
    assert_eq!(fs::read(root.join("taken.bin")).unwrap(), b"occupied");
    assert_eq!(
        transfers.rename_job(&job.id, "   ").unwrap_err().code,
        "invalid_name"
    );

    // Move to another folder; an existing file gets numbered, not clobbered.
    add_and_start(
        &library,
        &transfers,
        &batch.id,
        &format!("http://{address}/two.bin"),
    );
    let job = wait_job(&transfers, |job| {
        job.state == JobState::Completed && job.filename.as_deref() == Some("two.bin")
    });
    let moved_to = root.join("Elsewhere");
    fs::create_dir(&moved_to).unwrap();
    fs::write(moved_to.join("two.bin"), b"occupied").unwrap();
    let job = transfers.move_job_file(&job.id, &moved_to).unwrap();
    assert_eq!(job.directory, files::directory(&moved_to).unwrap());
    assert_eq!(job.filename.as_deref(), Some("two (1).bin"));
    assert_eq!(fs::read(job.path().unwrap()).unwrap(), body);
    assert_eq!(fs::read(moved_to.join("two.bin")).unwrap(), b"occupied");

    // A requested name on a still-queued job applies at publish.
    transfers.update_concurrency(1).unwrap();
    add_and_start(
        &library,
        &transfers,
        &batch.id,
        &format!("http://{address}/three.bin"),
    );
    add_and_start(
        &library,
        &transfers,
        &batch.id,
        &format!("http://{address}/four.bin"),
    );
    let queued = library
        .jobs()
        .unwrap()
        .into_iter()
        .find(|job| job.state == JobState::Queued)
        .unwrap();
    transfers.rename_job(&queued.id, "chosen.bin").unwrap();
    all_completed(&transfers);
    let named = transfers.job(&queued.id).unwrap();
    assert_eq!(named.filename.as_deref(), Some("chosen.bin"));
    assert_eq!(fs::read(named.path().unwrap()).unwrap(), body);
}

#[test]
fn removing_jobs_recycles_files_and_frees_the_item() {
    let files = tempfile::tempdir().unwrap();
    let root = files.path().to_owned();
    let body = payload(24 * 1024);
    let address = sequential_server(3, &body);
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let transfers = transfers_on(&library, &root);

    // Removing a completed entry keeps the file and frees the item.
    let item = library
        .add_item(&batch.id, &format!("http://{address}/keep.bin"), "", false)
        .unwrap();
    transfers
        .enqueue(
            None,
            std::slice::from_ref(&item.id),
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    let job = wait_job(&transfers, |job| job.state == JobState::Completed);
    let path = job.path().unwrap();
    assert_eq!(
        transfers
            .remove_jobs(std::slice::from_ref(&job.id), false)
            .unwrap(),
        1
    );
    assert!(path.is_file());
    assert!(
        library
            .preview(&batch.id, None)
            .unwrap()
            .ids
            .contains(&item.id)
    );

    // delete_files sends the managed file to the Recycle Bin (Windows only).
    let item = library
        .add_item(&batch.id, &format!("http://{address}/gone.bin"), "", false)
        .unwrap();
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let job = wait_job(&transfers, |job| {
        job.state == JobState::Completed && job.filename.as_deref() == Some("gone.bin")
    });
    let path = job.path().unwrap();
    #[cfg(windows)]
    {
        assert_eq!(
            transfers
                .remove_jobs(std::slice::from_ref(&job.id), true)
                .unwrap(),
            1
        );
        assert!(!path.exists(), "the file should have been recycled");
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        let _ = transfers.remove_jobs(std::slice::from_ref(&job.id), false);
    }
}

#[cfg(windows)]
#[test]
fn a_saved_session_downloads_again_without_the_browser() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(24 * 1024);
    // The saved URL requires the stored cookie; the original URL stays
    // browser-only.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture_body = body.clone();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut connection, _) = server.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let request = read_request(&connection);
            if request.line.starts_with("GET /confirmed.bin ")
                && request.header("cookie") == Some("stow-session=1")
            {
                connection
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                            fixture_body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                connection.write_all(&fixture_body).unwrap();
            } else {
                connection
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
            }
        }
    });
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/original.bin"),
            "",
            false,
        )
        .unwrap();
    library
        .save_item_session(
            &item.id,
            &format!("http://{address}/confirmed.bin"),
            &crate::sessions::SessionValues {
                cookie: Some("stow-session=1".to_owned()),
                user_agent: None,
                referer: None,
            },
        )
        .unwrap();
    let item = library.detail(&batch.id).unwrap().items[0].id.clone();
    assert!(library.detail(&batch.id).unwrap().items[0].has_session);
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(None, &[item], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
}

#[cfg(windows)]
#[test]
fn a_stale_saved_session_becomes_requires_browser_and_is_deleted() {
    let files = tempfile::tempdir().unwrap();
    // Both the saved URL and the original URL answer HTML login pages.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut connection, _) = server.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let _ = read_request(&connection);
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 16\r\n\r\n<html>login pg</html>")
                .unwrap();
        }
    });
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/original.bin"),
            "",
            false,
        )
        .unwrap();
    library
        .save_item_session(
            &item.id,
            &format!("http://{address}/confirmed.bin"),
            &crate::sessions::SessionValues {
                cookie: Some("stow-session=1".to_owned()),
                user_agent: None,
                referer: None,
            },
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(
            None,
            std::slice::from_ref(&item.id),
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    let job = wait_job(&transfers, |job| job.state == JobState::RequiresBrowser);
    assert_eq!(job.state, JobState::RequiresBrowser);
    assert!(
        library.load_item_session(&item.id).unwrap().is_none(),
        "the stale session should have been deleted"
    );
}

#[cfg(windows)]
#[test]
fn remember_sessions_and_forget_sessions_control_saved_sessions() {
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(&batch.id, "http://127.0.0.1/file.bin", "", false)
        .unwrap();
    let other = library
        .add_item(&batch.id, "http://127.0.0.1/other.bin", "", false)
        .unwrap();
    let session = crate::sessions::SessionValues {
        cookie: Some("a=1".to_owned()),
        user_agent: None,
        referer: None,
    };
    library
        .save_item_session(&item.id, "http://127.0.0.1/confirmed.bin", &session)
        .unwrap();
    library
        .save_item_session(&other.id, "http://127.0.0.1/confirmed2.bin", &session)
        .unwrap();
    assert!(library.load_item_session(&item.id).unwrap().is_some());

    // Forgetting a single item only removes that item's session.
    library.forget_sessions(Some(item.id.as_str())).unwrap();
    assert!(library.load_item_session(&item.id).unwrap().is_none());
    assert!(library.load_item_session(&other.id).unwrap().is_some());

    // Turning the setting off deletes every saved session.
    library.update_remember_sessions(false).unwrap();
    assert!(!library.settings().unwrap().remember_sessions);
    assert!(library.load_item_session(&other.id).unwrap().is_none());
    library.update_remember_sessions(true).unwrap();
    assert!(library.settings().unwrap().remember_sessions);
}

#[test]
fn an_html_share_page_resolves_to_the_real_file_without_a_browser() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(24 * 1024);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let fixture_body = body.clone();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut connection, _) = server.accept().unwrap();
            connection
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let request = read_request(&connection);
            if request.line.starts_with("GET /file/abc123 ") {
                let page = format!(
                    "<html><a id=\"downloadButton\" href=\"http://{address}/dl.bin\">Download</a></html>"
                );
                connection
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{page}",
                            page.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
            } else {
                connection
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                            fixture_body.len()
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                connection.write_all(&fixture_body).unwrap();
            }
        }
    });
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/file/abc123"),
            "",
            false,
        )
        .unwrap();
    // The test resolver trusts the fixture host for MediaFire/Drive rules.
    let transfers = Transfers::open_with_engine(
        Arc::clone(&library),
        Some(files.path().to_owned()),
        engine::HttpEngine::for_test(vec!["127.0.0.1".to_owned()]),
    )
    .unwrap();
    transfers
        .enqueue(None, &[item.id], Intent::Start, Priority::Normal)
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
}

#[cfg(windows)]
#[test]
fn a_saved_session_sends_its_cookie_only_to_the_session_host() {
    let files = tempfile::tempdir().unwrap();
    let body = payload(24 * 1024);
    // One listener serves both URLs: "localhost" and "127.0.0.1" reach it but
    // compare as different hosts. The saved URL answers HTML so the engine
    // falls back to the original link on the other host.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
    {
        let seen = Arc::clone(&seen);
        let body = body.clone();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut connection, _) = server.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let request = read_request(&connection);
                let path = request
                    .line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned();
                seen.lock()
                    .unwrap()
                    .push((path.clone(), request.header("cookie").map(str::to_owned)));
                if path == "/confirmed.bin" {
                    connection
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 16\r\n\r\n<html>login pg</html>")
                        .unwrap();
                } else {
                    connection
                        .write_all(
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len())
                                .as_bytes(),
                        )
                        .unwrap();
                    connection.write_all(&body).unwrap();
                }
            }
        });
    }
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(
            &batch.id,
            &format!("http://{address}/original.bin"),
            "",
            false,
        )
        .unwrap();
    library
        .save_item_session(
            &item.id,
            &format!("http://localhost:{}/confirmed.bin", address.port()),
            &crate::sessions::SessionValues {
                cookie: Some("stow-session=1".to_owned()),
                user_agent: None,
                referer: None,
            },
        )
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    transfers
        .enqueue(
            None,
            std::slice::from_ref(&item.id),
            Intent::Start,
            Priority::Normal,
        )
        .unwrap();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    // Same host as the saved URL: the cookie goes out.
    assert_eq!(seen[0].0, "/confirmed.bin");
    assert_eq!(seen[0].1.as_deref(), Some("stow-session=1"));
    // Different host (127.0.0.1 vs localhost): the cookie stays home.
    assert_eq!(seen[1].0, "/original.bin");
    assert_eq!(seen[1].1, None);
}

#[test]
fn a_folder_chosen_for_a_batch_receives_its_downloads_and_open_windows_hear_of_it() {
    let body = payload(2048);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let served = body.clone();
    let fixture = std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        read_request(&connection);
        connection
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    served.len()
                )
                .as_bytes(),
            )
            .unwrap();
        connection.write_all(&served).unwrap();
    });
    let files = tempfile::tempdir().unwrap();
    let chosen = tempfile::tempdir().unwrap();
    let library = Arc::new(Library::open(Path::new(":memory:")).unwrap());
    let batch = library.create_batch().unwrap();
    let item = library
        .add_item(&batch.id, &format!("http://{address}/small.bin"), "", false)
        .unwrap();
    let transfers = transfers_on(&library, files.path());
    let mut changes = library.watch_jobs();
    assert!(!changes.has_changed().unwrap());
    assert_eq!(
        transfers
            .enqueue_to(
                Some(&batch.id),
                std::slice::from_ref(&item.id),
                Intent::Start,
                Priority::Normal,
                Some(&chosen.path().join("missing")),
            )
            .err(),
        Some(Fault::STORAGE)
    );
    transfers
        .enqueue_to(
            Some(&batch.id),
            &[item.id],
            Intent::Start,
            Priority::Normal,
            Some(chosen.path()),
        )
        .unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    let done = wait_job(&transfers, |job| job.state == JobState::Completed);
    fixture.join().unwrap();
    assert!(
        changes.has_changed().unwrap(),
        "finishing a download is a change"
    );
    assert_eq!(done.directory, files::directory(chosen.path()).unwrap());
    assert_eq!(fs::read(done.path().unwrap()).unwrap(), body);
    assert!(fs::read_dir(files.path()).unwrap().next().is_none());
}
