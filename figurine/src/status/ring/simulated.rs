//! Loopback-only simulator. A click uses the same controller as a GPIO press.
use super::{ConnectionState, FigurineStatus, Frame, LightRing, LightRingReporter, StatusReporter};
use crate::input::{ExitCallback, InputSource};
use controller::Controller;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{Arc, OnceLock},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct WithBrowserButton {
    primary: Box<dyn InputSource>,
    controller: Arc<OnceLock<Controller>>,
}

impl InputSource for WithBrowserButton {
    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()> {
        self.primary.start(controller.clone(), exit)?;
        self.controller
            .set(controller)
            .map_err(|_| io::Error::other("Browser button already started"))
    }
}

pub(crate) fn simulated(
    primary: Box<dyn InputSource>,
) -> io::Result<(Box<dyn InputSource>, Box<dyn StatusReporter>)> {
    let ring = SimulatedRing::open()?;
    let input = WithBrowserButton {
        primary,
        controller: ring.controller.clone(),
    };
    Ok((Box::new(input), LightRingReporter::new(ring)))
}

struct SimulatedRing {
    controller: Arc<OnceLock<Controller>>,
    command: Option<JoinHandle<()>>,
    origin: String,
    listener: TcpListener,
    viewers: Vec<TcpStream>,
}

impl SimulatedRing {
    fn open() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let origin = format!("http://{}", listener.local_addr()?);
        eprintln!("Ring preview: {origin}/");
        Ok(Self {
            controller: Arc::default(),
            command: None,
            origin,
            listener,
            viewers: Vec::new(),
        })
    }

    fn press(&mut self, mut client: TcpStream, headers: &str, connected: bool) -> io::Result<()> {
        // The browser sets Origin. Reject cross-site form posts and DNS rebinding.
        let mut origins = headers.lines().filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("origin").then(|| value.trim())
        });
        if origins.next() != Some(self.origin.as_str()) || origins.next().is_some() {
            return reply(&mut client, "403 Forbidden");
        }
        let Some(controller) = self.controller.get().filter(|_| connected).cloned() else {
            return reply(&mut client, "503 Service Unavailable");
        };
        if self.command.as_ref().is_some_and(|c| !c.is_finished()) {
            return reply(&mut client, "409 Conflict");
        }
        self.finish_command();
        // Never block frame delivery on the conductor or retry a missed reply.
        self.command = Some(thread::Builder::new().name("browser-button".into()).spawn(
            move || {
                let result = match controller.toggle() {
                    Ok(()) => "204 No Content",
                    Err(error) => {
                        log::warn!("Browser button command failed: {error}");
                        "502 Bad Gateway"
                    }
                };
                let _ = reply(&mut client, result);
            },
        )?);
        Ok(())
    }

    fn finish_command(&mut self) {
        if let Some(command) = self.command.take()
            && command.join().is_err()
        {
            log::error!("Browser button worker panicked");
        }
    }

    fn connect(&mut self, mut client: TcpStream, connected: bool) -> io::Result<()> {
        let limit = Duration::from_millis(50);
        client.set_nonblocking(false)?;
        let deadline = Instant::now() + limit;
        client.set_write_timeout(Some(limit))?;
        let mut request = [0; 4096];
        let mut size = 0;
        let headers = loop {
            if size == request.len() {
                return reply(&mut client, "431 Request Header Fields Too Large");
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(());
            };
            client.set_read_timeout(Some(remaining))?;
            let n = client.read(&mut request[size..])?;
            if n == 0 {
                return Ok(());
            }
            size += n;
            if let Some(end) = request[..size].windows(4).position(|w| w == b"\r\n\r\n") {
                break &request[..end];
            }
        };
        if headers.starts_with(b"POST /toggle HTTP/") {
            let headers = std::str::from_utf8(headers).unwrap_or_default();
            return self.press(client, headers, connected);
        }
        if headers.starts_with(b"GET / HTTP/") {
            client.write_all(b"HTTP/1.1 200 OK\r\nX-Frame-Options: DENY\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
            client.write_all(include_bytes!("preview.html"))?;
        } else if headers.starts_with(b"GET /frames HTTP/") {
            // Leave room for a reload while the old stream closes.
            if self.viewers.len() >= 4 {
                client.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
                return Ok(());
            }
            client.set_nodelay(true)?;
            client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
            self.viewers.push(client);
        } else {
            client.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")?;
        }
        Ok(())
    }
}

