//! Shared local-server fixtures for transfer and browser tests.

use std::{
    io::{BufRead, BufReader, Write},
    sync::Arc,
    time::Duration,
};

use super::{Job, Transfers};

pub(crate) struct Request {
    pub(crate) line: String,
    pub(crate) headers: Vec<(String, String)>,
}

impl Request {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub(crate) fn read_request(connection: &std::net::TcpStream) -> Request {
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

pub(crate) fn wait_job(transfers: &Arc<Transfers>, probe: impl Fn(&Job) -> bool) -> Job {
    tauri::async_runtime::block_on(async {
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(job) = transfers.jobs().unwrap().into_iter().find(|job| probe(job)) {
                    return job;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        match result {
            Ok(job) => job,
            Err(_) => {
                let states: Vec<String> = transfers
                    .jobs()
                    .unwrap_or_default()
                    .iter()
                    .map(|job| {
                        format!(
                            "{:?} {} {}B {}",
                            job.state,
                            job.id,
                            job.downloaded_bytes,
                            job.message.as_deref().unwrap_or("")
                        )
                    })
                    .collect();
                panic!("timed out waiting for the transfer state; jobs: {states:?}")
            }
        }
    })
}

pub(crate) fn payload(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|index| (index % 251) as u8).collect()
}

pub(crate) fn dribble(connection: &mut std::net::TcpStream, body: &[u8], first: usize) {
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
