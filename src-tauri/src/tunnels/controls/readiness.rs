use super::logs::Output;
use serde::Deserialize;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpStream},
    process::Child,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Default, Copy, Clone)]
pub(super) struct Endpoint {
    connector: Option<Uuid>,
    port: Option<u16>,
    pub rejected: bool,
}

pub(super) struct Watch {
    pub endpoint: Arc<Mutex<Endpoint>>,
    pub readers: [thread::JoinHandle<()>; 2],
}

impl Endpoint {
    pub fn watch(child: &mut Child, output: Output) -> Result<Watch, ()> {
        let endpoint = Arc::new(Mutex::new(Self::default()));
        let stdout = drain(
            child.stdout.take().unwrap(),
            endpoint.clone(),
            output.clone(),
            "stdout",
        )?;
        let stderr = drain(
            child.stderr.take().unwrap(),
            endpoint.clone(),
            output,
            "stderr",
        )?;
        Ok(Watch {
            endpoint,
            readers: [stdout, stderr],
        })
    }

    pub fn complete(self) -> bool {
        self.connector.is_some() && self.port.is_some()
    }

    pub fn ready(self) -> Option<bool> {
        let timeout = Duration::from_millis(750);
        let deadline = Instant::now() + timeout;
        let mut socket =
            TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port?).into(), timeout).ok()?;
        socket.set_write_timeout(Some(timeout)).ok()?;
        socket
            .write_all(b"GET /ready HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .ok()?;
        let mut data = [0; 8192];
        let mut size = 0;
        loop {
            socket
                .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
                .ok()?;
            let n = socket.read(&mut data[size..]).ok()?;
            if n == 0 {
                break;
            }
            size += n;
            if size == data.len() {
                return None;
            }
        }
        let (header, body) = std::str::from_utf8(&data[..size])
            .ok()?
            .split_once("\r\n\r\n")?;
        let code = header.lines().next()?.split_whitespace().nth(1)?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Response {
            status: u16,
            connector_id: String,
            ready_connections: u32,
        }
        let response: Response = serde_json::from_str(body).ok()?;
        if self.connector? != Uuid::parse_str(&response.connector_id).ok()? {
            return None;
        }
        match (code, response.status, response.ready_connections) {
            ("200", 200, 1..) => Some(true),
            ("503", 503, 0) => Some(false),
            _ => None,
        }
    }
}

// Discard oversized lines in bounded chunks.
fn drain(
    pipe: impl Read + Send + 'static,
    endpoint: Arc<Mutex<Endpoint>>,
    output: Output,
    stream: &'static str,
) -> Result<thread::JoinHandle<()>, ()> {
    thread::Builder::new()
        .spawn(move || {
            let mut reader = BufReader::new(pipe);
            let mut line = Vec::new();
            let mut skipping = false;
            loop {
                line.clear();
                let Ok(1..) = reader.by_ref().take(16384).read_until(b'\n', &mut line) else {
                    break;
                };
                if line.len() == 16384 && !line.ends_with(b"\n") {
                    skipping = true;
                    continue;
                }
                if std::mem::take(&mut skipping) {
                    continue;
                }
                if let Ok(text) = std::str::from_utf8(&line) {
                    output.publish(stream, text.trim_end_matches(['\r', '\n']));
                }
                #[derive(Deserialize)]
                struct Log {
                    message: String,
                    error: Option<String>,
                }
                let Ok(Log { message, error }) = serde_json::from_slice(&line) else {
                    continue;
                };
                if super::retry::rejected(&message, error.as_deref()) {
                    endpoint.lock().unwrap().rejected = true;
                } else if message == "Registered tunnel connection" {
                    // Registration supersedes a prior rejection even if the child
                    // exits before /ready can confirm a live connection.
                    endpoint.lock().unwrap().rejected = false;
                }
                if let Some(id) = message
                    .strip_prefix("Generated Connector ID: ")
                    .and_then(|v| Uuid::parse_str(v).ok())
                    .filter(|v| !v.is_nil())
                {
                    endpoint.lock().unwrap().connector.get_or_insert(id);
                }
                if let Some(port) = message
                    .strip_prefix("Starting metrics server on 127.0.0.1:")
                    .and_then(|v| v.strip_suffix("/metrics"))
                    .and_then(|v| v.parse().ok())
                    .filter(|v: &u16| *v != 0)
                {
                    endpoint.lock().unwrap().port.get_or_insert(port);
                }
            }
        })
        .map_err(|_| ())
}
