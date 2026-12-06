//! Sequenced, fragmenting message channel (`net_chan.c`).
//!
//! Packet header:
//! ```text
//! 4   outgoing sequence; high bit set if this is a fragment
//! [2  qport (only client to server)]
//! [2  fragment start byte]
//! [2  fragment length; less than FRAGMENT_SIZE means the last fragment]
//! ```
//! A sequence of -1 marks an out-of-band packet instead.
//!
//! The qport works around NAT routers that remap the client's source port
//! during play: if the base address and qport match, the channel matches.

use q3_shared::com_printf;

use crate::cvar::{CvarRef, Cvars, flags};
use crate::error::{ComError, Q3Result};
use crate::msg::{MAX_MSGLEN, Msg};
use crate::net::{MAX_PACKETLEN, Net, NetAdr, NetSrc};

pub const FRAGMENT_SIZE: usize = MAX_PACKETLEN - 100;
const FRAGMENT_BIT: u32 = 1 << 31;

/// Settings shared by all channels (`Netchan_Init`).
#[derive(Debug, Clone)]
pub struct NetchanConfig {
    /// `net_qport`.
    pub qport: CvarRef,
    pub showpackets: CvarRef,
    pub showdrop: CvarRef,
}

impl NetchanConfig {
    /// `Netchan_Init`: `port` seeds the default qport.
    pub fn new(cvars: &mut Cvars, port: i32) -> Self {
        NetchanConfig {
            qport: cvars.get("net_qport", &(port & 0xffff).to_string(), flags::INIT),
            showpackets: cvars.get("showpackets", "0", flags::TEMP),
            showdrop: cvars.get("showdrop", "0", flags::TEMP),
        }
    }
}

/// A channel to a remote system (`netchan_t`).
#[derive(Debug, Clone)]
pub struct Netchan {
    pub sock: NetSrc,
    /// Between the last incoming sequence and this one.
    pub dropped: i32,
    pub remote_address: NetAdr,
    /// qport value to write when transmitting.
    pub qport: i32,
    // sequencing variables
    pub incoming_sequence: i32,
    pub outgoing_sequence: i32,
    // incoming fragment assembly buffer
    fragment_sequence: i32,
    fragment_buffer: Vec<u8>,
    // outgoing fragment buffer: the message is only transmitted in
    // fragments while `unsent_fragments` is set
    pub unsent_fragments: bool,
    unsent_fragment_start: usize,
    unsent_buffer: Vec<u8>,
}

fn sock_name(s: NetSrc) -> &'static str {
    match s {
        NetSrc::Client => "client",
        NetSrc::Server => "server",
    }
}

impl Netchan {
    /// `Netchan_Setup`.
    pub fn new(sock: NetSrc, remote_address: NetAdr, qport: i32) -> Self {
        Netchan {
            sock,
            dropped: 0,
            remote_address,
            qport,
            incoming_sequence: 0,
            outgoing_sequence: 1,
            fragment_sequence: 0,
            fragment_buffer: Vec::new(),
            unsent_fragments: false,
            unsent_fragment_start: 0,
            unsent_buffer: Vec::new(),
        }
    }

    /// Bytes of the current message not sent yet
    /// (`unsentLength - unsentFragmentStart`).
    pub fn unsent_length(&self) -> usize {
        if self.unsent_fragments { self.unsent_buffer.len() - self.unsent_fragment_start } else { 0 }
    }

    /// `Netchan_TransmitNextFragment`: sends one fragment of the current
    /// message.
    pub fn transmit_next_fragment(&mut self, net: &mut Net, cfg: &NetchanConfig) {
        let mut send = Msg::new_oob(MAX_PACKETLEN);
        send.write_long((self.outgoing_sequence as u32 | FRAGMENT_BIT) as i32);
        // send the qport if we are a client
        if self.sock == NetSrc::Client {
            send.write_short(cfg.qport.integer());
        }
        let start = self.unsent_fragment_start;
        let len = FRAGMENT_SIZE.min(self.unsent_buffer.len() - start);
        send.write_short(start as i32);
        send.write_short(len as i32);
        send.write_data(&self.unsent_buffer[start..start + len]);
        net.send_packet(self.sock, send.as_bytes(), &self.remote_address);

        if cfg.showpackets.is_set() {
            com_printf!(
                "{} send {:4} : s={} fragment={},{}\n",
                sock_name(self.sock),
                send.cursize,
                self.outgoing_sequence,
                start,
                len
            );
        }

        self.unsent_fragment_start += len;
        // this exit condition is a little tricky, because a packet that is
        // exactly the fragment length still needs to send a second packet
        // of zero length so that the other side can tell there aren't more
        // to follow
        if self.unsent_fragment_start == self.unsent_buffer.len() && len != FRAGMENT_SIZE {
            self.outgoing_sequence += 1;
            self.unsent_fragments = false;
        }
    }

