//! Loopback-only simulator. A click uses the same controller as a GPIO press.
use controller::Controller;
use figurine::input::{ButtonInput, ButtonSender, Edge, ExitCallback, InputSource};
use figurine::status::{
    FigurineStatus, StatusReporter,
    ring::{Frame, LightRing, LightRingReporter},
};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

/// Bound the time a slow browser can occupy the preview worker.
const CLIENT_TIMEOUT: Duration = Duration::from_millis(50);
/// Maximum HTTP header size in bytes.
const MAX_HEADER_BYTES: usize = 4096;
/// Maximum simultaneous preview streams.
const MAX_VIEWERS: usize = 4;

struct WithBrowserButton {
    primary: Box<dyn InputSource>,
    button: ButtonInput,
}

impl InputSource for WithBrowserButton {
    fn set_button_feedback(&mut self, feedback: figurine::input::ButtonFeedback) {
        self.primary.set_button_feedback(feedback.clone());
        self.button.set_button_feedback(feedback);
    }
    fn start(&mut self, controller: Controller, exit: ExitCallback) -> io::Result<()> {
        self.primary.start(controller.clone(), exit.clone())?;
        self.button.start(controller, exit)
    }
}

pub(crate) fn simulated(
    primary: Box<dyn InputSource>,
) -> io::Result<(Box<dyn InputSource>, Box<dyn StatusReporter>)> {
    let (sender, button) = ButtonInput::channel();
    let ring = SimulatedRing::open(sender)?;
    let input = WithBrowserButton { primary, button };
    Ok((Box::new(input), LightRingReporter::new(ring)))
}

struct SimulatedRing {
    sender: ButtonSender,
    origin: String,
    listener: TcpListener,
    viewers: Vec<TcpStream>,
}

