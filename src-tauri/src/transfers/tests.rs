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
