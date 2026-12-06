//! The server side of the scrambled game channel.
//!
//! Port of `code/server/sv_net_chan.c`.

use q3_common::msg::Msg;
use q3_common::netchan::xor_payload;
use q3_common::net::Net;
use q3_shared::latin1;

use crate::{Client, MAX_RELIABLE_COMMANDS, ServerCvars, svc};

/// Server messages are scrambled from this byte on (after the reliable
/// acknowledge).
const SV_ENCODE_START: usize = 4;
/// Client messages are scrambled from this byte on (after serverId,
/// messageAcknowledge and reliableAcknowledge).
const SV_DECODE_START: usize = 12;

/// A message waiting for the fragments of an earlier one to go out
/// (`netchan_buffer_t`).
#[derive(Debug, Clone)]
pub struct QueuedMsg {
    pub msg: Msg,
    /// The command string the message is scrambled with, as it was when the
    /// message was queued (ioq3 keeps it with the message, so a command
    /// received meanwhile does not break the scrambling).
    pub client_command_string: String,
}

/// `SV_Netchan_Encode`: scrambles an outgoing message with the client
/// challenge, the outgoing sequence and the last client command.
fn encode(client: &Client, msg: &mut Msg, client_command_string: &str) {
    if msg.cursize < SV_ENCODE_START {
        return;
    }
    let key = (client.challenge ^ client.netchan.outgoing_sequence) as u8;
    let string = latin1::encode(client_command_string);
    let len = msg.cursize;
    xor_payload(&mut msg.data[..len], SV_ENCODE_START, key, &string);
}

/// `SV_Netchan_Decode`: unscrambles an incoming message with the client
/// challenge, serverId, messageAcknowledge and the last reliable command it
/// acknowledged.
fn decode(client: &Client, msg: &mut Msg) {
    let (readcount, bit, oob) = (msg.readcount, msg.bit, msg.oob);
    msg.oob = false;
    let server_id = msg.read_long();
    let message_acknowledge = msg.read_long();
    let reliable_acknowledge = msg.read_long();
    msg.oob = oob;
    msg.bit = bit;
    msg.readcount = readcount;

    let cmd = &client.reliable_commands[(reliable_acknowledge & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize];
    let string = latin1::encode(cmd);
    let key = (client.challenge ^ server_id ^ message_acknowledge) as u8;
    let len = msg.cursize;
    if readcount + SV_DECODE_START < len {
        xor_payload(&mut msg.data[..len], readcount + SV_DECODE_START, key, &string);
    }
}

impl Client {
    /// `SV_Netchan_TransmitNextFragment`: sends the next fragment of the
    /// current message, or else the next queued message. Returns false if
    /// nothing was sent.
    ///
    /// ioq3 splits the queue pop into `SV_Netchan_TransmitNextInQueue`; the
    /// behaviour is the same.
    pub(crate) fn transmit_next_fragment(&mut self, net: &mut Net, cvars: &ServerCvars) -> bool {
        if self.netchan.unsent_fragments {
            self.netchan.transmit_next_fragment(net, &cvars.netchan);
            return true;
        }
        let Some(mut q) = self.netchan_queue.pop_front() else { return false };
        q3_shared::com_dprintf!("#462 Netchan_TransmitNextFragment: popping a queued message for transmit\n");
        encode(self, &mut q.msg, &q.client_command_string);
        let len = q.msg.cursize;
        // the message was checked against MAX_MSGLEN when it was written
        let _ = self.netchan.transmit(net, &cvars.netchan, &q.msg.data[..len]);
        true
    }

    /// `SV_Netchan_Transmit`: ends the message and sends it, or queues it
    /// behind unsent fragments (bug 462: a fragmenting gamestate and
    /// snapshot must go out in order).
    ///
    /// ioq3 fix: also queue when the queue is not empty, otherwise a new
    /// message overtakes the queued ones.
    pub(crate) fn netchan_transmit(&mut self, net: &mut Net, cvars: &ServerCvars, mut msg: Msg) {
        msg.write_byte(svc::EOF);
        if self.netchan.unsent_fragments || !self.netchan_queue.is_empty() {
            q3_shared::com_dprintf!("#462 SV_Netchan_Transmit: unsent fragments, stacked\n");
            // stored unencoded: the encoding depends on the sequence number
            // it goes out with
            self.netchan_queue.push_back(QueuedMsg {
                msg,
                client_command_string: self.last_client_command_string.clone(),
            });
            // 1.32 also sent the next fragment here; ioq3 leaves that to the
            // regular fragment pump so the rate limit holds
        } else {
            let s = self.last_client_command_string.clone();
            encode(self, &mut msg, &s);
            let len = msg.cursize;
            let _ = self.netchan.transmit(net, &cvars.netchan, &msg.data[..len]);
        }
    }

    /// `SV_Netchan_Process`: false if the packet must not be processed.
    pub(crate) fn netchan_process(&mut self, msg: &mut Msg, cvars: &ServerCvars) -> bool {
        if !self.netchan.process(msg, &cvars.netchan) {
            return false;
        }
        decode(self, msg);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_skips_header_and_is_an_involution() {
        let mut client = Client::default();
        client.challenge = 0x1234;
        client.netchan.outgoing_sequence = 7;
        let mut msg = Msg::new(64);
        msg.write_long(99);
        msg.write_data(b"payload bytes");
        let before = msg.as_bytes().to_vec();
        encode(&client, &mut msg, "say hi");
        assert_eq!(&msg.as_bytes()[..4], &before[..4]);
        assert_ne!(msg.as_bytes(), &before[..]);
        encode(&client, &mut msg, "say hi");
        assert_eq!(msg.as_bytes(), &before[..]);
    }
}