impl SimulatedRing {
    fn open(sender: ButtonSender) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let origin = format!("http://{}", listener.local_addr()?);
        eprintln!("Ring preview: {origin}/");
        Ok(Self {
            sender,
            origin,
            listener,
            viewers: Vec::new(),
        })
    }

    fn press(&mut self, mut client: TcpStream, headers: &str) -> io::Result<()> {
        // The browser sets Origin. Reject cross-site form posts and DNS rebinding.
        let mut origins = headers.lines().filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("origin").then(|| value.trim())
        });
        if origins.next() != Some(self.origin.as_str()) || origins.next().is_some() {
            return reply(&mut client, "403 Forbidden");
        }
        let edge = match headers.split_whitespace().nth(1) {
            Some("/button/down") => Edge::Down,
            Some("/button/up") => Edge::Up,
            Some("/button/cancel") => Edge::Cancel,
            _ => return reply(&mut client, "404 Not Found"),
        };
        if self.sender.send(edge).is_err() {
            return reply(&mut client, "503 Service Unavailable");
        }
        reply(&mut client, "204 No Content")
    }

    fn connect(&mut self, mut client: TcpStream) -> io::Result<()> {
        client.set_nonblocking(false)?;
        let deadline = Instant::now() + CLIENT_TIMEOUT;
        client.set_write_timeout(Some(CLIENT_TIMEOUT))?;
        const HEADER_END: &[u8] = b"\r\n\r\n";
        let mut request = [0; MAX_HEADER_BYTES];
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
            if let Some(end) = request[..size]
                .windows(HEADER_END.len())
                .position(|w| w == HEADER_END)
            {
                break &request[..end];
            }
        };
        if headers.starts_with(b"POST /button/") {
            let headers = std::str::from_utf8(headers).unwrap_or_default();
            return self.press(client, headers);
        }
        if headers.starts_with(b"GET / HTTP/") {
            client.write_all(b"HTTP/1.1 200 OK\r\nX-Frame-Options: DENY\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
            client.write_all(include_bytes!("preview.html"))?;
        } else if headers.starts_with(b"GET /button.js HTTP/") {
            script(&mut client, include_bytes!("../../../shared/web/button.js"))?;
        } else if headers.starts_with(b"GET /ring.js HTTP/") {
            script(&mut client, include_bytes!("../../../shared/web/ring.js"))?;
        } else if headers.starts_with(b"GET /frames HTTP/") {
            // Leave room for a reload while the old stream closes.
            if self.viewers.len() >= MAX_VIEWERS {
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

fn script(client: &mut TcpStream, body: &[u8]) -> io::Result<()> {
    client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    client.write_all(body)
}

fn reply(client: &mut TcpStream, status: &str) -> io::Result<()> {
    write!(client, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n")
}

impl LightRing for SimulatedRing {
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()> {
        match self.listener.accept() {
            Ok((client, _)) => {
                if let Err(error) = self.connect(client) {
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
    use figurine::status::ConnectionState;
    fn sample(connected: bool) -> FigurineStatus {
        FigurineStatus {
            connection: if connected {
                ConnectionState::Connected
            } else {
                ConnectionState::Connecting
            },
            playback: figurine::status::PlaybackState::Ready,
            amplitude: 0.,
            beat_position: 0.,
            accepted_taps: 0,
            song_at: None,
            presses: 0,
            button_down: false,
            hold_percent: 0,
            claiming: false,
            leader: false,
        }
    }
    use super::*;

    #[test]
    fn browser_button_accepts_offline_edges_and_requires_local_origin() {
        let (sender, button) = ButtonInput::channel();
        let mut ring = SimulatedRing::open(sender).unwrap();
        // Each display call in this test has exactly one client already connecting.
        ring.listener.set_nonblocking(false).unwrap();
        let connected = std::cell::Cell::new(false);
        let conductor = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut input = WithBrowserButton {
            primary: Box::new(figurine::input::RemoteOnly),
            button,
        };
        input
            .start(
                Controller::new(conductor.local_addr().unwrap()),
                std::sync::Arc::new(|| {}),
            )
            .unwrap();
        let origin = ring.origin.clone();
        let address = ring.listener.local_addr().unwrap();
        let mut press = |site: &str, edge: &str| {
            let mut client = TcpStream::connect(address).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                client,
                "POST /button/{edge} HTTP/1.1\r\nOrigin: {site}\r\n\r\n"
            )
            .unwrap();
            ring.display(
                &[[0; 3]; figurine::status::ring::COUNT],
                &sample(connected.get()),
            )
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
        check(press(&origin, "down"), 204);
        check(press(&origin, "cancel"), 204);
        connected.set(true);
        check(press("https://example.org", "down"), 403);
        check(press(&origin, "down"), 204);
        check(press(&origin, "up"), 204);
        let (mut socket, _) = conductor.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut greeting = [0; 6];
        socket.read_exact(&mut greeting).unwrap();
        let (action, _) = protocol::transport::read_request(&mut socket, &greeting).unwrap();
        assert_eq!(action, protocol::transport::Action::Toggle);
        protocol::reply(&mut socket, Ok(())).unwrap();

        conductor.set_nonblocking(true).unwrap();
        assert_eq!(
            conductor.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn preview_serves_page_and_live_frames_across_reloads() {
        let (sender, _button) = ButtonInput::channel();
        let mut ring = SimulatedRing::open(sender).unwrap();
        // Each display call in this test has exactly one client already connecting.
        ring.listener.set_nonblocking(false).unwrap();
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
        let connected = std::cell::Cell::new(false);
        let frame = [[12, 34, 56]; figurine::status::ring::COUNT];
        let mut page = request("/");
        ring.display(&frame, &sample(connected.get())).unwrap();
        let mut html = String::new();
        page.read_to_string(&mut html).unwrap();
        assert!(html.contains("EventSource('/frames')"));

        let first = request("/frames");
        ring.display(&frame, &sample(connected.get())).unwrap();
        let second = request("/frames");
        ring.display(&frame, &sample(connected.get())).unwrap();
        drop(ring);
        for mut client in [first, second] {
            let mut events = String::new();
            client.read_to_string(&mut events).unwrap();
            assert!(events.contains("Content-Type: text/event-stream"));
            assert!(events.ends_with(&format!("data: [\"Connecting\",\"Ready\",{frame:?}]\n\n")));
        }
    }
}
