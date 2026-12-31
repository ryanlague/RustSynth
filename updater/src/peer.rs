//! Local discovery is independent of the musical session. UDP only finds
//! candidates. Private manifests and payloads travel over mutually authenticated TLS.
use crate::{
    bundle::{MAX_INDEX, Manifest, Signed},
    source::Source,
    state::Home,
};
use anyhow::{Result, ensure};
use rustls::{
    ClientConfig, RootCertStore, ServerConfig, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use std::{
    fs::File,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const PORT: u16 = 9472;
const QUERY: &[u8] = b"BMUP1?";
const REPLY: &[u8] = b"BMUP1!";
const TIMEOUT: Duration = Duration::from_secs(5);
const PEERS: usize = 8;
const CHUNK: usize = 32 * 1024;
const LIST_LIMIT: u64 = MAX_INDEX * 3;

pub struct Tls {
    pub client: Arc<ClientConfig>,
    server: Arc<ServerConfig>,
}
impl Tls {
    pub fn load(home: &Home) -> Result<Self> {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_file(
            home.root.join("peer-ca.pem"),
        )?)?;
        let cert = CertificateDer::from_pem_file(home.root.join("peer.pem"))?;
        let key = PrivateKeyDer::from_pem_file(home.root.join("peer.key"))?;
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(roots.clone()), provider.clone())
                .build()?;
        let server = ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![cert.clone()], key.clone_key())?;
        let client = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_client_auth_cert(vec![cert], key)?;
        Ok(Self {
            client: Arc::new(client),
            server: Arc::new(server),
        })
    }
}

fn configure(stream: &TcpStream) -> Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(())
}

fn respond(home: &Home, config: Arc<ServerConfig>, socket: TcpStream) -> Result<()> {
    configure(&socket)?;
    let mut tls = StreamOwned::new(rustls::ServerConnection::new(config)?, socket);
    let mut op = [0; 1];
    tls.read_exact(&mut op)?;
    let s = home.state()?;
    match op[0] {
        b'L' => {
            let bytes = serde_json::to_vec(&s.cache.values().collect::<Vec<_>>())?;
            ensure!(bytes.len() as u64 <= LIST_LIMIT, "oversized peer inventory");
            tls.write_all(&(bytes.len() as u32).to_be_bytes())?;
            tls.write_all(&bytes)?;
        }
        b'G' => {
            let mut hash = [0; device::DIGEST_LEN];
            tls.read_exact(&mut hash)?;
            if let Some(signed) = s
                .cache
                .values()
                .find(|s| s.manifest.sha256.as_bytes() == hash)
            {
                let mut file = File::open(home.cache(&signed.manifest))?;
                let mut chunk = [0; CHUNK];
                loop {
                    let n = file.read(&mut chunk)?;
                    if n == 0 {
                        break;
                    }
                    tls.write_all(&chunk[..n])?;
                    thread::sleep(Duration::from_millis(32));
                }
            }
        }
        _ => anyhow::bail!("unknown update request"),
    }
    tls.flush()?;
    Ok(())
}

pub fn serve(home: Arc<Home>, tls: Tls) -> Result<()> {
    let udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    let tcp = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    thread::spawn(move || {
        let mut bytes = [0; 32];
        while let Ok((n, addr)) = udp.recv_from(&mut bytes) {
            if &bytes[..n] == QUERY {
                let _ = udp.send_to(REPLY, addr);
            }
        }
    });
    thread::spawn(move || {
        // One transfer at a time keeps memory and radio usage bounded.
        for socket in tcp.incoming().flatten() {
            if let Err(e) = respond(&home, tls.server.clone(), socket) {
                eprintln!("Peer transfer: {e}")
            }
        }
    });
    Ok(())
}

