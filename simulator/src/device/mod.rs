//! Local test hardware for a real figurine. Each instance owns a session thread.
mod audio;
mod network;
mod silent;
use engine::{character::Character, song::Song};
use figurine::{
    Figurine, Role,
    input::{ButtonFeedback, ButtonInput, ButtonSender, Edge, ExitCallback, InputSource},
    network::{ConductorEndpoint, TcpConnector},
    status::{
        ConnectionState, FigurineStatus, SessionObserver,
        ring::{Frame, LightRing, LightRingReporter},
    },
};
use network::{Connector, Radio};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Default)]
pub struct Snapshot {
    pub status: Option<FigurineStatus>,
    pub pixels: Frame,
    pub tracks: Vec<(u8, String)>,
    pub song: String,
    pub queued: Option<String>,
    pub pending: bool,
}

#[derive(Default)]
pub(crate) struct Panel {
    view: Mutex<Snapshot>,
    pub silent: bool,
    pub audio_failed: AtomicBool,
    battery: AtomicU8,
    offline: AtomicBool,
    power_off: AtomicBool,
    disconnect: Mutex<Option<figurine::network::DisconnectCallback>>,
}

impl SessionObserver for Panel {
    fn assignment(&self, song: &Song, ids: &[u8]) {
        self.view.lock().unwrap().tracks = ids
            .iter()
            .map(|&id| {
                (
                    id,
                    song.track_instrument(id)
                        .map(|i| i.label().to_string())
                        .unwrap_or_default(),
                )
            })
            .collect();
    }
    fn transport(&self, song: &str, queued: Option<&str>, pending: bool) {
        let mut view = self.view.lock().unwrap();
        if view.song != song {
            song.clone_into(&mut view.song);
        }
        if view.queued.as_deref() != queued {
            view.queued = queued.map(str::to_owned);
        }
        view.pending = pending;
    }
}

struct Ring(Arc<Panel>);
impl LightRing for Ring {
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()> {
        let mut view = self.0.view.lock().unwrap();
        view.status = Some(*status);
        view.pixels = *frame;
        if status.hold_percent == 0
            && self.0.battery.load(Relaxed) <= 15
            && status.connection == ConnectionState::Connected
            && !frame.iter().all(|pixel| *pixel == [255; 3])
        {
            view.pixels[..3].fill([255, 90, 0]);
        }
        Ok(())
    }
}

// Keep the virtual power latch separate from a routine session disconnect.
struct PowerButton {
    input: ButtonInput,
    panel: Arc<Panel>,
}

impl InputSource for PowerButton {
    fn set_button_feedback(&mut self, feedback: ButtonFeedback) {
        self.input.set_button_feedback(feedback);
    }

    fn start(&mut self, controller: controller::Controller, exit: ExitCallback) -> io::Result<()> {
        let panel = self.panel.clone();
        self.input.start(
            controller,
            Arc::new(move || {
                panel.power_off.store(true, Relaxed);
                exit();
            }),
        )
    }
}

pub struct Device {
    exit: ExitCallback,
    worker: Option<JoinHandle<Result<(), String>>>,
    panel: Arc<Panel>,
    button: ButtonSender,
}
impl Device {
    pub fn host(
        character: Character,
        song: String,
        silent: bool,
    ) -> io::Result<(SocketAddr, Self)> {
        let (addr, endpoint) = TcpConnector::bind((Ipv4Addr::LOCALHOST, 0).into())?;
        Ok((
            addr,
            Self::start(
                character,
                addr,
                Role::Conductor { song },
                Some(endpoint),
                silent,
            )?,
        ))
    }
    pub fn join(character: Character, address: SocketAddr, silent: bool) -> io::Result<Self> {
        Self::start(
            character,
            address,
            Role::Bandmate {
                schedule: controller::Schedule::DEFAULT_MEMBERSHIP,
            },
            None,
            silent,
        )
    }
    fn start(
        character: Character,
        address: SocketAddr,
        role: Role,
        endpoint: Option<ConductorEndpoint>,
        silent: bool,
    ) -> io::Result<Self> {
        let panel = Arc::new(Panel {
            silent,
            battery: AtomicU8::new(100),
            ..Panel::default()
        });
        let (button, input) = ButtonInput::channel();
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = panel.clone();
        let worker = thread::Builder::new()
            .name(character.to_string())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let connector = Connector {
                    tcp: TcpConnector::new(address),
                    panel: shared.clone(),
                    endpoint: endpoint.into(),
                };
                let device = Figurine::new(
                    character,
                    Box::new(Radio(shared.clone())),
                    Box::new(connector),
                    Box::new(PowerButton {
                        input,
                        panel: shared.clone(),
                    }),
                )
                .with_reporter(LightRingReporter::new(Ring(shared.clone())))
                .with_observer(shared.clone())
                .with_audio(Arc::new(move || audio::open(shared.clone())));
                tx.send(device.exit_callback())
                    .map_err(|_| "Startup cancelled")?;
                device.run(role).map_err(|e| e.to_string())
            })?;
        Ok(Self {
            worker: Some(worker),
            exit: rx.recv().map_err(io::Error::other)?,
            panel,
            button,
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.panel.view.lock().unwrap().clone()
    }
    pub fn edge(&self, edge: Edge) -> io::Result<()> {
        if edge == Edge::Down {
            self.panel.check_link()?;
        }
        self.button.send(edge)
    }
    pub fn set_offline(&self, value: bool) {
        if self.panel.offline.swap(value, Relaxed) == value {
            return;
        }
        if value {
            self.panel.view.lock().unwrap().tracks.clear();
            let _ = self.button.send(Edge::Cancel);
            if let Some(drop_link) = self.panel.disconnect.lock().unwrap().take() {
                let _ = drop_link();
            }
        }
    }
    pub fn set_audio_failure(&self, value: bool) {
        self.panel.audio_failed.store(value, Relaxed);
    }
    pub fn set_battery(&self, percent: u8) {
        self.panel.battery.store(percent, Relaxed);
    }
    pub fn power_off_requested(&self) -> bool {
        self.panel.power_off.load(Relaxed)
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn request_exit(&self) {
        (self.exit)()
    }
    pub fn finish(&mut self) -> Result<(), String> {
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| "Figurine worker panicked")??;
        }
        Ok(())
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        if !self.finished() {
            self.request_exit();
            self.request_exit();
        }
        let _ = self.finish();
    }
}