    /// `Netchan_Transmit`: sends a message, fragmenting if necessary. A zero
    /// length message still generates a packet.
    pub fn transmit(&mut self, net: &mut Net, cfg: &NetchanConfig, data: &[u8]) -> Q3Result<()> {
        if data.len() > MAX_MSGLEN {
            return Err(ComError::drop(format!("Netchan_Transmit: length = {}", data.len())));
        }
        self.unsent_fragment_start = 0;

        // fragment large reliable messages
        if data.len() >= FRAGMENT_SIZE {
            self.unsent_fragments = true;
            self.unsent_buffer = data.to_vec();
            // only send the first fragment now
            self.transmit_next_fragment(net, cfg);
            return Ok(());
        }

        let mut send = Msg::new_oob(MAX_PACKETLEN);
        send.write_long(self.outgoing_sequence);
        self.outgoing_sequence += 1;
        if self.sock == NetSrc::Client {
            send.write_short(cfg.qport.integer());
        }
        send.write_data(data);
        net.send_packet(self.sock, send.as_bytes(), &self.remote_address);

        if cfg.showpackets.is_set() {
            com_printf!(
                "{} send {:4} : s={} ack={}\n",
                sock_name(self.sock),
                send.cursize,
                self.outgoing_sequence - 1,
                self.incoming_sequence
            );
        }
        Ok(())
    }

    /// `Netchan_Process`: returns false if the message should not be
    /// processed: out of order, a duplicate, or a fragment of a message that
    /// isn't complete yet.
    ///
    /// On success `msg` is positioned after the header (`readcount`/`bit`)
    /// and, for a reassembled message, holds the whole message preceded by
    /// the sequence number.
    pub fn process(&mut self, msg: &mut Msg, cfg: &NetchanConfig) -> bool {
        // get sequence numbers
        msg.begin_reading_oob();
        let mut sequence = msg.read_long();
        let fragmented = sequence as u32 & FRAGMENT_BIT != 0;
        if fragmented {
            sequence = (sequence as u32 & !FRAGMENT_BIT) as i32;
        }
        // read the qport if we are a server
        if self.sock == NetSrc::Server {
            msg.read_short();
        }
        let (fragment_start, fragment_length) =
            if fragmented { (msg.read_short(), msg.read_short()) } else { (0, 0) };

        if cfg.showpackets.is_set() {
            if fragmented {
                com_printf!(
                    "{} recv {:4} : s={} fragment={},{}\n",
                    sock_name(self.sock),
                    msg.cursize,
                    sequence,
                    fragment_start,
                    fragment_length
                );
            } else {
                com_printf!("{} recv {:4} : s={}\n", sock_name(self.sock), msg.cursize, sequence);
            }
        }

        // discard out of order or duplicated packets
        if sequence <= self.incoming_sequence {
            if cfg.showdrop.is_set() || cfg.showpackets.is_set() {
                com_printf!(
                    "{}:Out of order packet {} at {}\n",
                    self.remote_address,
                    sequence,
                    self.incoming_sequence
                );
            }
            return false;
        }

        // dropped packets don't keep the message from being used
        self.dropped = sequence - (self.incoming_sequence + 1);
        if self.dropped > 0 && (cfg.showdrop.is_set() || cfg.showpackets.is_set()) {
            com_printf!("{}:Dropped {} packets at {}\n", self.remote_address, self.dropped, sequence);
        }

        if !fragmented {
            self.incoming_sequence = sequence;
            return true;
        }

        // make sure we add the fragments in correct order; either a packet
        // was dropped, or we received this one too soon. We don't reconstruct
        // the fragments, we just toss this packet and wait for the next one
        if sequence != self.fragment_sequence {
            self.fragment_sequence = sequence;
            self.fragment_buffer.clear();
        }
        if fragment_start != self.fragment_buffer.len() as i32 {
            if cfg.showdrop.is_set() || cfg.showpackets.is_set() {
                com_printf!("{}:Dropped a message fragment\n", self.remote_address);
            }
            return false;
        }

        // copy the fragment to the fragment buffer
        if fragment_length < 0
            || msg.readcount + fragment_length as usize > msg.cursize
            || self.fragment_buffer.len() + fragment_length as usize > MAX_MSGLEN
        {
            if cfg.showdrop.is_set() || cfg.showpackets.is_set() {
                com_printf!("{}:illegal fragment length\n", self.remote_address);
            }
            return false;
        }
        let start = msg.readcount;
        self.fragment_buffer.extend_from_slice(&msg.data[start..start + fragment_length as usize]);

        // if this wasn't the last fragment, don't process anything
        if fragment_length as usize == FRAGMENT_SIZE {
            return false;
        }
        if self.fragment_buffer.len() + 4 > msg.maxsize {
            com_printf!(
                "{}:fragmentLength {} > msg->maxsize\n",
                self.remote_address,
                self.fragment_buffer.len()
            );
            return false;
        }

        // copy the full message over the partial fragment; make sure the
        // sequence number is still there
        msg.data[..4].copy_from_slice(&sequence.to_le_bytes());
        let n = self.fragment_buffer.len();
        msg.data[4..4 + n].copy_from_slice(&self.fragment_buffer);
        msg.cursize = n + 4;
        self.fragment_buffer.clear();
        msg.readcount = 4; // past the sequence number
        msg.bit = 32; // past the sequence number

        // the sequence number is only updated once the whole message arrives
        self.incoming_sequence = sequence;
        true
    }
}

