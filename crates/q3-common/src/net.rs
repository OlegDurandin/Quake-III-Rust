//! Network addresses, loopback queues and the UDP socket
//! (`net_chan.c` address helpers and `unix/unix_net.c`).

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use q3_shared::{com_dprintf, com_printf};

use crate::cvar::Cvars;
use crate::error::{ComError, Q3Result};
use crate::msg::MAX_MSGLEN;

/// Max size of a network packet.
pub const MAX_PACKETLEN: usize = 1400;
pub const PORT_MASTER: u16 = 27950;
pub const PORT_UPDATE: u16 = 27951;
pub const PORT_AUTHORIZE: u16 = 27952;
pub const PORT_SERVER: u16 = 27960;
/// Broadcast scan this many ports after `PORT_SERVER` so a single machine
/// can run multiple servers.
pub const NUM_SERVER_PORTS: u16 = 4;
const MAX_LOOPBACK: usize = 16;

/// `netadrtype_t`. IPX is not supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetAdrType {
    /// An address lookup failed.
    #[default]
    Bad,
    Bot,
    Loopback,
    Broadcast,
    Ip,
}

/// `netadr_t`. The port is kept in host byte order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NetAdr {
    pub kind: NetAdrType,
    pub ip: [u8; 4],
    pub port: u16,
}

impl NetAdr {
    pub const LOOPBACK: NetAdr = NetAdr { kind: NetAdrType::Loopback, ip: [0; 4], port: 0 };
    pub const BOT: NetAdr = NetAdr { kind: NetAdrType::Bot, ip: [0; 4], port: 0 };

    pub fn ip(ip: [u8; 4], port: u16) -> Self {
        NetAdr { kind: NetAdrType::Ip, ip, port }
    }

    fn from_socket(addr: SocketAddr) -> Self {
        match addr {
            SocketAddr::V4(a) => NetAdr::ip(a.ip().octets(), a.port()),
            SocketAddr::V6(a) => match a.ip().to_ipv4_mapped() {
                Some(v4) => NetAdr::ip(v4.octets(), a.port()),
                None => NetAdr::default(),
            },
        }
    }

    fn to_socket(self) -> Option<SocketAddrV4> {
        match self.kind {
            NetAdrType::Ip => Some(SocketAddrV4::new(Ipv4Addr::from(self.ip), self.port)),
            NetAdrType::Broadcast => Some(SocketAddrV4::new(Ipv4Addr::BROADCAST, self.port)),
            _ => None,
        }
    }

    /// `NET_CompareBaseAdr`: compares without the port.
    pub fn base_eq(&self, b: &NetAdr) -> bool {
        if self.kind != b.kind {
            return false;
        }
        match self.kind {
            NetAdrType::Loopback => true,
            NetAdrType::Ip => self.ip == b.ip,
            _ => false,
        }
    }

    /// `NET_CompareAdr`.
    pub fn same(&self, b: &NetAdr) -> bool {
        if self.kind != b.kind {
            return false;
        }
        match self.kind {
            NetAdrType::Loopback => true,
            NetAdrType::Ip => self.ip == b.ip && self.port == b.port,
            _ => false,
        }
    }

    /// `NET_IsLocalAddress`.
    pub fn is_local(&self) -> bool {
        self.kind == NetAdrType::Loopback
    }

    /// `Sys_IsLANAddress`. The original compares against the machine's
    /// interface addresses by network class; here the private, loopback and
    /// link-local ranges are treated as LAN, which covers the same cases
    /// without enumerating interfaces.
    pub fn is_lan(&self) -> bool {
        match self.kind {
            NetAdrType::Loopback => true,
            NetAdrType::Ip => {
                let ip = Ipv4Addr::from(self.ip);
                ip.is_private() || ip.is_loopback() || ip.is_link_local()
            }
            _ => false,
        }
    }

    /// `NET_BaseAdrToString`: without the port.
    pub fn base_to_string(&self) -> String {
        match self.kind {
            NetAdrType::Loopback => "loopback".into(),
            NetAdrType::Bot => "bot".into(),
            _ => format!("{}.{}.{}.{}", self.ip[0], self.ip[1], self.ip[2], self.ip[3]),
        }
    }

