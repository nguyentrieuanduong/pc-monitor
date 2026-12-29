//! One thread serves every browser. With no page open it sleeps and reads nothing.

use crate::calc::write_json;
use crate::http::{self, Request};
use crate::plug_events::PlugEvents;
use crate::sampler::Sampler;
use crate::win::{poll, PollFd};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::time::{Duration, Instant};

const MAX_CLIENTS: usize = 16;
const INTERVAL: Duration = Duration::from_secs(2);
/// Loads need two readings, so the first sample comes this long after connecting.
const FIRST_SAMPLE: Duration = Duration::from_millis(300);
/// Browsers open spare connections and may never use them.
const QUIET_LIMIT: Duration = Duration::from_secs(10);

const PAGE: &str = include_str!("../web/page.html");
const SCRIPT: &str = include_str!("../web/app.js");
const STYLE: &str = include_str!("../web/style.css");

const HEADERS: &str = "Cache-Control: no-store\r\n\
    X-Content-Type-Options: nosniff\r\n\
    X-Frame-Options: DENY\r\n\
    Referrer-Policy: no-referrer\r\n\
    Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src data:\r\n";

struct Client {
    socket: TcpStream,
    request: Vec<u8>,
    streaming: bool,
    active: Instant,
}

/// Runs until the listening socket fails.
pub fn run(listener: TcpListener, plugs: Option<PlugEvents>) -> std::io::Error {
    match serve(listener, plugs) {
        Ok(never) => match never {},
        Err(e) => e,
    }
}

fn serve(listener: TcpListener, plugs: Option<PlugEvents>) -> std::io::Result<std::convert::Infallible> {
    listener.set_nonblocking(true)?;
    let mut clients: Vec<Client> = Vec::new();
    let mut fds: Vec<PollFd> = Vec::new();
    // Exists only while a page is watching, so idling costs no CPU and less memory.
    let mut sampler: Option<Sampler> = None;
    let mut json = String::new();
    let mut next_sample = Instant::now();
    loop {
        fds.clear();
        fds.push(PollFd::readable(listener.as_raw_socket()));
        fds.extend(clients.iter().map(|c| PollFd::readable(c.socket.as_raw_socket())));
        poll(&mut fds, wait_ms(&clients, next_sample))?;

        // Backwards, because swap_remove moves the last client into the freed place.
        for i in (0..clients.len()).rev() {
            if fds[i + 1].ready != 0 && !clients[i].handle() {
                clients.swap_remove(i);
            }
        }
        clients.retain(|c| c.streaming || c.active.elapsed() < QUIET_LIMIT);
        if fds[0].ready != 0 {
            accept(&listener, &mut clients);
        }

        if !clients.iter().any(|c| c.streaming) {
            sampler = None;
            continue;
        }
        let Some(active) = &mut sampler else {
            sampler.insert(Sampler::new()).take();
            next_sample = Instant::now() + FIRST_SAMPLE;
            continue;
        };
        if Instant::now() >= next_sample {
            let mut sample = active.take();
            sample.devices = plugs.as_ref().map(PlugEvents::report);
            write_json(&sample, &mut json);
            json.insert_str(0, "data: ");
            json.push_str("\n\n");
            clients.retain_mut(|c| !c.streaming || c.send(json.as_bytes()));
            next_sample = Instant::now() + INTERVAL;
        }
    }
}

fn wait_ms(clients: &[Client], next_sample: Instant) -> i32 {
    if clients.is_empty() {
        return -1;
    }
    let until = if clients.iter().any(|c| c.streaming) {
        next_sample.saturating_duration_since(Instant::now())
    } else {
        QUIET_LIMIT
    };
    // Rounded up so the loop does not spin through the last fraction of a millisecond.
    until.as_millis() as i32 + 1
}

fn head(status: &str, kind: &str, length: usize) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n{HEADERS}\r\n")
}

fn accept(listener: &TcpListener, clients: &mut Vec<Client>) {
    while let Ok((socket, _)) = listener.accept() {
        if clients.len() < MAX_CLIENTS && socket.set_nonblocking(true).is_ok() {
            // Only affects latency, so a refusal is harmless.
            let _ = socket.set_nodelay(true);
            clients.push(Client { socket, request: Vec::new(), streaming: false, active: Instant::now() });
        }
    }
}

impl Client {
    /// Returns false when the connection is finished.
    fn handle(&mut self) -> bool {
        let mut chunk = [0; 1024];
        loop {
            match self.socket.read(&mut chunk) {
                Ok(0) => return false,
                Ok(_) if self.streaming => continue,
                Ok(n) => self.request.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return true,
                Err(_) => return false,
            }
            let request = http::parse(&self.request);
            if request == Request::Incomplete {
                continue;
            }
            self.request.clear();
            self.active = Instant::now();
            if !self.reply(request) {
                return false;
            }
        }
    }

