//! A permanent supervisor owns startup and rollback. Work on releases never
//! runs in the synthesizer process or touches its currently selected files.
use crate::{
    bundle::Kind,
    install, peer,
    source::{self, Source},
    state::{Home, Installed, Pair, State, write},
};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const READY_TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(500);
const DAY: Duration = Duration::from_secs(24 * 3600);
const PEER_POLL: Duration = Duration::from_secs(300);

pub fn boot_id() -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        ensure!(!id.trim().is_empty(), "missing boot identifier");
        Ok(id.trim().into())
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("sysctl")
            .args(["-n", "kern.boottime"])
            .output()?;
        ensure!(out.status.success(), "cannot determine system boot time");
        Ok(String::from_utf8(out.stdout)?)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    anyhow::bail!("no supported boot identifier")
}

fn application(home: &Home, pair: &Pair) -> Command {
    let mut command = Command::new(home.slot(pair.software.manifest()).join("bin/figurine"));
    command
        .current_dir(&home.root)
        .env(device::HOME, &home.root)
        .env(device::CONTENT_ROOT, home.slot(pair.content.manifest()))
        .env_remove(device::VALIDATE)
        .env_remove(device::PREVIOUS_ROOT)
        .env_remove(device::READY);
    command
}

fn verify(home: &Home, pair: &Pair) -> Result<()> {
    ensure!(
        install::compatible(pair.software.manifest(), pair.content.manifest()),
        "incompatible installed pair"
    );
    for item in [&pair.software, &pair.content] {
        crate::bundle::verify_slot(item.manifest(), &home.slot(item.manifest()))?;
    }
    Ok(())
}

pub fn verify_service(home: &Home) -> Result<()> {
    let _lock = home.lock("state.lock")?;
    let state = home.state()?;
    let pair = state.active()?;
    verify(home, pair)?;
    run_check(
        application(home, pair).arg("--check-service"),
        "service configuration",
    )
}

fn validate(home: &Home, pair: &Pair) -> Result<()> {
    verify(home, pair)?;
    let mut command = application(home, pair);
    if let Some(previous) = home.state()?.active
        && previous.content.manifest().sha256 != pair.content.manifest().sha256
    {
        command.env(
            device::PREVIOUS_ROOT,
            home.slot(previous.content.manifest()),
        );
    }
    run_check(command.env(device::VALIDATE, "1"), "candidate library")
}