    /// `NET_StringToAdr`: `localhost` is the loopback; otherwise
    /// `host[:port]`, resolving names. The default port is `PORT_SERVER`.
    pub fn parse(s: &str) -> Option<NetAdr> {
        if s == "localhost" {
            return Some(NetAdr::LOOPBACK);
        }
        let (host, port) = match s.split_once(':') {
            Some((h, p)) => (h, q3_shared::strings::atoi(p) as u16),
            None => (s, PORT_SERVER),
        };
        let ip = match host.parse::<Ipv4Addr>() {
            Ok(ip) => ip,
            Err(_) => (host, 0u16).to_socket_addrs().ok()?.find_map(|a| match a {
                SocketAddr::V4(v4) => Some(*v4.ip()),
                SocketAddr::V6(_) => None,
            })?,
        };
        if ip == Ipv4Addr::BROADCAST {
            return None;
        }
        Some(NetAdr::ip(ip.octets(), port))
    }
}

impl std::fmt::Display for NetAdr {
    /// `NET_AdrToString`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            NetAdrType::Loopback => f.write_str("loopback"),
            NetAdrType::Bot => f.write_str("bot"),
            _ => write!(f, "{}.{}.{}.{}:{}", self.ip[0], self.ip[1], self.ip[2], self.ip[3], self.port),
        }
    }
}

/// Which side of the local connection a packet belongs to (`netsrc_t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetSrc {
    Client = 0,
    Server = 1,
}

impl NetSrc {
    fn other(self) -> NetSrc {
        match self {
            NetSrc::Client => NetSrc::Server,
            NetSrc::Server => NetSrc::Client,
        }
    }
}

/// Queue of packets between the local client and server (`loopback_t`).
#[derive(Debug, Default)]
struct Loopback {
    msgs: std::collections::VecDeque<Vec<u8>>,
}

/// The engine's network state: one UDP socket plus the loopback queues.
#[derive(Debug, Default)]
pub struct Net {
    socket: Option<UdpSocket>,
    loopbacks: [Loopback; 2],
    /// Port actually bound.
    pub port: u16,
}

impl Net {
    pub fn new() -> Self {
        Self::default()
    }

    /// `NET_OpenIP`: binds `net_ip:net_port`, trying the next nine ports if
    /// it is taken.
    pub fn open_ip(&mut self, cvars: &mut Cvars) -> Q3Result<()> {
        let ip = cvars.get("net_ip", "localhost", 0).string().clone();
        let port = cvars.get("net_port", &PORT_SERVER.to_string(), 0).integer() as u16;
        // "localhost" means all interfaces, as in the original
        let bind_ip = if ip.is_empty() || ip.eq_ignore_ascii_case("localhost") {
            Ipv4Addr::UNSPECIFIED
        } else {
            NetAdr::parse(&ip).map_or(Ipv4Addr::UNSPECIFIED, |a| Ipv4Addr::from(a.ip))
        };
        for i in 0..10 {
            let p = port.wrapping_add(i);
            com_printf!("Opening IP socket: {}:{}\n", bind_ip, p);
            match UdpSocket::bind((bind_ip, p)) {
                Ok(s) => {
                    s.set_nonblocking(true).map_err(|e| ComError::fatal(format!("NET_IPSocket: {e}")))?;
                    let _ = s.set_broadcast(true);
                    let p = s.local_addr().map_or(p, |a| a.port());
                    self.socket = Some(s);
                    self.port = p;
                    cvars.set_value("net_port", f32::from(p));
                    return Ok(());
                }
                Err(e) => com_printf!("WARNING: UDP_OpenSocket: bind: {}\n", e),
            }
        }
        Err(ComError::fatal("Couldn't allocate IP port"))
    }

    /// `NET_Shutdown`.
    pub fn close(&mut self) {
        self.socket = None;
    }

    pub fn is_open(&self) -> bool {
        self.socket.is_some()
    }

    /// `NET_SendPacket`.
    pub fn send_packet(&mut self, sock: NetSrc, data: &[u8], to: &NetAdr) {
        match to.kind {
            NetAdrType::Loopback => {
                let q = &mut self.loopbacks[sock.other() as usize].msgs;
                if q.len() == MAX_LOOPBACK {
                    q.pop_front();
                }
                q.push_back(data[..data.len().min(MAX_MSGLEN)].to_vec());
            }
            NetAdrType::Bot | NetAdrType::Bad => {}
            NetAdrType::Ip | NetAdrType::Broadcast => {
                let (Some(s), Some(addr)) = (&self.socket, to.to_socket()) else { return };
                if let Err(e) = s.send_to(data, addr) {
                    // some PPP links do not allow broadcasts
                    if to.kind != NetAdrType::Broadcast {
                        com_printf!("NET_SendPacket: {} to {}\n", e, to);
                    }
                }
            }
        }
    }

