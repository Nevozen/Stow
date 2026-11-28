use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    sync::Arc,
    time::Duration,
};

use super::*;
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
        .enqueue(Some(&batch.id), &ids, Intent::Start)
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

struct Request {
    line: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn read_request(connection: &std::net::TcpStream) -> Request {
    let mut reader = BufReader::new(connection);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut request = Request {
        line: line.trim_end().to_owned(),
        headers: Vec::new(),
    };
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return request;
        }
        let (name, value) = trimmed.split_once(':').unwrap();
        request
            .headers
            .push((name.trim().to_owned(), value.trim().to_owned()));
    }
}

fn wait_job(transfers: &Arc<Transfers>, probe: impl Fn(&Job) -> bool) -> Job {
    tauri::async_runtime::block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(job) = transfers.jobs().unwrap().into_iter().find(|job| probe(job)) {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("timed out waiting for the transfer state")
    })
}

fn payload(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|index| (index % 251) as u8).collect()
}

fn dribble(connection: &mut std::net::TcpStream, body: &[u8], first: usize) {
    if connection.write_all(&body[..first]).is_err() {
        return;
    }
    for chunk in body[first..].chunks(4 * 1024) {
        std::thread::sleep(Duration::from_millis(80));
        if connection.write_all(chunk).is_err() {
            return;
        }
    }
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
    transfers.enqueue(None, &[item.id], Intent::Start).unwrap();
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
    transfers.enqueue(None, &[item.id], Intent::Start).unwrap();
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
        .enqueue(None, &[first.id.clone(), second.id.clone()], Intent::Start)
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
fn clear_jobs_removes_only_stopped_attempts() {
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
    assert_eq!(library.clear_jobs(&ids).unwrap(), 4);
    let remaining: Vec<String> = library
        .jobs()
        .unwrap()
        .into_iter()
        .map(|job| job.id)
        .collect();
    assert_eq!(remaining, ["job-6", "job-2", "job-1"]);
    assert_eq!(library.clear_jobs(&ids).unwrap(), 0);
}