/// The XOR scrambling applied to game packets (`CL_Netchan_Encode`,
/// `SV_Netchan_Decode` and friends): bytes from `start` on are xor'ed with a
/// running key mixed from `key` and the characters of `string`, which both
/// sides know (the last acknowledged reliable command).
pub fn xor_payload(data: &mut [u8], start: usize, key: u8, string: &[u8]) {
    let mut key = key;
    let mut index = 0;
    for (i, b) in data.iter_mut().enumerate().skip(start) {
        if index >= string.len() || string[index] == 0 {
            index = 0;
        }
        let c = string.get(index).copied().unwrap_or(0);
        let c = if c > 127 || c == b'%' { b'.' } else { c };
        key ^= c.wrapping_shl((i & 1) as u32);
        index += 1;
        *b ^= key;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Net, NetchanConfig, Netchan, Netchan) {
        let mut cvars = Cvars::new();
        let cfg = NetchanConfig::new(&mut cvars, 4242);
        let client = Netchan::new(NetSrc::Client, NetAdr::LOOPBACK, 4242);
        let server = Netchan::new(NetSrc::Server, NetAdr::LOOPBACK, 4242);
        (Net::new(), cfg, client, server)
    }

    #[test]
    fn small_message() {
        let (mut net, cfg, mut client, mut server) = setup();
        client.transmit(&mut net, &cfg, b"hello").unwrap();
        let (_, data) = net.get_loop_packet(NetSrc::Server).unwrap();
        // sequence 1, qport 4242
        assert_eq!(&data[..6], &[1, 0, 0, 0, 0x92, 0x10]);
        let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
        assert!(server.process(&mut msg, &cfg));
        assert_eq!(&msg.data[msg.readcount..msg.cursize], b"hello");
        assert_eq!(server.incoming_sequence, 1);
        // a duplicate is rejected
        let mut dup = Msg::from_bytes(&data, MAX_MSGLEN);
        assert!(!server.process(&mut dup, &cfg));
    }

    #[test]
    fn fragmented_message() {
        let (mut net, cfg, mut client, mut server) = setup();
        let big: Vec<u8> = (0..FRAGMENT_SIZE * 2).map(|i| i as u8).collect();
        server.transmit(&mut net, &cfg, &big).unwrap();
        while server.unsent_fragments {
            server.transmit_next_fragment(&mut net, &cfg);
        }
        let mut done = None;
        while let Some((_, data)) = net.get_loop_packet(NetSrc::Client) {
            let mut msg = Msg::from_bytes(&data, MAX_MSGLEN);
            if client.process(&mut msg, &cfg) {
                done = Some(msg);
            }
        }
        let msg = done.expect("reassembled");
        assert_eq!(msg.readcount, 4);
        assert_eq!(&msg.data[4..msg.cursize], &big[..]);
        assert_eq!(server.outgoing_sequence, 2);
    }

    #[test]
    fn xor_is_symmetric() {
        let mut data = b"0123456789abcdefghij".to_vec();
        let orig = data.clone();
        xor_payload(&mut data, 4, 0x5a, b"say %hi\xff");
        assert_eq!(&data[..4], &orig[..4]);
        assert_ne!(data, orig);
        xor_payload(&mut data, 4, 0x5a, b"say %hi\xff");
        assert_eq!(data, orig);
    }
}