fn reply(client: &mut TcpStream, status: &str) -> io::Result<()> {
    write!(client, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n")
}

impl Drop for SimulatedRing {
    fn drop(&mut self) {
        self.finish_command();
    }
}

impl LightRing for SimulatedRing {
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()> {
        match self.listener.accept() {
            Ok((client, _)) => {
                if let Err(error) =
                    self.connect(client, status.connection == ConnectionState::Connected)
                {
                    log::debug!("Ring preview request: {error}");
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
        if !self.viewers.is_empty() {
            let event = format!(
                "data: [\"{:?}\",\"{:?}\",{frame:?}]\n\n",
                status.connection, status.playback
            );
            self.viewers
                .retain_mut(|viewer| viewer.write_all(event.as_bytes()).is_ok());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_press_requires_a_ready_local_page_and_sends_one_toggle() {
        let mut ring = SimulatedRing::open().unwrap();
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let conductor = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut input = WithBrowserButton {
            primary: Box::new(crate::input::RemoteOnly),
            controller: ring.controller.clone(),
        };
        input
            .start(
                Controller::new(conductor.local_addr().unwrap()),
                Arc::new(|| {}),
            )
            .unwrap();
        let origin = ring.origin.clone();
        let address = ring.listener.local_addr().unwrap();
        let mut press = |site: &str| {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(client, "POST /toggle HTTP/1.1\r\nOrigin: {site}\r\n\r\n").unwrap();
            ring.display(&[[0; 3]; super::super::COUNT], &sample())
                .unwrap();
            client
        };
        let check = |mut client: TcpStream, code| {
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(
                response.starts_with(&format!("HTTP/1.1 {code} ")),
                "{response}"
            );
        };
        check(press(&origin), 503);
        feed.connected();
        check(press("https://example.org"), 403);
        let first = press(&origin);
        check(press(&origin), 409);
        let (mut socket, _) = conductor.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut greeting = [0; 6];
        socket.read_exact(&mut greeting).unwrap();
        let (action, _) = protocol::transport::read_request(&mut socket, &greeting).unwrap();
        assert_eq!(action, protocol::transport::Action::Toggle);
        protocol::reply(&mut socket, Ok(())).unwrap();
        check(first, 204);
        conductor.set_nonblocking(true).unwrap();
        assert_eq!(
            conductor.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn preview_serves_page_and_live_frames_across_reloads() {
        let mut ring = SimulatedRing::open().unwrap();
        let address = ring.listener.local_addr().unwrap();
        assert!(address.ip().is_loopback());
        let request = |path: &str| {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(client, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
            client
        };
        let (_, sample) = crate::status::StatusFeed::monitor();
        let frame = [[12, 34, 56]; super::super::COUNT];
        let mut page = request("/");
        ring.display(&frame, &sample()).unwrap();
        let mut html = String::new();
        page.read_to_string(&mut html).unwrap();
        assert!(html.contains("EventSource('/frames')"));

        let first = request("/frames");
        ring.display(&frame, &sample()).unwrap();
        let second = request("/frames");
        ring.display(&frame, &sample()).unwrap();
        drop(ring);
        for mut client in [first, second] {
            let mut events = String::new();
            client.read_to_string(&mut events).unwrap();
            assert!(events.contains("Content-Type: text/event-stream"));
            assert!(events.ends_with(&format!("data: [\"Connecting\",\"Ready\",{frame:?}]\n\n")));
        }
    }
}