fn run_check(command: &mut Command, description: &str) -> Result<()> {
    let mut child = command.spawn()?;
    let until = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{description} check failed");
            return Ok(());
        }
        if Instant::now() > until {
            child.kill()?;
            child.wait()?;
            anyhow::bail!("{description} check timed out")
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn remove(home: &Home, name: &str) -> Result<()> {
    let path = home.root.join(name);
    if path.try_exists()? {
        fs::remove_file(path)?
    }
    Ok(())
}

fn offer(home: &Home, s: &mut State) -> Result<()> {
    if !home.options()?.content {
        remove(home, device::OFFER)?;
        return Ok(());
    }
    let Some(p) = s.pending.get(&Kind::Content) else {
        return Ok(());
    };
    if home.root.join(device::OFFER).try_exists()? {
        return Ok(());
    }
    let mut pair = s.active()?.clone();
    let m = &p.signed.manifest;
    if !install::compatible(pair.software.manifest(), m) {
        return Ok(());
    }
    let candidate = device::Offer {
        digest: m.sha256.clone(),
        version: m.version.to_string(),
    };
    pair.content = Installed::staged(&p.signed);
    if let Err(e) = validate(home, &pair) {
        install::reject(s, pair.content.manifest());
        s.failures = s.failures.saturating_add(1);
        home.save(s)?;
        return Err(e);
    }
    write(&home.root.join(device::OFFER), &candidate)
}

fn acknowledge(home: &Home, s: &mut State) -> Result<()> {
    let path = home.root.join(device::APPLIED);
    if !path.try_exists()? {
        return Ok(());
    }
    let digest = fs::read_to_string(&path)?;
    ensure!(device::valid_digest(&digest), "invalid content receipt");
    if let Some(p) = s.pending.get(&Kind::Content)
        && p.signed.manifest.sha256 == digest
    {
        let mut pair = s.active()?.clone();
        pair.content = Installed {
            signed: p.signed.clone(),
            activated: time::OffsetDateTime::from(path.metadata()?.modified()?)
                .format(&time::format_description::well_known::Rfc3339)?,
        };
        install::confirm(s, pair);
        home.save(s)?;
    }
    remove(home, device::OFFER)?;
    remove(home, device::APPLIED)?;
    Ok(())
}

pub enum Check {
    Provision,
    Preview,
    Stage,
}

pub fn check(home: &Home, mut sources: Vec<Box<dyn Source>>, mode: Check) -> Result<()> {
    let _lock = home.lock("state.lock")?;
    let mut s = home.state()?;
    match mode {
        Check::Stage => {
            s.active()?;
            acknowledge(home, &mut s)?;
        }
        Check::Provision => ensure!(s.active.is_none(), "already provisioned"),
        Check::Preview => {}
    }
    if let Some(pair) = &s.active {
        println!(
            "{} · software {} · content {}",
            home.hardware.id,
            pair.software.manifest().version,
            pair.content.manifest().version
        );
    }
    match mode {
        Check::Preview => install::preview(home, &s, &mut sources),
        Check::Provision => {
            install::stage_updates(home, &mut s, &mut sources, &boot_id()?)?;
            let pair = install::next_pair(&s, "", home.options()?)
                .context("no compatible initial release pair")?;
            validate(home, &pair)?;
            install::confirm(&mut s, pair);
            home.save(&s)
        }
        Check::Stage => {
            if let Err(error) = install::stage_updates(home, &mut s, &mut sources, &boot_id()?) {
                s.failures = s.failures.saturating_add(1);
                home.save(&s)?;
                return Err(error);
            }
            offer(home, &mut s)
        }
    }
}

fn stop(child: &mut Child) -> Result<()> {
    #[cfg(unix)]
    {
        use nix::sys::signal::{Signal, kill};
        let _ = kill(
            nix::unistd::Pid::from_raw(child.id() as i32),
            Signal::SIGTERM,
        );
        for _ in 0..50 {
            if child.try_wait()?.is_some() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    child.kill()?;
    child.wait()?;
    Ok(())
}

fn launch(home: &Home, pair: &Pair, args: &[String], exit: &AtomicBool) -> Result<Child> {
    remove(home, "ready")?;
    let path = home.root.join("ready");
    let mut child = application(home, pair)
        .env(device::READY, &path)
        .args(args)
        .spawn()?;
    let until = Instant::now() + READY_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!("player exited before readiness ({status})")
        }
        if path.is_file() {
            return Ok(child);
        }
        if Instant::now() > until || exit.load(Ordering::Relaxed) {
            stop(&mut child)?;
            anyhow::bail!("startup interrupted or timed out")
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub(crate) fn start(home: &Home, boot: &str, args: &[String], exit: &AtomicBool) -> Result<Child> {
    let _lock = home.lock("state.lock")?;
    let mut s = home.state()?;
    s.active()?;
    acknowledge(home, &mut s)?;
    remove(home, device::OFFER)?;
    install::clean(home, &s)?;
    if let Some(interrupted) = s.trial.take() {
        install::reject(&mut s, interrupted.software.manifest());
        home.save(&s)?;
    } else if let Some(pair) = install::next_pair(&s, boot, home.options()?) {
        s.trial = Some(pair.clone());
        home.save(&s)?;
        match validate(home, &pair).and_then(|_| launch(home, &pair, args, exit)) {
            Ok(mut child) => {
                install::confirm(&mut s, pair);
                if let Err(e) = home.save(&s) {
                    stop(&mut child)?;
                    return Err(e);
                }
                return Ok(child);
            }
            Err(e) => {
                eprintln!("Update startup failed, restoring previous installation: {e}");
                s.trial = None;
                if exit.load(Ordering::Relaxed) {
                    home.save(&s)?;
                    return Err(e);
                }
                install::reject(&mut s, pair.software.manifest());
                s.failures = 3;
                home.save(&s)?;
            }
        }
    }
    if let Err(error) = verify(home, s.active()?) {
        let fallback = s
            .previous
            .take()
            .context(format!("installed slot failed verification: {error}"))?;
        verify(home, &fallback)?;
        eprintln!("Restoring verified fallback after corruption: {error}");
        s.active = Some(fallback);
        s.failures = 3;
    }
    home.save(&s)?;
    // Already validated releases may spend an arbitrary time looking for a band.
    // Leave discovery and the updater running during that wait.
    Ok(application(home, s.active()?).args(args).spawn()?)
}

fn online() -> bool {
    use std::net::ToSocketAddrs;
    ("api.github.com", 443)
        .to_socket_addrs()
        .is_ok_and(|addrs| {
            addrs.take(2).any(|addr| {
                std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok()
            })
        })
}

fn background(home: Arc<Home>) -> ! {
    let mut next = Instant::now();
    let mut next_peer = next;
    let mut was_online = false;
    let mut retry = Duration::from_secs(60);
    loop {
        let has_internet = home.config.repository.is_some() && online();
        let internet = has_internet && (!was_online || Instant::now() >= next);
        was_online = has_internet;
        if internet || (home.config.peers && Instant::now() >= next_peer) {
            let sources = source::configured(&home, internet);
            next_peer = Instant::now() + PEER_POLL;
            if sources.is_empty() && !internet {
                continue;
            }
            match check(&home, sources, Check::Stage) {
                Ok(()) => {
                    if internet {
                        next = Instant::now() + DAY;
                        retry = Duration::from_secs(60)
                    }
                }
                Err(e) => {
                    eprintln!("Update check failed: {e}");
                    next = Instant::now() + retry;
                    retry = (retry * 2).min(Duration::from_secs(3600));
                }
            }
        }
        thread::sleep(Duration::from_secs(60))
    }
}

fn serve_peers(home: &Arc<Home>) {
    if home.config.peers
        && let Err(e) = peer::Tls::load(home).and_then(|tls| peer::serve(home.clone(), tls))
    {
        eprintln!("Peer service unavailable: {e}")
    }
}

/// Recovery mode: updates do not depend on opening audio or joining a session.
pub fn watch(home: Arc<Home>) -> Result<()> {
    let _lock = home.lock("supervisor.lock")?;
    serve_peers(&home);
    background(home)
}

pub fn run(home: Arc<Home>, args: &[String]) -> Result<()> {
    for arg in args {
        // Commands that exit before readiness would incorrectly fail a pending trial.
        match arg.split('=').next().unwrap() {
            "--help" | "-h" => anyhow::bail!("use updater run --help for managed startup"),
            "--check-service" => anyhow::bail!("use updater verify-service"),
            "--config" | "--preferences" | "--volume-file" => {
                anyhow::bail!("managed devices use .figurine settings")
            }
            _ => {}
        }
    }
    let _lock = home.lock("supervisor.lock")?;
    let exit = Arc::new(AtomicBool::new(false));
    let signal = exit.clone();
    ctrlc::set_handler(move || signal.store(true, Ordering::Relaxed))?;
    serve_peers(&home);
    let mut child = start(&home, &boot_id()?, args, &exit)?;
    if let Err(e) = (|| -> Result<()> {
        let _lock = home.lock("state.lock")?;
        offer(&home, &mut home.state()?)
    })() {
        eprintln!("Could not offer content: {e}")
    }
    let checks = home.clone();
    thread::spawn(move || background(checks));
    loop {
        if exit.load(Ordering::Relaxed) {
            return stop(&mut child);
        }
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "figurine exited with {status}");
            return Ok(());
        }
        if home.root.join(device::APPLIED).exists()
            && let Ok(_guard) = home.lock("state.lock")
            && let Err(error) = home
                .state()
                .and_then(|mut state| acknowledge(&home, &mut state))
        {
            eprintln!("Cannot persist content activation: {error}");
        }
        thread::sleep(POLL);
    }
}
