//! One band per trusted IPv4 broadcast domain. Discovery never carries credentials.
use super::{FigurineConnector, TcpConnector};
use crate::config::discovery::{
    BEACON_INTERVAL, MAX_PACKETS_PER_POLL, PROBE_INTERVAL, PROBE_ROUNDS,
};
use crate::network::Discovery;
use std::{
    cell::Cell,
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
use uuid::Uuid;

type Header = [u8; 6];
const QUERY: &Header = b"BAND1?";
const HOST: &Header = b"BAND1!";
const HEADER_LEN: usize = QUERY.len();
const PACKET_LEN: usize = HEADER_LEN + size_of::<uuid::Bytes>();

fn packet(kind: &Header, id: Uuid) -> [u8; PACKET_LEN] {
    let mut bytes = [0; PACKET_LEN];
    bytes[..HEADER_LEN].copy_from_slice(kind);
    bytes[HEADER_LEN..].copy_from_slice(id.as_bytes());
    bytes
}

pub(super) fn discover(bind: SocketAddr) -> io::Result<Discovery> {
    let target = SocketAddr::from((
        if bind.ip().is_loopback() {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::BROADCAST
        },
        bind.port(),
    ));
    let id = Uuid::new_v4();
    if let Some(peer) = find_host(target, id)? {
        log::info!("Found band at {peer}");
        return TcpConnector::new(peer)
            .connect_to_conductor()
            .map(Discovery::Join);
    }
    host(bind, target, id)
}

fn find_host(target: SocketAddr, id: Uuid) -> io::Result<Option<SocketAddr>> {
    let loopback = target.ip().is_loopback();
    let source = if loopback {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let probe = UdpSocket::bind((source, 0))?;
    probe.set_broadcast(!loopback)?;
    let query = packet(QUERY, id);
    let expected = packet(HOST, id);
    let interval = PROBE_INTERVAL + Duration::from_millis(u64::from(id.as_bytes()[0]));
    // Repeat probes with jitter so simultaneous boots usually converge before binding.
    for _ in 0..PROBE_ROUNDS {
        // Some interfaces never loop broadcasts back to other local players.
        if !loopback {
            probe.send_to(&query, (Ipv4Addr::LOCALHOST, target.port()))?;
        }
        probe.send_to(&query, target)?;
        let until = Instant::now() + interval;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            probe.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            // One extra byte distinguishes oversized datagrams from valid packets.
            let mut bytes = [0; PACKET_LEN + 1];
            match probe.recv_from(&mut bytes) {
                Ok((PACKET_LEN, peer))
                    if peer.port() == target.port() && bytes[..PACKET_LEN] == expected =>
                {
                    return Ok(Some(peer));
                }
                Ok(_) => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}

fn host(bind: SocketAddr, target: SocketAddr, id: Uuid) -> io::Result<Discovery> {
    let socket = UdpSocket::bind(bind)?;
    socket.set_nonblocking(true)?;
    socket.set_broadcast(true)?;
    let endpoint = TcpConnector::new(bind).listen_for_connections()?;
    let next = Cell::new(Instant::now());
    Ok(Discovery::Host(
        endpoint,
        Box::new(move || {
            if Instant::now() >= next.get() {
                next.set(Instant::now() + BEACON_INTERVAL);
                if let Err(e) = socket.send_to(&packet(HOST, id), target) {
                    log::debug!("Beacon unavailable: {e}");
                }
            }
            poll_discovery(&socket, target.port(), id)
        }),
    ))
}

// Bound each poll so discovery traffic cannot starve playback controls.
fn poll_discovery(socket: &UdpSocket, port: u16, id: Uuid) -> bool {
    let mut bytes = [0; PACKET_LEN + 1];
    for _ in 0..MAX_PACKETS_PER_POLL {
        let peer = match socket.recv_from(&mut bytes) {
            Ok((PACKET_LEN, peer)) => peer,
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => {
                log::warn!("Discovery failed: {e}");
                return false;
            }
        };
        let (header, sender) = bytes[..PACKET_LEN].split_at(HEADER_LEN);
        if header == QUERY {
            bytes[..HEADER_LEN].copy_from_slice(HOST);
            if let Err(e) = socket.send_to(&bytes[..PACKET_LEN], peer) {
                log::debug!("Could not answer discovery probe: {e}");
            }
        } else if header == HOST && peer.port() == port && sender < id.as_bytes().as_slice() {
            // Simultaneous hosts converge on the smaller UUID. Ignore our own beacon.
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_smaller_host_id_on_the_band_port_wins() {
        let local = Uuid::from_u128(2);
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let peer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = peer.local_addr().unwrap().port();
        let target = socket.local_addr().unwrap();
        // Wait for each datagram to arrive before running the nonblocking poll.
        let check = |sender: &UdpSocket, bytes: &[u8]| {
            sender.send_to(bytes, target).unwrap();
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            socket.peek_from(&mut [0; PACKET_LEN + 1]).unwrap();
            socket.set_nonblocking(true).unwrap();
            poll_discovery(&socket, port, local)
        };
        let smaller = packet(HOST, Uuid::from_u128(1));
        assert!(check(&peer, &packet(HOST, local)));
        assert!(check(&peer, &packet(HOST, Uuid::from_u128(3))));
        assert!(check(&peer, &[smaller.as_slice(), &[0]].concat()));
        assert!(check(&peer, &smaller[..PACKET_LEN - 1]));
        assert!(check(&socket, &smaller));
        assert!(!check(&peer, &smaller));
    }

    #[test]
    fn second_device_finds_the_listener_over_loopback() {
        let bind = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap();
        let Discovery::Host(_endpoint, advertise) = discover(bind).unwrap() else {
            panic!("first player must host")
        };
        let join = std::thread::spawn(move || matches!(discover(bind), Ok(Discovery::Join(_))));
        while !join.is_finished() {
            assert!(advertise());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(join.join().unwrap());
    }
}