    /// `NET_OutOfBandPrint`: a text message in an out-of-band datagram.
    pub fn out_of_band_print(&mut self, sock: NetSrc, to: &NetAdr, text: &str) {
        let mut data = vec![0xff; 4];
        data.extend(q3_shared::latin1::encode(text));
        self.send_packet(sock, &data, to);
    }

    /// `NET_OutOfBandData`: an out-of-band datagram whose payload after the
    /// 12th byte is Huffman compressed (only used for `connect`).
    pub fn out_of_band_data(&mut self, sock: NetSrc, to: &NetAdr, payload: &[u8]) {
        let mut data = vec![0xff; 4];
        data.extend_from_slice(payload);
        crate::huffman::compress(&mut data, 12);
        self.send_packet(sock, &data, to);
    }

    /// `NET_GetLoopPacket`.
    pub fn get_loop_packet(&mut self, sock: NetSrc) -> Option<(NetAdr, Vec<u8>)> {
        self.loopbacks[sock as usize].msgs.pop_front().map(|d| (NetAdr::LOOPBACK, d))
    }

    /// `Sys_GetPacket`: the next UDP datagram, if any.
    pub fn get_packet(&mut self) -> Option<(NetAdr, Vec<u8>)> {
        let s = self.socket.as_ref()?;
        let mut buf = vec![0u8; MAX_MSGLEN];
        loop {
            match s.recv_from(&mut buf) {
                Ok((n, from)) => {
                    let from = NetAdr::from_socket(from);
                    if n == buf.len() {
                        com_printf!("Oversize packet from {}\n", from);
                        continue;
                    }
                    buf.truncate(n);
                    return Some((from, buf));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return None,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => continue,
                Err(e) => {
                    com_dprintf!("NET_GetPacket: {}\n", e);
                    return None;
                }
            }
        }
    }

    /// `NET_Sleep`: waits up to `msec` for a packet (dedicated servers only
    /// sleep; clients run at full speed).
    pub fn sleep(&self, msec: u32) {
        let Some(s) = &self.socket else { return };
        if msec == 0 {
            return;
        }
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_millis(u64::from(msec))));
        let mut b = [0u8; 1];
        let _ = s.peek_from(&mut b);
        let _ = s.set_nonblocking(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = NetAdr::parse("192.168.1.5:27961").unwrap();
        assert_eq!(a, NetAdr::ip([192, 168, 1, 5], 27961));
        assert_eq!(a.to_string(), "192.168.1.5:27961");
        assert!(a.is_lan());
        assert_eq!(NetAdr::parse("10.0.0.1").unwrap().port, PORT_SERVER);
        assert_eq!(NetAdr::parse("localhost"), Some(NetAdr::LOOPBACK));
        assert_eq!(NetAdr::parse("255.255.255.255"), None);
        let b = NetAdr::ip([192, 168, 1, 5], 1);
        assert!(a.base_eq(&b) && !a.same(&b));
        assert!(!NetAdr::ip([8, 8, 8, 8], 1).is_lan());
    }

    #[test]
    fn loopback() {
        let mut net = Net::new();
        net.send_packet(NetSrc::Client, b"to server", &NetAdr::LOOPBACK);
        assert!(net.get_loop_packet(NetSrc::Client).is_none());
        let (from, data) = net.get_loop_packet(NetSrc::Server).unwrap();
        assert_eq!(from, NetAdr::LOOPBACK);
        assert_eq!(data, b"to server");
    }

    #[test]
    fn udp_round_trip() {
        let mut cvars = Cvars::new();
        cvars.set("net_port", "0");
        let mut net = Net::new();
        // port 0 asks the OS for a free port; skip if sockets are unavailable
        if net.open_ip(&mut cvars).is_err() {
            return;
        }
        let to = NetAdr::ip([127, 0, 0, 1], net.port);
        net.out_of_band_print(NetSrc::Server, &to, "getinfo xxx");
        net.sleep(500);
        let (_, data) = net.get_packet().expect("packet");
        assert_eq!(&data[..4], &[0xff; 4]);
        assert_eq!(&data[4..], b"getinfo xxx");
    }
}