pub struct Peer {
    pub addr: SocketAddr,
    pub config: Arc<ClientConfig>,
}
impl Peer {
    fn open(&self) -> Result<StreamOwned<rustls::ClientConnection, TcpStream>> {
        let socket = TcpStream::connect_timeout(&self.addr, TIMEOUT)?;
        configure(&socket)?;
        Ok(StreamOwned::new(
            rustls::ClientConnection::new(
                self.config.clone(),
                "peer.bandmates.invalid".try_into()?,
            )?,
            socket,
        ))
    }
}
impl Source for Peer {
    fn list(&mut self) -> Result<Vec<Signed>> {
        let mut tls = self.open()?;
        tls.write_all(b"L")?;
        let mut len = [0; 4];
        tls.read_exact(&mut len)?;
        let n = u32::from_be_bytes(len);
        ensure!(u64::from(n) <= LIST_LIMIT, "oversized inventory");
        let mut bytes = vec![0; n as usize];
        tls.read_exact(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn fetch(&self, m: &Manifest, file: &mut File) -> Result<()> {
        let mut tls = self.open()?;
        tls.write_all(b"G")?;
        tls.write_all(m.sha256.as_bytes())?;
        ensure!(
            std::io::copy(&mut tls.take(m.bytes), file)? == m.bytes,
            "incomplete peer transfer"
        );
        Ok(())
    }
}
pub fn discover(config: Arc<ClientConfig>) -> Result<Vec<Box<dyn Source>>> {
    discover_at(config, (Ipv4Addr::BROADCAST, PORT).into())
}

fn discover_at(config: Arc<ClientConfig>, target: SocketAddr) -> Result<Vec<Box<dyn Source>>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    socket.send_to(QUERY, target)?;
    let until = Instant::now() + Duration::from_millis(650);
    let mut hosts = std::collections::BTreeSet::new();
    let mut bytes = [0; 32];
    while hosts.len() < PEERS && Instant::now() < until {
        socket.set_read_timeout(Some((until - Instant::now()).max(Duration::from_millis(1))))?;
        match socket.recv_from(&mut bytes) {
            Ok((n, addr)) if &bytes[..n] == REPLY && addr.port() == target.port() => {
                hosts.insert(addr);
            }
            Ok(_) => (),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(hosts
        .into_iter()
        .map(|addr| {
            Box::new(Peer {
                addr,
                config: config.clone(),
            }) as Box<dyn Source>
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Fixture;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    fn credentials(home: &Home) -> Result<Tls> {
        let mut ca = CertificateParams::new(vec![])?;
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate()?;
        std::fs::write(home.root.join("peer-ca.pem"), ca.self_signed(&key)?.pem())?;
        let issuer = Issuer::new(ca, key);
        let leaf = CertificateParams::new(vec!["peer.bandmates.invalid".into()])?;
        let device = KeyPair::generate()?;
        std::fs::write(
            home.root.join("peer.pem"),
            leaf.signed_by(&device, &issuer)?.pem(),
        )?;
        std::fs::write(home.root.join("peer.key"), device.serialize_pem())?;
        Tls::load(home)
    }

    #[test]
    fn mutual_tls_shares_only_cached_bundles_without_a_conductor() -> Result<()> {
        let host = Fixture::new()?;
        let state = host.provision()?;
        let tls = credentials(&host.home)?;
        let untrusted = credentials(&Fixture::new()?.home)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let addr = listener.local_addr()?;
        let udp = UdpSocket::bind(addr)?;
        udp.set_read_timeout(Some(TIMEOUT))?;
        let server = thread::spawn(move || {
            let mut bytes = [0; 32];
            let (n, from) = udp.recv_from(&mut bytes).unwrap();
            assert_eq!(&bytes[..n], QUERY);
            udp.send_to(REPLY, from).unwrap();
            for valid in [false, true, true] {
                let (socket, _) = listener.accept().unwrap();
                let result = respond(&host.home, tls.server.clone(), socket);
                assert_eq!(result.is_ok(), valid, "{result:?}");
            }
        });
        let mut peers = discover_at(tls.client, addr)?;
        assert_eq!(peers.len(), 1);
        assert!(
            Peer {
                addr,
                config: untrusted.client
            }
            .list()
            .is_err()
        );
        let peer = &mut peers[0];
        let items = peer.list()?;
        assert_eq!(items.len(), state.cache.len());
        let file = tempfile::NamedTempFile::new()?;
        let m = &items[0].manifest;
        peer.fetch(m, &mut file.reopen()?)?;
        assert_eq!(crate::bundle::digest(file.path())?, m.sha256);
        server.join().unwrap();
        Ok(())
    }
}