    fn reply(&mut self, request: Request) -> bool {
        match request {
            Request::Incomplete => true,
            Request::Page => self.respond("200 OK", "text/html; charset=utf-8", PAGE),
            Request::Script => self.respond("200 OK", "text/javascript; charset=utf-8", SCRIPT),
            Request::Style => self.respond("200 OK", "text/css", STYLE),
            Request::Stream => {
                self.streaming = true;
                self.send(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{HEADERS}\r\nretry: 2000\n\n").as_bytes())
            }
            Request::NotFound => self.respond("404 Not Found", "text/plain", ""),
            Request::MethodNotAllowed => self.respond("405 Method Not Allowed", "text/plain", "") && false,
            Request::Bad => self.respond("400 Bad Request", "text/plain", "") && false,
        }
    }

    fn respond(&mut self, status: &str, kind: &str, body: &str) -> bool {
        self.send(head(status, kind, body.len()).as_bytes()) && self.send(body.as_bytes())
    }

    /// A browser too slow to take a few kilobytes is dropped; its page reconnects by itself.
    fn send(&mut self, bytes: &[u8]) -> bool {
        self.socket.write_all(bytes).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use crate::plug_events::PlugEvents;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    fn start() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || super::run(listener, PlugEvents::watch()));
        addr
    }

    fn connect(addr: SocketAddr) -> TcpStream {
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s
    }

    fn read_until(s: &mut TcpStream, wanted: &str) -> String {
        let mut got = Vec::new();
        let mut chunk = [0; 4096];
        while !String::from_utf8_lossy(&got).contains(wanted) {
            let n = s.read(&mut chunk).unwrap_or(0);
            assert!(n > 0, "closed before {wanted:?}: {:?}", String::from_utf8_lossy(&got));
            got.extend_from_slice(&chunk[..n]);
        }
        String::from_utf8_lossy(&got).into_owned()
    }

    #[test]
    fn page_is_served() {
        let mut s = connect(start());
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert!(read_until(&mut s, "</html>").starts_with("HTTP/1.1 200 "));
    }

    // Checked before sending: ad blockers rewrite these headers even on loopback.
    #[test]
    fn responses_carry_security_headers_and_length() {
        let head = super::head("200 OK", "text/css", 42);
        assert!(head.contains("\r\nContent-Security-Policy: default-src 'none';"));
        assert!(head.contains("\r\nX-Content-Type-Options: nosniff\r\n"));
        assert!(head.contains("\r\nContent-Length: 42\r\n"));
        assert!(head.ends_with("\r\n\r\n"));
    }

    #[test]
    fn one_connection_can_send_several_requests() {
        let mut s = connect(start());
        for _ in 0..3 {
            s.write_all(b"GET /missing HTTP/1.1\r\n\r\n").unwrap();
            assert!(read_until(&mut s, "\r\n\r\n").starts_with("HTTP/1.1 404 "));
        }
    }

    #[test]
    fn stream_sends_the_first_sample_quickly_and_keeps_going() {
        let mut s = connect(start());
        let begun = Instant::now();
        s.write_all(b"GET /stream HTTP/1.1\r\n\r\n").unwrap();
        assert!(read_until(&mut s, "]}\n\n").contains("text/event-stream"));
        assert!(begun.elapsed() < Duration::from_millis(1500));
        assert!(read_until(&mut s, "]}\n\n").starts_with("data: {"));
    }

    #[test]
    fn silent_and_vanished_clients_do_not_block_others() {
        let addr = start();
        let _silent = connect(addr);
        let mut gone = connect(addr);
        gone.write_all(b"GET /stream HTTP/1.1\r\n\r\n").unwrap();
        drop(gone);
        let mut s = connect(addr);
        let begun = Instant::now();
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        read_until(&mut s, "</html>");
        assert!(begun.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn connections_above_the_cap_are_closed_and_slots_are_reused() {
        let addr = start();
        let held: Vec<_> = (0..16).map(|_| connect(addr)).collect();
        std::thread::sleep(Duration::from_millis(200));
        let mut extra = connect(addr);
        assert!(matches!(extra.read(&mut [0; 1]), Ok(0) | Err(_)));
        drop(held);
        std::thread::sleep(Duration::from_millis(200));
        let mut s = connect(addr);
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        read_until(&mut s, "</html>");
    }

    #[test]
    fn oversized_requests_are_refused_and_closed() {
        let mut s = connect(start());
        s.write_all(&[b'a'; 4096]).unwrap();
        let mut reply = Vec::new();
        if let Err(e) = s.read_to_end(&mut reply) {
            assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset, "connection was left open");
        }
        assert!(reply.is_empty() || reply.starts_with(b"HTTP/1.1 400 "));
    }
}
