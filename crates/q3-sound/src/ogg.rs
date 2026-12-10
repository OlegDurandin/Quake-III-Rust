//! Ogg Vorbis decoding (ioq3 `snd_codec_ogg.c`), for music such as
//! OpenArena's: the retail engine only played WAV files.

use crate::mem::{WAV_FORMAT_PCM, WavInfo};

/// `S_OGG_CodecLoad`: decodes a whole Ogg Vorbis file to 16-bit
/// little-endian interleaved PCM, with a [`WavInfo`] describing it as if it
/// were a WAV whose data starts at offset 0. `None` if it isn't valid Ogg
/// Vorbis or has no samples.
pub fn decode(data: &[u8]) -> Option<(WavInfo, Vec<u8>)> {
    let mut reader = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(data)).ok()?;
    let channels = i32::from(reader.ident_hdr.audio_channels);
    let rate = reader.ident_hdr.audio_sample_rate as i32;
    if !(1..=2).contains(&channels) || rate <= 0 {
        return None;
    }
    let mut pcm = Vec::new();
    // a decode error part way keeps what was decoded, as ioq3 does
    while let Ok(Some(packet)) = reader.read_dec_packet_itl() {
        pcm.extend(packet.iter().flat_map(|s| s.to_le_bytes()));
    }
    if pcm.len() < 2 * channels as usize {
        return None;
    }
    // `samples` is the data size over the sample width, as `GetWavinfo`
    let info = WavInfo { format: WAV_FORMAT_PCM, rate, width: 2, channels, samples: (pcm.len() / 2) as i32, dataofs: 0 };
    Some((info, pcm))
}
