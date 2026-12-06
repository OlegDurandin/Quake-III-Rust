//! The client side of the network channel (message encoding).
//!
//! Port of `code/client/cl_net_chan.c`. Game packets are scrambled with a
//! key mixed from the challenge, the sequence numbers and the last
//! acknowledged reliable command, which both sides know
//! ([`q3_common::netchan::xor_payload`]); the server side is
//! `q3_server::netchan`.

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_common::msg::Msg;
use q3_common::netchan::{NetchanConfig, xor_payload};
use q3_common::protocol::{MAX_RELIABLE_COMMANDS, clc};
use q3_shared::{com_dprintf, latin1};

use crate::{ClCtx, ClientConnection};

/// Client messages are scrambled from this byte on (after serverId,
/// messageAcknowledge and reliableAcknowledge).
pub const CL_ENCODE_START: usize = 12;
/// Server messages are scrambled from this byte on, counted from the end of
/// the netchan header (after the reliableAcknowledge).
pub const CL_DECODE_START: usize = 4;

/// The command a reliable sequence number refers to.
fn command_for(commands: &[String], sequence: i32) -> &str {
    commands
        .get((sequence & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize)
        .map_or("", |s| s.as_str())
}

/// `CL_Netchan_Encode`: scrambles an outgoing message (already ended with
/// `clc_EOF`). The first 12 bytes are always serverId, messageAcknowledge
/// and reliableAcknowledge; they are read back from the message to build
/// the key, as the server reads them to unscramble it.
pub fn netchan_encode(clc: &ClientConnection, msg: &mut Msg) {
    if msg.cursize <= CL_ENCODE_START {
        return;
    }
    let (readcount, bit, oob) = (msg.readcount, msg.bit, msg.oob);
    msg.bit = 0;
    msg.readcount = 0;
    msg.oob = false;
    let server_id = msg.read_long();
    let message_acknowledge = msg.read_long();
    let reliable_acknowledge = msg.read_long();
    msg.oob = oob;
    msg.bit = bit;
    msg.readcount = readcount;

    // the last received, now acknowledged server command
    let string = latin1::encode(command_for(&clc.server_commands, reliable_acknowledge));
    let key = (clc.challenge ^ server_id ^ message_acknowledge) as u8;
    let len = msg.cursize;
    xor_payload(&mut msg.data[..len], CL_ENCODE_START, key, &string);
}

/// `CL_Netchan_Decode`: unscrambles an incoming message whose netchan
/// header has been read. The first four bytes after the header are always
/// the reliableAcknowledge.
pub fn netchan_decode(clc: &ClientConnection, msg: &mut Msg) {
    let (readcount, bit, oob) = (msg.readcount, msg.bit, msg.oob);
    msg.oob = false;
    let reliable_acknowledge = msg.read_long();
    msg.oob = oob;
    msg.bit = bit;
    msg.readcount = readcount;

    // the last sent and with this message acknowledged client command
    let string = latin1::encode(command_for(&clc.reliable_commands, reliable_acknowledge));
    // xor the challenge with the netchan sequence number (something that
    // changes every message)
    let Some(seq) = msg.data.get(..4) else { return };
    let seq = i32::from_le_bytes([seq[0], seq[1], seq[2], seq[3]]);
    let key = (clc.challenge ^ seq) as u8;
    let len = msg.cursize.min(msg.data.len());
    if readcount + CL_DECODE_START < len {
        xor_payload(&mut msg.data[..len], readcount + CL_DECODE_START, key, &string);
    }
}

/// The netchan settings (`Netchan_Init`): `net_qport`, `showpackets`,
/// `showdrop`. Registered by `Com_Init`; looking them up returns the
/// existing cvars.
fn netchan_config(com: &mut Common) -> NetchanConfig {
    NetchanConfig::new(&mut com.cvars, 0)
}

impl ClCtx<'_> {
    /// `CL_Netchan_Transmit`: ends `msg` with `clc_EOF`, encodes it and
    /// sends it on `clc.netchan`.
    ///
    /// ioq3 fix: all fragments of a message that had to be fragmented go
    /// out at once (the retail client only sent them from the frame loop,
    /// so a following message could be sent before them, #462).
    pub fn netchan_transmit(&mut self, msg: &mut Msg) -> Q3Result<()> {
        msg.write_byte(clc::EOF);
        netchan_encode(&self.cl.clc, msg);
        let cfg = netchan_config(self.com);
        let len = msg.cursize;
        self.cl.clc.netchan.transmit(&mut self.com.net, &cfg, &msg.data[..len])?;
        while self.cl.clc.netchan.unsent_fragments {
            com_dprintf!("WARNING: #462 unsent fragments (not supposed to happen!)\n");
            self.cl.clc.netchan.transmit_next_fragment(&mut self.com.net, &cfg);
        }
        Ok(())
    }

    /// `CL_Netchan_TransmitNextFragment`: sends the next fragment of the
    /// current message, if there is one (ioq3 checks `unsentFragments`).
    pub fn netchan_transmit_next_fragment(&mut self) -> Q3Result<()> {
        if self.cl.clc.netchan.unsent_fragments {
            let cfg = netchan_config(self.com);
            self.cl.clc.netchan.transmit_next_fragment(&mut self.com.net, &cfg);
        }
        Ok(())
    }

    /// `CL_Netchan_Process`: processes and decodes a packet; false if it
    /// should be ignored (out of order, duplicated or a fragment).
    pub fn netchan_process(&mut self, msg: &mut Msg) -> Q3Result<bool> {
        let cfg = netchan_config(self.com);
        if !self.cl.clc.netchan.process(msg, &cfg) {
            return Ok(false);
        }
        netchan_decode(&self.cl.clc, msg);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_common::msg::MAX_MSGLEN;

    /// The server's `SV_Netchan_Encode` (crates/q3-server/src/netchan.rs).
    fn sv_encode(challenge: i32, outgoing_sequence: i32, last_client_command: &str, msg: &mut Msg) {
        if msg.cursize < 4 {
            return;
        }
        let key = (challenge ^ outgoing_sequence) as u8;
        let len = msg.cursize;
        xor_payload(&mut msg.data[..len], 4, key, &latin1::encode(last_client_command));
    }

    /// The server's `SV_Netchan_Decode`, with the netchan header already
    /// read (`readcount` past it).
    fn sv_decode(challenge: i32, reliable_commands: &[String], msg: &mut Msg) {
        let (readcount, bit, oob) = (msg.readcount, msg.bit, msg.oob);
        msg.oob = false;
        let server_id = msg.read_long();
        let message_acknowledge = msg.read_long();
        let reliable_acknowledge = msg.read_long();
        msg.oob = oob;
        msg.bit = bit;
        msg.readcount = readcount;
        let cmd = command_for(reliable_commands, reliable_acknowledge);
        let key = (challenge ^ server_id ^ message_acknowledge) as u8;
        let len = msg.cursize;
        if readcount + 12 < len {
            xor_payload(&mut msg.data[..len], readcount + 12, key, &latin1::encode(cmd));
        }
    }

    #[test]
    fn client_message_decodes_on_the_server() {
        let mut clc = ClientConnection { challenge: 0x5a5a1234, ..Default::default() };
        clc.server_commands[3] = "print \"hello %s\"\n".into();
        // what the server remembers as our acknowledged command string
        let server_side_commands = clc.server_commands.clone();

        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_long(77); // serverId
        msg.write_long(1234); // messageAcknowledge
        msg.write_long(3); // reliableAcknowledge
        msg.write_byte(clc::CLIENT_COMMAND);
        msg.write_long(1);
        msg.write_string("say scrambled");
        msg.write_byte(clc::EOF);
        let plain = msg.as_bytes().to_vec();
        netchan_encode(&clc, &mut msg);
        assert_eq!(&msg.as_bytes()[..CL_ENCODE_START], &plain[..CL_ENCODE_START]);
        assert_ne!(msg.as_bytes(), &plain[..]);

        // the server reads the netchan header, then decodes
        let mut rx = Msg::from_bytes(msg.as_bytes(), MAX_MSGLEN);
        rx.bitstream();
        sv_decode(clc.challenge, &server_side_commands, &mut rx);
        assert_eq!(rx.as_bytes(), &plain[..]);
        assert_eq!(rx.read_long(), 77);
        assert_eq!(rx.read_long(), 1234);
        assert_eq!(rx.read_long(), 3);
        assert_eq!(rx.read_byte(), clc::CLIENT_COMMAND);
        assert_eq!(rx.read_long(), 1);
        assert_eq!(rx.read_string(), "say scrambled");
    }

    #[test]
    fn server_message_decodes_on_the_client() {
        let mut clc = ClientConnection { challenge: -98765, ..Default::default() };
        clc.reliable_commands[5] = "userinfo \"\\name\\\u{e9}\"".into();

        // netchan header (sequence) + payload, as the server sends it
        let sequence = 4242;
        let mut msg = Msg::new_oob(MAX_MSGLEN);
        msg.write_long(sequence);
        let header = msg.cursize;
        let mut body = Msg::new(MAX_MSGLEN);
        body.bitstream();
        body.write_long(5); // reliableAcknowledge
        body.write_byte(q3_common::protocol::svc::SERVER_COMMAND);
        body.write_long(9);
        body.write_string("cs 3 \"abc\"");
        body.write_byte(q3_common::protocol::svc::EOF);
        let mut sv_msg = body.clone();
        sv_encode(clc.challenge, sequence, &clc.reliable_commands[5], &mut sv_msg);
        msg.write_data(sv_msg.as_bytes());

        let mut rx = Msg::from_bytes(msg.as_bytes(), MAX_MSGLEN);
        rx.begin_reading_oob();
        assert_eq!(rx.read_long(), sequence);
        assert_eq!(rx.readcount, header);
        netchan_decode(&clc, &mut rx);
        assert_eq!(&rx.as_bytes()[header..], body.as_bytes());
    }
}
