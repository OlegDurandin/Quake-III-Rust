//! RoQ cinematics.
//!
//! Port of `code/client/cl_cin.c`: the RoQ video decoder (vector-quantised
//! frames, DPCM sound) and cinematic playback, both full screen (the intro,
//! `cinematic` command) and on shaders / in the ui (`trap_CIN_*`).
//!
//! The C file keeps one shared decoder (`cin`: frame buffers, quad lists,
//! motion compensation table, read buffer), the codebooks and YUV tables as
//! globals, and a table of `MAX_VIDEO_HANDLES` videos (`cinTable`). They live
//! in [`Cinematics`]. Like the C code, the decoder is shared: videos played
//! at the same time take turns and restart when they get it back
//! (`CIN_RunCinematic`).
//!
//! Only the 32-bit path is ported: Q3 always decodes with
//! `samplesPerPixel == 4`, and the half size / smoothed double modes are
//! never switched on (`readQuadInfo` clears them).
//!
//! The C code streams the file; here the whole `.RoQ` file is read into
//! memory when it starts and the stream reads copy out of it, so the
//! chunk-by-chunk behaviour (including the read buffer contents) is the
//! same. RoQ files are untrusted input: every access to the frame buffers,
//! codebooks and read buffer is bounds checked, and a header describing a
//! frame larger than the frame buffers stops the video.

use q3_common::error::{ComError, Q3Result};
use q3_shared::com_dprintf;
use q3_shared::com_printf;

use crate::refapi::GlConfig;
use crate::sound::SoundSystem;
use crate::{ClCtx, ConnState};

// cinematic flags (`CIN_*`, q_shared.h)
pub const CIN_SYSTEM: i32 = 1;
pub const CIN_LOOP: i32 = 2;
pub const CIN_HOLD: i32 = 4;
pub const CIN_SILENT: i32 = 8;
pub const CIN_SHADER: i32 = 16;

/// `e_status`. The numeric values cross the VM interfaces
/// (`trap_CIN_RunCinematic` / `trap_CIN_StopCinematic`), so they are the C
/// ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum CinStatus {
    /// `FMV_IDLE`.
    #[default]
    Idle = 0,
    /// `FMV_PLAY`.
    Play = 1,
    /// `FMV_EOF`: all other conditions, i.e. stop / end of file / abort.
    Stop = 2,
    /// `FMV_ID_BLT` (unused).
    Pause = 3,
    /// `FMV_LOOPED`: just restarted a looping video.
    Loop = 5,
}

/// `MAX_VIDEO_HANDLES`.
pub const MAX_VIDEO_HANDLES: usize = 16;

/// `MAXSIZE`: the largest quad that gets a slot in the quad lists.
const MAXSIZE: i64 = 8;
/// `MINSIZE`.
const MINSIZE: i64 = 4;

const DEFAULT_CIN_WIDTH: i32 = 512;
const DEFAULT_CIN_HEIGHT: i32 = 512;

// RoQ chunk ids
const ROQ_FILE: u32 = 0x1084;
const ROQ_QUAD_INFO: u32 = 0x1001;
const ROQ_CODEBOOK: u32 = 0x1002;
const ROQ_QUAD_VQ: u32 = 0x1011;
const ROQ_QUAD_JPEG: u32 = 0x1012;
const ROQ_QUAD_HANG: u32 = 0x1013;
const ROQ_PACKET: u32 = 0x1030;
const ZA_SOUND_MONO: u32 = 0x1020;
const ZA_SOUND_STEREO: u32 = 0x1021;

/// Bytes per pixel of the decoded frames (`samplesPerPixel`).
const SAMPLES_PER_PIXEL: i64 = 4;
/// `cin.linbuf`: two frame buffers of up to 512x512 RGBA.
const LINBUF_LEN: usize = (DEFAULT_CIN_WIDTH * DEFAULT_CIN_HEIGHT * 4 * 2) as usize;
/// `cin.file`. The C buffer is 65536 bytes but reads up to 65536 + 8 (a
/// chunk and the next header); the extra room keeps that read in bounds.
const FILE_BUF_LEN: usize = 65536 + 16;
/// Entries per quad list (`cin.qStatus[n]`).
const MAX_QUADS: usize = 32768;

/// `UI_SET_ACTIVE_MENU` (`uiExport_t`).
const UI_SET_ACTIVE_MENU: i32 = 7;
/// `UIMENU_NONE`.
const UIMENU_NONE: i32 = 0;
/// `GLHW_RAGEPRO` (`glHardwareType_t`).
const GLHW_RAGEPRO: i32 = 3;
/// `SCREEN_WIDTH` / `SCREEN_HEIGHT`: the virtual 640x480 screen.
const SCREEN_WIDTH: i32 = 640;
const SCREEN_HEIGHT: i32 = 480;

/// `ROQ_GenYUVTables` and `RllSetupTable`: the colour conversion and sound
/// delta tables.
#[derive(Debug, Clone)]
struct Tables {
    yy: [i32; 256],
    ub: [i32; 256],
    ug: [i32; 256],
    vg: [i32; 256],
    vr: [i32; 256],
    /// `cin.sqrTable`: the DPCM deltas.
    sqr: [i16; 256],
}

impl Tables {
    /// `ROQ_GenYUVTables` and `RllSetupTable`. The float math is done in
    /// single precision without fused multiply-adds, as the C code on x86.
    fn new() -> Self {
        let t_ub = (1.772_00f32 / 2.0) * 64.0 + 0.5;
        let t_vr = (1.402_00f32 / 2.0) * 64.0 + 0.5;
        let t_ug = (0.344_14f32 / 2.0) * 64.0 + 0.5;
        let t_vg = (0.714_14f32 / 2.0) * 64.0 + 0.5;
        let mut t = Tables { yy: [0; 256], ub: [0; 256], ug: [0; 256], vg: [0; 256], vr: [0; 256], sqr: [0; 256] };
        for i in 0..256i32 {
            let x = (2 * i - 255) as f32;
            let u = i as usize;
            t.ub[u] = (t_ub * x + 32.0) as i32;
            t.vr[u] = (t_vr * x + 32.0) as i32;
            t.ug[u] = (-t_ug * x) as i32;
            t.vg[u] = (-t_vg * x + 32.0) as i32;
            t.yy[u] = (i << 6) | (i >> 2);
        }
        for z in 0..128usize {
            t.sqr[z] = (z * z) as i16;
            t.sqr[z + 128] = -t.sqr[z];
        }
        t
    }

    /// `yuv_to_rgb24`: one RGBA pixel (alpha 255), in memory order.
    fn yuv_to_rgb24(&self, y: usize, u: usize, v: usize) -> [u8; 4] {
        let yy = self.yy[y];
        let r = (yy + self.vr[v]) >> 6;
        let g = (yy + self.ug[u] + self.vg[v]) >> 6;
        let b = (yy + self.ub[u]) >> 6;
        [r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8, 255]
    }
}

/// `RllDecodeMonoToMono`: `from` decoded to one 16-bit sample per byte.
pub fn rll_decode_mono_to_mono(sqr: &[i16; 256], from: &[u8], signed_output: bool, flag: u16) -> Vec<i16> {
    let mut prev = if signed_output { i32::from(flag) - 0x8000 } else { i32::from(flag) };
    from.iter()
        .map(|&b| {
            let s = (prev + i32::from(sqr[usize::from(b)])) as i16;
            prev = i32::from(s);
            s
        })
        .collect()
}

/// `RllDecodeMonoToStereo`: `from` decoded and duplicated to both channels
/// (`2 * from.len()` samples).
pub fn rll_decode_mono_to_stereo(sqr: &[i16; 256], from: &[u8], signed_output: bool, flag: u16) -> Vec<i16> {
    let mut prev = if signed_output { i32::from(flag) - 0x8000 } else { i32::from(flag) };
    let mut out = Vec::with_capacity(from.len() * 2);
    for &b in from {
        let s = (prev + i32::from(sqr[usize::from(b)])) as i16;
        prev = i32::from(s);
        out.extend_from_slice(&[s, s]);
    }
    out
}

/// The starting values of the two channels of a stereo chunk.
fn stereo_prev(signed_output: bool, flag: u16) -> (i32, i32) {
    let l = i32::from(flag & 0xff00);
    let r = i32::from(flag & 0x00ff) << 8;
    if signed_output {
        (l - 0x8000, r - 0x8000)
    } else {
        (l, r)
    }
}

/// `RllDecodeStereoToStereo`: interleaved left/right bytes decoded to
/// interleaved samples. The C function returns `size >> 1`, the number of
/// sample pairs; an odd trailing byte pairs with a 0 (C reads past it).
pub fn rll_decode_stereo_to_stereo(sqr: &[i16; 256], from: &[u8], signed_output: bool, flag: u16) -> Vec<i16> {
    let (mut prev_l, mut prev_r) = stereo_prev(signed_output, flag);
    let mut out = Vec::with_capacity(from.len() + 1);
    for pair in from.chunks(2) {
        let l = pair[0];
        let r = pair.get(1).copied().unwrap_or(0);
        prev_l = i32::from((prev_l + i32::from(sqr[usize::from(l)])) as i16);
        prev_r = i32::from((prev_r + i32::from(sqr[usize::from(r)])) as i16);
        out.extend_from_slice(&[prev_l as i16, prev_r as i16]);
    }
    out
}

/// `RllDecodeStereoToMono`: interleaved left/right bytes (`2 * size` of
/// them) mixed down to `size` samples.
pub fn rll_decode_stereo_to_mono(sqr: &[i16; 256], from: &[u8], signed_output: bool, flag: u16) -> Vec<i16> {
    let (mut prev_l, mut prev_r) = stereo_prev(signed_output, flag);
    from.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            prev_l += i32::from(sqr[usize::from(pair[0])]);
            prev_r += i32::from(sqr[usize::from(pair[1])]);
            ((prev_l + prev_r) / 2) as i16
        })
        .collect()
}

/// The DPCM delta table (`cin.sqrTable` after `RllSetupTable`).
pub fn sqr_table() -> [i16; 256] {
    Tables::new().sqr
}

/// `cin_cache`: one video.
#[derive(Debug, Clone)]
struct CinCache {
    /// `fileName`; empty when the slot is free.
    file_name: String,
    cin_width: i32,
    cin_height: i32,
    xpos: i32,
    ypos: i32,
    width: i32,
    height: i32,
    looping: bool,
    hold_at_end: bool,
    dirty: bool,
    alter_game_state: bool,
    silent: bool,
    shader: bool,
    /// The whole file (`iFile`); empty when closed.
    data: Vec<u8>,
    /// Stream position in `data`.
    file_pos: usize,
    status: CinStatus,
    start_time: i32,
    last_time: i32,
    tfps: i64,
    roq_played: i64,
    roq_size: i64,
    roq_frame_size: u32,
    num_quads: i64,
    samples_per_line: i64,
    roq_id: u32,
    screen_delta: i64,
    xsize: u32,
    ysize: u32,
    maxsize: u32,
    minsize: u32,
    /// `inMemory`: chunks left in the current `ROQ_PACKET`.
    in_memory: i64,
    normal_buffer0: i64,
    roq_flags: i64,
    roq_f0: i64,
    roq_f1: i64,
    /// Offsets between the two frame buffers.
    t: [i64; 2],
    roq_fps: i64,
    playonwalls: i32,
    /// `buf`: offset in `linbuf` of the last decoded frame, `None` before
    /// the first one.
    buf: Option<usize>,
    draw_x: i32,
    draw_y: i32,
}

impl Default for CinCache {
    fn default() -> Self {
        CinCache {
            file_name: String::new(),
            cin_width: 0,
            cin_height: 0,
            xpos: 0,
            ypos: 0,
            width: 0,
            height: 0,
            looping: false,
            hold_at_end: false,
            dirty: false,
            alter_game_state: false,
            silent: false,
            shader: false,
            data: Vec::new(),
            file_pos: 0,
            status: CinStatus::Idle,
            start_time: 0,
            last_time: 0,
            tfps: 0,
            roq_played: 0,
            roq_size: 0,
            roq_frame_size: 0,
            num_quads: 0,
            samples_per_line: 0,
            roq_id: 0,
            screen_delta: 0,
            xsize: 0,
            ysize: 0,
            maxsize: 0,
            minsize: 0,
            in_memory: 0,
            normal_buffer0: 0,
            roq_flags: 0,
            roq_f0: 0,
            roq_f1: 0,
            t: [0; 2],
            roq_fps: 0,
            playonwalls: 0,
            buf: None,
            draw_x: 0,
            draw_y: 0,
        }
    }
}

/// `cinematics_t`: the decoder state shared by all videos.
struct Decoder {
    /// Two frame buffers, RGBA.
    linbuf: Vec<u8>,
    /// The read buffer: the current chunk and the next chunk header.
    file: Vec<u8>,
    /// Motion compensation offsets, indexed by the motion byte.
    mcomp: [i64; 256],
    /// `qStatus`: the offsets in `linbuf` of the 8x8 and 4x4 quads, in
    /// decoding order, for each frame buffer.
    qstatus: [Vec<usize>; 2],
    old_x_off: i64,
    old_y_off: i64,
    old_ysize: i64,
    old_xsize: i64,
    /// `cin.currentHandle`: the video that owns the decoder.
    current_handle: i32,
}

impl Decoder {
    fn new() -> Self {
        Decoder {
            linbuf: Vec::new(),
            file: vec![0; FILE_BUF_LEN],
            mcomp: [0; 256],
            qstatus: [Vec::new(), Vec::new()],
            old_x_off: 0,
            old_y_off: 0,
            old_ysize: 0,
            old_xsize: 0,
            current_handle: 0,
        }
    }

    /// `Com_Memset( &cin, 0, sizeof(cinematics_t) )`.
    fn clear(&mut self) {
        self.linbuf.clear();
        self.linbuf.resize(LINBUF_LEN, 0);
        self.file.fill(0);
        self.mcomp = [0; 256];
        self.qstatus[0].clear();
        self.qstatus[1].clear();
        self.old_x_off = 0;
        self.old_y_off = 0;
        self.old_ysize = 0;
        self.old_xsize = 0;
        self.current_handle = 0;
    }

    /// A byte of the read buffer, 0 past its end.
    fn byte(&self, i: usize) -> u8 {
        self.file.get(i).copied().unwrap_or(0)
    }
}

/// State of this module (C globals of `cl_cin.c`).
pub struct Cinematics {
    /// `cinTable`.
    table: Vec<CinCache>,
    /// `cin`.
    dec: Decoder,
    /// `ROQ_*_tab` and `cin.sqrTable`.
    tables: Tables,
    /// `vq2`: 256 2x2 cells, RGBA.
    vq2: Vec<u8>,
    /// `vq4`: 256 4x4 cells built from the 2x2 ones.
    vq4: Vec<u8>,
    /// `vq8`: 256 8x8 cells (the 4x4 ones doubled).
    vq8: Vec<u8>,
    /// `currentHandle`.
    current_handle: i32,
    /// `CL_handle`: the full screen cinematic.
    cl_handle: i32,
    /// Test clock replacing `CL_ScaledMilliseconds`.
    #[cfg(test)]
    clock: Option<i32>,
    /// Added to the test clock at each `cin_run_cinematic`.
    #[cfg(test)]
    clock_step: i32,
}

impl Default for Cinematics {
    fn default() -> Self {
        Cinematics {
            table: vec![CinCache::default(); MAX_VIDEO_HANDLES],
            dec: Decoder::new(),
            tables: Tables::new(),
            vq2: vec![0; 256 * 4 * 4],
            vq4: vec![0; 256 * 16 * 4],
            vq8: vec![0; 256 * 64 * 4],
            current_handle: -1,
            cl_handle: -1,
            #[cfg(test)]
            clock: None,
            #[cfg(test)]
            clock_step: 0,
        }
    }
}

impl Cinematics {
    /// The test clock, if set.
    fn fake_clock(&self) -> Option<i32> {
        #[cfg(test)]
        return self.clock;
        #[cfg(not(test))]
        None
    }
}

impl std::fmt::Debug for Cinematics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.table.iter().map(|c| c.file_name.as_str()).collect();
        f.debug_struct("Cinematics")
            .field("videos", &names)
            .field("current_handle", &self.current_handle)
            .field("cl_handle", &self.cl_handle)
            .finish_non_exhaustive()
    }
}

/// What the decoder needs from the rest of the client.
struct Env<'a> {
    /// `CL_ScaledMilliseconds`.
    now: &'a dyn Fn() -> i32,
    glconfig: &'a GlConfig,
    snd: &'a mut dyn SoundSystem,
}

/// Copies `rows` rows of `width` bytes from `src[soff..]` (contiguous, a
/// codebook cell) to `dst[doff..]` (stride `dst_stride`), if all of it is in
/// bounds (`blit8_32` / `blit4_32` / `blit2_32`).
fn copy_rows(src: &[u8], soff: usize, dst: &mut [u8], doff: usize, dst_stride: usize, rows: usize, width: usize) {
    let last = rows - 1;
    if soff + rows * width > src.len() || doff + last * dst_stride + width > dst.len() {
        return;
    }
    for r in 0..rows {
        let s = soff + r * width;
        let d = doff + r * dst_stride;
        dst[d..d + width].copy_from_slice(&src[s..s + width]);
    }
}

/// `move8_32` / `move4_32`: motion compensation, copying a `size` x `size`
/// block from elsewhere in the frame buffers (C copies row by row).
fn move_block(linbuf: &mut [u8], src: i64, dst: usize, spl: usize, size: usize) {
    let width = size * 4;
    let last = (size - 1) * spl;
    let Ok(src) = usize::try_from(src) else { return };
    if src + last + width > linbuf.len() || dst + last + width > linbuf.len() {
        return;
    }
    for r in 0..size {
        linbuf.copy_within(src + r * spl..src + r * spl + width, dst + r * spl);
    }
}

impl Cinematics {
    fn cur(&mut self) -> &mut CinCache {
        &mut self.table[self.current_handle as usize]
    }

    /// `CIN_HandleForVideo`.
    fn handle_for_video(&self) -> Q3Result<i32> {
        self.table
            .iter()
            .position(|c| c.file_name.is_empty())
            .map(|i| i as i32)
            .ok_or_else(|| ComError::drop("CIN_HandleForVideo: none free"))
    }

    /// `Sys_StreamedRead` / `FS_Read` into `cin.file`: copies the next `n`
    /// bytes of the current video's file to the start of the read buffer.
    /// A short read leaves the rest of the buffer as it was.
    fn stream_read(&mut self, n: usize) {
        let c = &mut self.table[self.current_handle as usize];
        let n = n.min(c.data.len().saturating_sub(c.file_pos)).min(self.dec.file.len());
        self.dec.file[..n].copy_from_slice(&c.data[c.file_pos..c.file_pos + n]);
        c.file_pos += n;
    }

    /// `RoQ_init`: parses the file header and the first chunk header in the
    /// read buffer.
    fn roq_init(&mut self, env: &Env) {
        let f = |i| i64::from(self.dec.file[i]);
        let fps = f(6) + f(7) * 256;
        let roq_id = (f(8) + f(9) * 256) as u32;
        let frame_size = (f(10) + f(11) * 256 + f(12) * 65536) as u32;
        let flags = f(14) + f(15) * 256;
        let now = (env.now)();
        let c = self.cur();
        c.start_time = now;
        c.last_time = now;
        c.roq_played = 24;
        c.roq_fps = if fps == 0 { 30 } else { fps };
        c.num_quads = -1;
        c.roq_id = roq_id;
        c.roq_frame_size = frame_size;
        c.roq_flags = flags;
    }

    /// `RoQReset`: restarts the current video from the beginning. The file
    /// is in memory, so reopening it is rewinding.
    fn roq_reset(&mut self, env: &Env) {
        if self.current_handle < 0 {
            return;
        }
        self.cur().file_pos = 0;
        self.stream_read(16);
        self.roq_init(env);
        self.cur().status = CinStatus::Loop;
    }

    /// End of file reached in `RoQInterrupt`.
    fn roq_end(&mut self, env: &Env) {
        let c = self.cur();
        if !c.hold_at_end {
            if c.looping {
                self.roq_reset(env);
            } else {
                c.status = CinStatus::Stop;
            }
        } else {
            c.status = CinStatus::Idle;
        }
    }

    /// `RoQInterrupt`: reads and decodes the next chunk (or the chunks of
    /// the next packet).
    fn roq_interrupt(&mut self, env: &mut Env) {
        if self.current_handle < 0 {
            return;
        }
        let size = self.cur().roq_frame_size as usize + 8;
        self.stream_read(size);
        if self.cur().roq_played >= self.cur().roq_size {
            self.roq_end(env);
            return;
        }

        let mut framedata = 0usize;
        loop {
            // new frame is ready
            let roq_id = self.cur().roq_id;
            match roq_id {
                ROQ_QUAD_VQ => {
                    let list = (self.cur().num_quads & 1) as usize;
                    let c = self.cur();
                    c.normal_buffer0 = c.t[list];
                    let (f0, f1) = (c.roq_f0, c.roq_f1);
                    self.roq_prep_mcomp(f0, f1);
                    self.blit_vq_quad32fs(list, framedata);
                    let c = &mut self.table[self.current_handle as usize];
                    let delta = usize::try_from(c.screen_delta).unwrap_or(0);
                    c.buf = Some(if list == 1 { delta } else { 0 });
                    if c.num_quads == 0 {
                        // first frame: both buffers start the same
                        let n = (c.samples_per_line * i64::from(c.ysize)) as usize;
                        if delta + n <= self.dec.linbuf.len() && n <= delta {
                            self.dec.linbuf.copy_within(0..n, delta);
                        }
                    }
                    c.num_quads += 1;
                    c.dirty = true;
                }
                ROQ_CODEBOOK => {
                    let flags = self.cur().roq_flags as u16;
                    self.decode_code_book(framedata, flags);
                }
                ZA_SOUND_MONO => {
                    if !self.cur().silent {
                        let (n, flags) = (self.cur().roq_frame_size as usize, self.cur().roq_flags as u16);
                        let from = self.chunk_bytes(framedata, n);
                        let samples = rll_decode_mono_to_stereo(&self.tables.sqr, &from, false, flags);
                        // played as mono: only the first half of the
                        // duplicated buffer is used, as in C
                        let bytes = samples_to_bytes(&samples[..n]);
                        env.snd.raw_samples(n as i32, 22050, 2, 1, &bytes, 1.0);
                    }
                }
                ZA_SOUND_STEREO => {
                    if !self.cur().silent {
                        if self.cur().num_quads == -1 {
                            env.snd.update();
                            // s_rawend = s_soundtime
                            env.snd.reset_raw_end();
                        }
                        let (n, flags) = (self.cur().roq_frame_size as usize, self.cur().roq_flags as u16);
                        let from = self.chunk_bytes(framedata, n);
                        let samples = rll_decode_stereo_to_stereo(&self.tables.sqr, &from, false, flags);
                        let pairs = n >> 1;
                        let bytes = samples_to_bytes(&samples[..pairs * 2]);
                        env.snd.raw_samples(pairs as i32, 22050, 2, 2, &bytes, 1.0);
                    }
                }
                ROQ_QUAD_INFO => {
                    if self.cur().num_quads == -1 {
                        if !self.read_quad_info(framedata, env.glconfig) {
                            self.cur().status = CinStatus::Stop;
                            return;
                        }
                        self.setup_quad(0, 0);
                        let now = (env.now)();
                        let c = self.cur();
                        c.start_time = now;
                        c.last_time = now;
                    }
                    let c = self.cur();
                    if c.num_quads != 1 {
                        c.num_quads = 0;
                    }
                }
                ROQ_PACKET => {
                    let c = self.cur();
                    c.in_memory = c.roq_flags;
                    c.roq_frame_size = 0; // for header
                }
                ROQ_QUAD_HANG => self.cur().roq_frame_size = 0,
                ROQ_QUAD_JPEG => {}
                _ => self.cur().status = CinStatus::Stop,
            }

            // read in next frame data
            if self.cur().roq_played >= self.cur().roq_size {
                self.roq_end(env);
                return;
            }

            framedata += self.cur().roq_frame_size as usize;
            if framedata + 8 > self.dec.file.len() {
                // ioq3-style hardening: a packet running past the read buffer
                com_dprintf!("RoQ chunk past the read buffer\n");
                self.cur().status = CinStatus::Stop;
                return;
            }
            let h: [u8; 8] = self.dec.file[framedata..framedata + 8].try_into().unwrap_or([0; 8]);
            let c = self.cur();
            c.roq_id = u32::from(h[0]) + u32::from(h[1]) * 256;
            c.roq_frame_size = u32::from(h[2]) + u32::from(h[3]) * 256 + u32::from(h[4]) * 65536;
            c.roq_flags = i64::from(h[6]) + i64::from(h[7]) * 256;
            c.roq_f0 = i64::from(h[7] as i8);
            c.roq_f1 = i64::from(h[6] as i8);

            if c.roq_frame_size > 65536 || c.roq_id == ROQ_FILE {
                com_dprintf!("roq_size>65536||roq_id==0x1084\n");
                c.status = CinStatus::Stop;
                if c.looping {
                    self.roq_reset(env);
                }
                return;
            }
            if c.in_memory != 0 && c.status != CinStatus::Stop {
                c.in_memory -= 1;
                framedata += 8;
                continue;
            }
            // one more frame hits the dust
            c.roq_played += i64::from(c.roq_frame_size) + 8;
            return;
        }
    }

    /// The `n` bytes of a chunk starting at `framedata` in the read buffer
    /// (0 past its end).
    fn chunk_bytes(&self, framedata: usize, n: usize) -> Vec<u8> {
        (framedata..framedata + n).map(|i| self.dec.byte(i)).collect()
    }

    /// `readQuadInfo`. Returns false (and the video stops) for a frame
    /// size the frame buffers can't hold, where C would overrun them.
    fn read_quad_info(&mut self, q: usize, glconfig: &GlConfig) -> bool {
        if self.current_handle < 0 {
            return false;
        }
        let w = |i: usize| u32::from(self.dec.byte(q + i));
        let (xsize, ysize, maxsize, minsize) = (w(0) + w(1) * 256, w(2) + w(3) * 256, w(4) + w(5) * 256, w(6) + w(7) * 256);
        if u64::from(xsize) * u64::from(ysize) * SAMPLES_PER_PIXEL as u64 * 2 > LINBUF_LEN as u64 {
            com_printf!("RoQ frame size {}x{} too large\n", xsize, ysize);
            return false;
        }
        let c = self.cur();
        c.xsize = xsize;
        c.ysize = ysize;
        c.maxsize = maxsize;
        c.minsize = minsize;
        c.cin_height = ysize as i32;
        c.cin_width = xsize as i32;
        c.samples_per_line = i64::from(c.cin_width) * SAMPLES_PER_PIXEL;
        c.screen_delta = i64::from(c.cin_height) * c.samples_per_line;
        // offsets between the two frame buffers
        c.t = [c.screen_delta, -c.screen_delta];
        c.draw_x = c.cin_width;
        c.draw_y = c.cin_height;

        // rage pro is very slow at 512 wide textures, voodoo can't do it at all
        if glconfig.hardware_type == GLHW_RAGEPRO || glconfig.max_texture_size <= 256 {
            c.draw_x = c.draw_x.min(256);
            c.draw_y = c.draw_y.min(256);
            if c.cin_width != 256 || c.cin_height != 256 {
                com_printf!("HACK: approxmimating cinematic for Rage Pro or Voodoo\n");
            }
        }
        true
    }

    /// `setupQuad`: builds the quad lists of both frame buffers.
    fn setup_quad(&mut self, x_off: i64, y_off: i64) {
        let c = &self.table[self.current_handle as usize];
        let (xsize, ysize) = (i64::from(c.xsize), i64::from(c.ysize));
        let d = &mut self.dec;
        if x_off == d.old_x_off && y_off == d.old_y_off && ysize == d.old_ysize && xsize == d.old_xsize {
            return;
        }
        d.old_x_off = x_off;
        d.old_y_off = y_off;
        d.old_ysize = ysize;
        d.old_xsize = xsize;

        d.qstatus[0].clear();
        d.qstatus[1].clear();
        for y in (0..ysize).step_by(16) {
            for x in (0..xsize).step_by(16) {
                self.recurse_quad(x, y, 16, x_off, y_off);
            }
        }
        // C ends the lists with NULLs; ours end at their length
    }

    /// `recurseQuad`: adds the quads of a 16x16 block, 8x8 ones each
    /// followed by their four 4x4 ones.
    fn recurse_quad(&mut self, start_x: i64, start_y: i64, quad_size: i64, x_off: i64, y_off: i64) {
        let c = &self.table[self.current_handle as usize];
        let offset = c.screen_delta;
        let bigx = i64::from(c.xsize).min(i64::from(c.cin_width));
        let bigy = i64::from(c.ysize).min(i64::from(c.cin_height));

        if start_x >= 0 && start_x + quad_size <= bigx && start_y + quad_size <= bigy && start_y >= 0 && quad_size <= MAXSIZE {
            let scroff = (start_y + ((i64::from(c.cin_height) - bigy) >> 1) + y_off) * c.samples_per_line
                + (start_x + x_off) * SAMPLES_PER_PIXEL;
            if self.dec.qstatus[0].len() < MAX_QUADS {
                self.dec.qstatus[0].push(scroff as usize);
                self.dec.qstatus[1].push((scroff + offset) as usize);
            }
        }

        if quad_size != MINSIZE {
            let q = quad_size >> 1;
            self.recurse_quad(start_x, start_y, q, x_off, y_off);
            self.recurse_quad(start_x + q, start_y, q, x_off, y_off);
            self.recurse_quad(start_x, start_y + q, q, x_off, y_off);
            self.recurse_quad(start_x + q, start_y + q, q, x_off, y_off);
        }
    }

    /// `RoQPrepMcomp`: the motion compensation offsets for this frame.
    fn roq_prep_mcomp(&mut self, xoff: i64, yoff: i64) {
        let c = &self.table[self.current_handle as usize];
        let (mut i, mut j) = (c.samples_per_line, SAMPLES_PER_PIXEL);
        if c.xsize == c.ysize.wrapping_mul(4) {
            // (and not half size, which Q3 never uses)
            j += j;
            i += i;
        }
        for y in 0..16i64 {
            let temp2 = (y + yoff - 8) * i;
            for x in 0..16i64 {
                let temp = (x + xoff - 8) * j;
                self.dec.mcomp[(x * 16 + y) as usize] = c.normal_buffer0 - (temp2 + temp);
            }
        }
    }

    /// `blitVQQuad32fs`: decodes a frame into the frame buffer of quad list
    /// `list` from the chunk at `framedata`.
    fn blit_vq_quad32fs(&mut self, list: usize, framedata: usize) {
        let spl = self.table[self.current_handle as usize].samples_per_line as usize;
        let Decoder { linbuf, file, mcomp, qstatus, .. } = &mut self.dec;
        let status = &qstatus[list];
        let (vq2, vq4, vq8) = (&self.vq2, &self.vq4, &self.vq8);

        let mut pos = framedata;
        let mut next = || {
            let b = file.get(pos).copied().unwrap_or(0);
            pos += 1;
            b
        };
        let mut newd = 0u32;
        let mut celdata = 0u16;
        let mut index = 0usize;

        // the next two-bit code
        let mut code = |next: &mut dyn FnMut() -> u8| {
            if newd == 0 {
                newd = 7;
                let lo = u16::from(next());
                celdata = lo + u16::from(next()) * 256;
            } else {
                newd -= 1;
            }
            let code = celdata & 0xc000;
            celdata <<= 2;
            code
        };

        while index < status.len() {
            let dst = status[index];
            match code(&mut next) {
                0x8000 => {
                    // vq code
                    let cell = usize::from(next()) * 256;
                    copy_rows(vq8, cell, linbuf, dst, spl, 8, 32);
                    index += 5;
                }
                0xc000 => {
                    // drop: skip 8x8, do the 4x4 ones
                    index += 1;
                    for _ in 0..4 {
                        let dst = status.get(index).copied();
                        match code(&mut next) {
                            0x8000 => {
                                // 4x4 vq code
                                let cell = usize::from(next()) * 64;
                                if let Some(dst) = dst {
                                    copy_rows(vq4, cell, linbuf, dst, spl, 4, 16);
                                }
                            }
                            0xc000 => {
                                // 2x2 vq codes
                                for off in [0, 8, spl * 2, spl * 2 + 8] {
                                    let cell = usize::from(next()) * 16;
                                    if let Some(dst) = dst {
                                        copy_rows(vq2, cell, linbuf, dst + off, spl, 2, 8);
                                    }
                                }
                            }
                            0x4000 => {
                                // motion compensation
                                let m = mcomp[usize::from(next())];
                                if let Some(dst) = dst {
                                    move_block(linbuf, dst as i64 + m, dst, spl, 4);
                                }
                            }
                            _ => {}
                        }
                        index += 1;
                    }
                }
                0x4000 => {
                    // motion compensation
                    let m = mcomp[usize::from(next())];
                    move_block(linbuf, dst as i64 + m, dst, spl, 8);
                    index += 5;
                }
                _ => index += 5,
            }
        }
    }

    /// `decodeCodeBook`: the 2x2 cells, and the 4x4 / 8x8 ones built from
    /// them (normal size, 32-bit path).
    fn decode_code_book(&mut self, input: usize, roq_flags: u16) {
        let (two, four) = if roq_flags == 0 {
            (256, 256)
        } else {
            let two = usize::from(roq_flags >> 8);
            (if two == 0 { 256 } else { two }, usize::from(roq_flags & 0xff))
        };
        let four = four * 2;

        let mut pos = input;
        let file = &self.dec.file;
        let mut next = || {
            let b = usize::from(file.get(pos).copied().unwrap_or(0));
            pos += 1;
            b
        };

        for i in 0..two {
            let (y0, y1, y2, y3) = (next(), next(), next(), next());
            let (cr, cb) = (next(), next());
            for (k, y) in [y0, y1, y2, y3].into_iter().enumerate() {
                let o = (i * 4 + k) * 4;
                self.vq2[o..o + 4].copy_from_slice(&self.tables.yuv_to_rgb24(y, cr, cb));
            }
        }

        // VQ2TO4: each pass takes a row of two 2x2 cells a and b; c gets a
        // row of the 4x4 cell, d two rows of the doubled 8x8 cell
        let px = |v: &[u8], p: usize| -> [u8; 4] { v[p * 4..p * 4 + 4].try_into().unwrap() };
        let (mut c, mut d) = (0usize, 0usize);
        for _ in 0..four {
            let mut a = next() * 4;
            let mut b = next() * 4;
            for _ in 0..2 {
                let row = [px(&self.vq2, a), px(&self.vq2, a + 1), px(&self.vq2, b), px(&self.vq2, b + 1)];
                for p in row {
                    if c * 4 + 4 <= self.vq4.len() {
                        self.vq4[c * 4..c * 4 + 4].copy_from_slice(&p);
                    }
                    c += 1;
                }
                for _ in 0..2 {
                    for p in row {
                        for _ in 0..2 {
                            if d * 4 + 4 <= self.vq8.len() {
                                self.vq8[d * 4..d * 4 + 4].copy_from_slice(&p);
                            }
                            d += 1;
                        }
                    }
                }
                a += 2;
                b += 2;
            }
        }
    }

    /// `CIN_ResampleCinematic` (ioq3, split out of `CIN_DrawCinematic`):
    /// the current frame of `handle` scaled to 256x256.
    fn resample(&self, handle: usize) -> Vec<u8> {
        let c = &self.table[handle];
        let src = c.buf.and_then(|b| self.dec.linbuf.get(b..)).unwrap_or(&[]);
        let at = |i: usize| u32::from(src.get(i).copied().unwrap_or(0));
        let mut out = Vec::with_capacity(256 * 256 * 4);

        let xm = c.cin_width / 256;
        let ym = c.cin_height / 256;
        let ll = if c.cin_width == 512 { 9 } else { 8 };
        if xm == 2 && ym == 2 {
            for iy in 0..256usize {
                let iiy = iy << 12;
                for ix in (0..2048).step_by(8) {
                    for ic in ix..ix + 4 {
                        let s = at(iiy + ic) + at(iiy + 4 + ic) + at(iiy + 2048 + ic) + at(iiy + 2048 + 4 + ic);
                        out.push((s >> 2) as u8);
                    }
                }
            }
        } else if xm == 2 && ym == 1 {
            for iy in 0..256usize {
                let iiy = iy << 11;
                for ix in (0..2048).step_by(8) {
                    for ic in ix..ix + 4 {
                        out.push(((at(iiy + ic) + at(iiy + 4 + ic)) >> 1) as u8);
                    }
                }
            }
        } else {
            let (xm, ym) = (xm.max(0) as usize, ym.max(0) as usize);
            for iy in 0..256usize {
                for ix in 0..256usize {
                    let p = (((iy * ym) << ll) + ix * xm) * 4;
                    for k in 0..4 {
                        out.push(at(p + k) as u8);
                    }
                }
            }
        }
        out
    }

    /// The current frame of `handle`: `cols * rows` pixels from its buffer.
    fn frame(&self, handle: usize, cols: i32, rows: i32) -> &[u8] {
        let Some(b) = self.table[handle].buf else { return &[] };
        let n = (cols.max(0) as usize) * (rows.max(0) as usize) * 4;
        let end = (b + n).min(self.dec.linbuf.len());
        self.dec.linbuf.get(b..end).unwrap_or(&[])
    }
}

/// 16-bit samples as the bytes `S_RawSamples` reads (native order, like
/// the C `short` buffer).
fn samples_to_bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_ne_bytes()).collect()
}

/// `CL_ScaledMilliseconds`, or the test clock.
fn scaled_clock(com: &q3_common::common::Common, fake: Option<i32>) -> impl Fn() -> i32 + use<'_> {
    let scale = com.cvars.find("timescale").map_or(1.0, |c| c.value());
    move || fake.unwrap_or_else(|| (com.milliseconds() as f32 * scale) as i32)
}

/// Whether `handle` names a video slot.
fn valid(handle: i32) -> bool {
    (0..MAX_VIDEO_HANDLES as i32).contains(&handle)
}

impl ClCtx<'_> {
    /// `CL_ScaledMilliseconds`. The C `CIN_*` code multiplies by
    /// `com_timescale` a second time; ioq3 fix: scaled once.
    fn cin_clock(&self) -> impl Fn() -> i32 + use<'_> {
        scaled_clock(self.com, self.cl.cin.fake_clock())
    }

    /// Runs `f` on the cinematics with the decoder's environment.
    fn with_cin_env<R>(&mut self, f: impl FnOnce(&mut Cinematics, &mut Env) -> R) -> R {
        let now = scaled_clock(self.com, self.cl.cin.fake_clock());
        let cl = &mut *self.cl;
        let mut env = Env { now: &now, glconfig: &cl.cls.glconfig, snd: &mut *cl.snd };
        f(&mut cl.cin, &mut env)
    }

    /// `RoQShutdown`: closes the current video; a system cinematic
    /// returns to the disconnected state and runs `nextmap`.
    fn roq_shutdown(&mut self) {
        let h = self.cl.cin.current_handle;
        if !valid(h) {
            return;
        }
        let c = &mut self.cl.cin.table[h as usize];
        if c.buf.is_none() || c.status == CinStatus::Idle {
            return;
        }
        com_dprintf!("finished cinematic\n");
        c.status = CinStatus::Idle;
        c.data = Vec::new();
        c.file_pos = 0;

        if c.alter_game_state {
            self.cl.cls.state = ConnState::Disconnected;
            // we can't just do a vstr nextmap, because if we are aborting
            // the intro cinematic with a devmap command, nextmap would be
            // valid by the time it was referenced
            let s = self.com.cvars.variable_string("nextmap");
            if !s.is_empty() {
                self.com.cbuf.add_text(&format!("{s}\n"));
                self.com.cvars.set("nextmap", "");
            }
            self.cl.cin.cl_handle = -1;
        }
        self.cl.cin.table[h as usize].file_name.clear();
        self.cl.cin.current_handle = -1;
    }

    /// `CIN_PlayCinematic`: a handle, or -1.
    pub fn cin_play_cinematic(&mut self, name: &str, x: i32, y: i32, w: i32, h: i32, system_bits: i32) -> Q3Result<i32> {
        let arg = name;
        let name = if !arg.contains('/') && !arg.contains('\\') { format!("video/{arg}") } else { arg.to_owned() };

        if system_bits & CIN_SYSTEM == 0
            && let Some(i) = self.cl.cin.table.iter().position(|c| c.file_name == name)
        {
            return Ok(i as i32);
        }

        com_dprintf!("CIN_PlayCinematic( {} )\n", arg);

        let cin = &mut self.cl.cin;
        cin.dec.clear();
        let handle = cin.handle_for_video()?;
        cin.current_handle = handle;
        cin.dec.current_handle = handle;
        // the slot starts fresh (C keeps stale fields of the last video
        // played in it, e.g. its frame pointer)
        let slot = &mut cin.table[handle as usize];
        *slot = CinCache { file_name: name.clone(), ..CinCache::default() };

        let data = self.com.fs.read_file(&name).unwrap_or_default();
        if data.is_empty() {
            com_dprintf!("play({}), ROQSize<=0\n", arg);
            self.cl.cin.table[handle as usize].file_name.clear();
            return Ok(-1);
        }
        let slot = &mut self.cl.cin.table[handle as usize];
        slot.roq_size = data.len() as i64;
        slot.data = data;

        self.cin_set_extents(handle, x, y, w, h);
        self.cin_set_looping(handle, system_bits & CIN_LOOP != 0);

        let in_game_video = self.com.cvars.variable_integer("r_inGameVideo");
        let c = &mut self.cl.cin.table[handle as usize];
        c.cin_height = DEFAULT_CIN_HEIGHT;
        c.cin_width = DEFAULT_CIN_WIDTH;
        c.hold_at_end = system_bits & CIN_HOLD != 0;
        c.alter_game_state = system_bits & CIN_SYSTEM != 0;
        c.playonwalls = 1;
        c.silent = system_bits & CIN_SILENT != 0;
        c.shader = system_bits & CIN_SHADER != 0;

        if c.alter_game_state {
            // close the menu
            if self.cl.uivm.is_some() {
                self.call_ui(&[UI_SET_ACTIVE_MENU, UIMENU_NONE])?;
            }
        } else {
            c.playonwalls = in_game_video;
        }

        // initRoQ: the tables are built once in Cinematics::default
        self.cl.cin.stream_read(16);
        let file = &self.cl.cin.dec.file;
        let roq_id = u32::from(file[0]) + u32::from(file[1]) * 256;
        if roq_id == ROQ_FILE {
            self.with_cin_env(|cin, env| cin.roq_init(env));
            let c = &mut self.cl.cin.table[handle as usize];
            c.status = CinStatus::Play;
            com_dprintf!("trFMV::play(), playing {}\n", arg);
            if c.alter_game_state {
                self.cl.cls.state = ConnState::Cinematic;
            }
            self.con_close();
            // s_rawend = s_soundtime (ioq3 fix: only when not silent)
            if !self.cl.cin.table[handle as usize].silent {
                self.cl.snd.reset_raw_end();
            }
            return Ok(handle);
        }
        com_dprintf!("trFMV::play(), invalid RoQ ID\n");

        self.roq_shutdown();
        // RoQShutdown does nothing before the first frame: free the slot
        // (C leaks it)
        let c = &mut self.cl.cin.table[handle as usize];
        c.file_name.clear();
        c.data = Vec::new();
        self.cl.cin.current_handle = -1;
        Ok(-1)
    }

    /// `CIN_StopCinematic`.
    pub fn cin_stop_cinematic(&mut self, handle: i32) -> CinStatus {
        if !valid(handle) || self.cl.cin.table[handle as usize].status == CinStatus::Stop {
            return CinStatus::Stop;
        }
        self.cl.cin.current_handle = handle;
        let c = &mut self.cl.cin.table[handle as usize];
        com_dprintf!("trFMV::stop(), closing {}\n", c.file_name);

        if c.buf.is_none() {
            return CinStatus::Stop;
        }
        if c.alter_game_state && self.cl.cls.state != ConnState::Cinematic {
            return c.status;
        }
        c.status = CinStatus::Stop;
        self.roq_shutdown();
        CinStatus::Stop
    }

    /// `CIN_RunCinematic`: fetches and decompresses the pending frames.
    pub fn cin_run_cinematic(&mut self, handle: i32) -> Q3Result<CinStatus> {
        if !valid(handle) || self.cl.cin.table[handle as usize].status == CinStatus::Stop {
            return Ok(CinStatus::Stop);
        }
        let hu = handle as usize;

        if self.cl.cin.dec.current_handle != handle {
            // another video used the decoder: start over
            self.cl.cin.current_handle = handle;
            self.cl.cin.dec.current_handle = handle;
            self.cl.cin.table[hu].status = CinStatus::Stop;
            self.with_cin_env(|cin, env| cin.roq_reset(env));
        }

        if self.cl.cin.table[hu].playonwalls < -1 {
            return Ok(self.cl.cin.table[hu].status);
        }

        self.cl.cin.current_handle = handle;

        let c = &self.cl.cin.table[hu];
        if c.alter_game_state && self.cl.cls.state != ConnState::Cinematic {
            return Ok(c.status);
        }
        if c.status == CinStatus::Idle {
            return Ok(c.status);
        }

        #[cfg(test)]
        if let Some(t) = self.cl.cin.clock.as_mut() {
            *t += self.cl.cin.clock_step;
        }
        let this_time = (self.cin_clock())();
        let status = self.with_cin_env(|cin, env| {
            let c = &mut cin.table[hu];
            if c.shader && this_time.wrapping_sub(c.last_time).unsigned_abs() > 100 {
                c.start_time = c.start_time.wrapping_add(this_time.wrapping_sub(c.last_time));
            }
            let tfps = |start: i32| i64::from((env.now)().wrapping_sub(start)) * 3 / 100;
            c.tfps = tfps(c.start_time);

            let mut start = c.start_time;
            while cin.table[hu].tfps != cin.table[hu].num_quads && cin.table[hu].status == CinStatus::Play {
                cin.roq_interrupt(env);
                let c = &mut cin.table[hu];
                if start != c.start_time {
                    c.tfps = tfps(c.start_time);
                    start = c.start_time;
                }
            }

            let c = &mut cin.table[hu];
            c.last_time = this_time;
            if c.status == CinStatus::Loop {
                c.status = CinStatus::Play;
            }
            if c.status == CinStatus::Stop && c.looping {
                cin.roq_reset(env);
            }
            cin.table[hu].status
        });

        if status == CinStatus::Stop && !self.cl.cin.table[hu].looping {
            self.roq_shutdown();
            // ioq3 fix: the slot is gone, don't read it again
            return Ok(CinStatus::Stop);
        }
        Ok(status)
    }

    /// `CIN_DrawCinematic`.
    pub fn cin_draw_cinematic(&mut self, handle: i32) -> Q3Result<()> {
        if !valid(handle) || self.cl.cin.table[handle as usize].status == CinStatus::Stop {
            return Ok(());
        }
        let hu = handle as usize;
        let c = &self.cl.cin.table[hu];
        if c.buf.is_none() {
            return Ok(());
        }
        let (x, y, w, h) = self.scr_adjust_from_640(c.xpos as f32, c.ypos as f32, c.width as f32, c.height as f32);
        let (x, y, w, h) = (x as i32, y as i32, w as i32, h as i32);

        let cin = &mut self.cl.cin;
        let c = &cin.table[hu];
        if c.dirty && (c.cin_width != c.draw_x || c.cin_height != c.draw_y) {
            let buf2 = cin.resample(hu);
            self.cl.re.draw_stretch_raw(self.com, x, y, w, h, 256, 256, &buf2, handle, true)?;
            cin.table[hu].dirty = false;
            return Ok(());
        }

        let (cols, rows, dirty) = (c.draw_x, c.draw_y, c.dirty);
        self.cl.re.draw_stretch_raw(self.com, x, y, w, h, cols, rows, cin.frame(hu, cols, rows), handle, dirty)?;
        cin.table[hu].dirty = false;
        Ok(())
    }

    /// `CIN_SetExtents`.
    pub fn cin_set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
        if !valid(handle) || self.cl.cin.table[handle as usize].status == CinStatus::Stop {
            return;
        }
        let c = &mut self.cl.cin.table[handle as usize];
        c.xpos = x;
        c.ypos = y;
        c.width = w;
        c.height = h;
        c.dirty = true;
    }

    /// `CIN_SetLooping`.
    pub fn cin_set_looping(&mut self, handle: i32, looping: bool) {
        if !valid(handle) || self.cl.cin.table[handle as usize].status == CinStatus::Stop {
            return;
        }
        self.cl.cin.table[handle as usize].looping = looping;
    }

    /// `CIN_UploadCinematic`: hands the current frame to the renderer for
    /// a shader. ioq3 fix: uploads the real frame size (resampled to
    /// 256x256 when the hardware needs it) instead of always claiming
    /// 256x256, and turns in-game video back on with `r_inGameVideo`.
    pub fn cin_upload_cinematic(&mut self, handle: i32) {
        if !valid(handle) {
            return;
        }
        let hu = handle as usize;
        let in_game_video = self.com.cvars.variable_integer("r_inGameVideo");
        let cin = &mut self.cl.cin;
        let c = &mut cin.table[hu];
        if c.buf.is_none() {
            return;
        }
        if c.playonwalls <= 0 && c.dirty {
            if c.playonwalls == 0 {
                c.playonwalls = -1;
            } else if c.playonwalls == -1 {
                c.playonwalls = -2;
            } else {
                c.dirty = false;
            }
        }

        let c = &cin.table[hu];
        if c.dirty && (c.cin_width != c.draw_x || c.cin_height != c.draw_y) {
            let buf2 = cin.resample(hu);
            self.cl.re.upload_cinematic(c.cin_width, c.cin_height, 256, 256, &buf2, handle, true);
        } else {
            let (w, h, cols, rows, dirty) = (c.cin_width, c.cin_height, c.draw_x, c.draw_y, c.dirty);
            self.cl.re.upload_cinematic(w, h, cols, rows, cin.frame(hu, cols, rows), handle, dirty);
        }

        let c = &mut cin.table[hu];
        c.dirty = false;
        if in_game_video == 0 && c.playonwalls == 1 {
            c.playonwalls -= 1;
        } else if in_game_video != 0 && c.playonwalls != 1 {
            c.playonwalls = 1;
        }
    }

    /// `CIN_CloseAllVideos`.
    pub fn cin_close_all_videos(&mut self) {
        for i in 0..MAX_VIDEO_HANDLES {
            if !self.cl.cin.table[i].file_name.is_empty() {
                self.cin_stop_cinematic(i as i32);
            }
        }
    }

    /// `SCR_DrawCinematic`.
    pub fn scr_draw_cinematic(&mut self) -> Q3Result<()> {
        let h = self.cl.cin.cl_handle;
        if valid(h) {
            self.cin_draw_cinematic(h)?;
        }
        Ok(())
    }

    /// `SCR_RunCinematic`.
    pub fn scr_run_cinematic(&mut self) -> Q3Result<()> {
        let h = self.cl.cin.cl_handle;
        if valid(h) {
            self.cin_run_cinematic(h)?;
        }
        Ok(())
    }

    /// `SCR_StopCinematic`.
    pub fn scr_stop_cinematic(&mut self) {
        let h = self.cl.cin.cl_handle;
        if valid(h) {
            self.cin_stop_cinematic(h);
            self.cl.snd.stop_all_sounds();
            self.cl.cin.cl_handle = -1;
        }
    }

    /// `CL_PlayCinematic_f`: `cinematic <name> [1: hold at end | 2: loop]`.
    pub fn play_cinematic_cmd(&mut self) -> Q3Result<()> {
        com_dprintf!("CL_PlayCinematic_f\n");
        if self.cl.cls.state == ConnState::Cinematic {
            self.scr_stop_cinematic();
        }

        let arg = self.com.args.argv(1).to_owned();
        let s = self.com.args.argv(2).to_owned();

        let mut bits = CIN_SYSTEM;
        if s.starts_with('1') || arg.eq_ignore_ascii_case("demoend.roq") || arg.eq_ignore_ascii_case("end.roq") {
            bits |= CIN_HOLD;
        }
        if s.starts_with('2') {
            bits |= CIN_LOOP;
        }

        self.cl.snd.stop_all_sounds();

        let handle = self.cin_play_cinematic(&arg, 0, 0, SCREEN_WIDTH, SCREEN_HEIGHT, bits)?;
        self.cl.cin.cl_handle = handle;
        if handle >= 0 {
            // wait for the first frame (load codebook and sound)
            loop {
                self.scr_run_cinematic()?;
                let cur = self.cl.cin.current_handle;
                if !valid(cur) {
                    break;
                }
                let c = &self.cl.cin.table[cur as usize];
                if !(c.buf.is_none() && c.status == CinStatus::Play) {
                    break;
                }
            }
        }
        Ok(())
    }
}


#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use q3_common::common::Common;
    use q3_common::cvar::Cvars;
    use q3_common::fs::{FileSystem, FsConfig};
    use q3_shared::math::Vec3;

    use super::*;
    use crate::refapi::{
        FontInfo, MarkFragment, NullRenderer, Orientation, PolyVert, RefDef, RefEntity, Renderer, StereoFrame,
    };
    use crate::Client;

    fn fnv(mut h: u32, bytes: &[u8]) -> u32 {
        for &b in bytes {
            h ^= u32::from(b);
            h = h.wrapping_mul(16_777_619);
        }
        h
    }
    const FNV0: u32 = 2_166_136_261;

    fn shorts(s: &[i16]) -> Vec<u8> {
        s.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    // Golden values from the C functions of cl_cin.c (ROQ_GenYUVTables,
    // yuv_to_rgb24, RllSetupTable, RllDecode*) compiled standalone.

    #[test]
    fn yuv_tables_match_c() {
        let t = Tables::new();
        let mut h = FNV0;
        for i in 0..256 {
            for v in [t.yy[i], t.ub[i], t.ug[i], t.vg[i], t.vr[i]] {
                h = fnv(h, &v.to_ne_bytes());
            }
        }
        assert_eq!(h, 3_686_979_893);
        let mut h = FNV0;
        for y in 0..256 {
            for u in 0..256 {
                for v in 0..256 {
                    h = fnv(h, &t.yuv_to_rgb24(y, u, v));
                }
            }
        }
        assert_eq!(h, 2_451_813_856);
        assert_eq!(u32::from_le_bytes(t.yuv_to_rgb24(0, 0, 0)), 0xff00_8b00);
        assert_eq!(u32::from_le_bytes(t.yuv_to_rgb24(128, 128, 128)), 0xff81_8081);
        assert_eq!(u32::from_le_bytes(t.yuv_to_rgb24(255, 10, 240)), 0xff2e_d8ff);
    }

    #[test]
    fn rll_decode_matches_c() {
        let sqr = sqr_table();
        assert_eq!((sqr[0], sqr[1], sqr[127], sqr[128], sqr[129], sqr[255]), (0, 1, 16129, 0, -1, -16129));
        let input: Vec<u8> = (0..1000u32).map(|i| (i * 37 + 11) as u8).collect();
        let out = rll_decode_mono_to_mono(&sqr, &input, false, 0x1234);
        assert_eq!((out.len(), fnv(FNV0, &shorts(&out))), (1000, 1_392_644_962));
        let out = rll_decode_mono_to_stereo(&sqr, &input, false, 0x8765);
        assert_eq!((out.len(), fnv(FNV0, &shorts(&out))), (2000, 1_108_936_413));
        let out = rll_decode_stereo_to_stereo(&sqr, &input, false, 0xabcd);
        assert_eq!((out.len() / 2, fnv(FNV0, &shorts(&out))), (500, 1_853_031_900));
        let out = rll_decode_stereo_to_mono(&sqr, &input, true, 0x4321);
        assert_eq!((out.len(), fnv(FNV0, &shorts(&out))), (500, 1_816_499_210));
    }

    /// What the recording renderer and sound system saw.
    #[derive(Default)]
    struct Log {
        /// (w, h, cols, rows, dirty, frame hash) of each upload.
        uploads: Vec<(i32, i32, i32, i32, bool, u32)>,
        /// Last uploaded frame.
        last: Vec<u8>,
        /// Uploads that weren't all black.
        bright: usize,
        /// (samples, rate, width, channels, bytes) of each raw_samples.
        sound: Vec<(i32, i32, i32, i32, usize)>,
        stop_all: usize,
    }

    struct RecRenderer(NullRenderer, Rc<RefCell<Log>>);

    impl Renderer for RecRenderer {
        fn shutdown(&mut self, c: &mut Common, d: bool) {
            self.0.shutdown(c, d)
        }
        fn begin_registration(&mut self, c: &mut Common) -> Q3Result<GlConfig> {
            self.0.begin_registration(c)
        }
        fn register_model(&mut self, c: &mut Common, n: &str) -> Q3Result<i32> {
            self.0.register_model(c, n)
        }
        fn register_skin(&mut self, c: &mut Common, n: &str) -> Q3Result<i32> {
            self.0.register_skin(c, n)
        }
        fn register_shader(&mut self, c: &mut Common, n: &str) -> Q3Result<i32> {
            self.0.register_shader(c, n)
        }
        fn register_shader_no_mip(&mut self, c: &mut Common, n: &str) -> Q3Result<i32> {
            self.0.register_shader_no_mip(c, n)
        }
        fn load_world(&mut self, c: &mut Common, n: &str) -> Q3Result<()> {
            self.0.load_world(c, n)
        }
        fn set_world_vis_data(&mut self, v: &[u8]) {
            self.0.set_world_vis_data(v)
        }
        fn end_registration(&mut self, _: &mut Common) -> Q3Result<()> {
            Ok(())
        }
        fn clear_scene(&mut self) {}
        fn add_ref_entity_to_scene(&mut self, _: &RefEntity) -> Q3Result<()> {
            Ok(())
        }
        fn add_poly_to_scene(&mut self, _: i32, _: &[PolyVert], _: i32) -> Q3Result<()> {
            Ok(())
        }
        fn light_for_point(&mut self, _: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
            None
        }
        fn add_light_to_scene(&mut self, _: Vec3, _: f32, _: f32, _: f32, _: f32) {}
        fn add_additive_light_to_scene(&mut self, _: Vec3, _: f32, _: f32, _: f32, _: f32) {}
        fn render_scene(&mut self, _: &mut Common, _: &RefDef) -> Q3Result<()> {
            Ok(())
        }
        fn set_color(&mut self, _: Option<[f32; 4]>) {}
        fn draw_stretch_pic(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: i32) {}
        fn draw_stretch_raw(
            &mut self,
            _: &mut Common,
            _: i32,
            _: i32,
            _: i32,
            _: i32,
            _: i32,
            _: i32,
            _: &[u8],
            _: i32,
            _: bool,
        ) -> Q3Result<()> {
            Ok(())
        }
        fn upload_cinematic(&mut self, w: i32, h: i32, cols: i32, rows: i32, data: &[u8], _: i32, dirty: bool) {
            assert!(data.len() >= (cols * rows * 4) as usize);
            let mut log = self.1.borrow_mut();
            log.uploads.push((w, h, cols, rows, dirty, fnv(FNV0, data)));
            log.last = data.to_vec();
            if data.chunks(4).any(|p| p[0] > 16 || p[1] > 16 || p[2] > 16) {
                log.bright += 1;
            }
        }
        fn begin_frame(&mut self, _: &mut Common, _: StereoFrame) -> Q3Result<()> {
            Ok(())
        }
        fn end_frame(&mut self, _: &mut Common) -> Q3Result<(i32, i32)> {
            Ok((0, 0))
        }
        fn mark_fragments(&mut self, _: &[Vec3], _: Vec3, _: &mut [Vec3], _: &mut [MarkFragment]) -> i32 {
            0
        }
        fn lerp_tag(&mut self, _: i32, _: i32, _: i32, _: f32, _: &str) -> Option<Orientation> {
            None
        }
        fn model_bounds(&mut self, _: i32) -> (Vec3, Vec3) {
            (Vec3::ZERO, Vec3::ZERO)
        }
        fn register_font(&mut self, _: &mut Common, _: &str, _: i32) -> Q3Result<FontInfo> {
            Ok(FontInfo::default())
        }
        fn remap_shader(&mut self, _: &mut Common, _: &str, _: &str, _: &str) -> Q3Result<()> {
            Ok(())
        }
        fn get_entity_token(&mut self) -> Option<String> {
            None
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            true
        }
    }

    struct RecSound(Rc<RefCell<Log>>);

    impl SoundSystem for RecSound {
        fn start_sound(&mut self, _: &mut Common, _: Option<Vec3>, _: i32, _: i32, _: i32) -> Q3Result<()> {
            Ok(())
        }
        fn start_local_sound(&mut self, _: &mut Common, _: i32, _: i32) -> Q3Result<()> {
            Ok(())
        }
        fn start_background_track(&mut self, _: &mut Common, _: &str, _: &str) {}
        fn stop_background_track(&mut self) {}
        fn raw_samples(&mut self, samples: i32, rate: i32, width: i32, channels: i32, data: &[u8], _: f32) {
            assert_eq!(data.len(), (samples * width * channels) as usize);
            self.0.borrow_mut().sound.push((samples, rate, width, channels, data.len()));
        }
        fn stop_all_sounds(&mut self) {
            self.0.borrow_mut().stop_all += 1;
        }
        fn clear_looping_sounds(&mut self, _: bool) {}
        fn add_looping_sound(&mut self, _: &mut Common, _: i32, _: Vec3, _: Vec3, _: i32, _: i32) -> Q3Result<()> {
            Ok(())
        }
        fn add_real_looping_sound(&mut self, _: &mut Common, _: i32, _: Vec3, _: Vec3, _: i32) -> Q3Result<()> {
            Ok(())
        }
        fn stop_looping_sound(&mut self, _: i32) {}
        fn respatialize(&mut self, _: i32, _: Vec3, _: [Vec3; 3], _: i32) {}
        fn update_entity_position(&mut self, _: i32, _: Vec3) -> Q3Result<()> {
            Ok(())
        }
        fn update(&mut self) {}
        fn disable_sounds(&mut self) {}
        fn begin_registration(&mut self, _: &mut Common) -> Q3Result<()> {
            Ok(())
        }
        fn register_sound(&mut self, _: &mut Common, _: &str, _: bool) -> Q3Result<i32> {
            Ok(0)
        }
        fn clear_sound_buffer(&mut self) {}
        fn shutdown(&mut self, _: &mut Common) {}
    }

    fn client(log: &Rc<RefCell<Log>>) -> Client {
        let mut cls = crate::ClientStatic::default();
        cls.glconfig.max_texture_size = 2048;
        Client {
            cls,
            cl: Default::default(),
            clc: Default::default(),
            con: Default::default(),
            keys: Default::default(),
            input: Default::default(),
            cin: Default::default(),
            cvars: Default::default(),
            pings: Default::default(),
            cgvm: None,
            uivm: None,
            native_cgame: None,
            native_ui: None,
            re: Box::new(RecRenderer(NullRenderer::default(), log.clone())),
            snd: Box::new(RecSound(log.clone())),
        }
    }

    fn common(base: &std::path::Path) -> Option<Common> {
        let mut cvars = Cvars::new();
        let path = base.to_string_lossy().into_owned();
        let cfg = FsConfig { base_path: path.clone(), home_path: path };
        let fs = FileSystem::new(&mut cvars, &cfg).ok()?;
        Some(Common::new(cvars, fs))
    }

    fn chunk(out: &mut Vec<u8>, id: u16, flags: u16, payload: &[u8]) {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(payload);
    }

    /// A 16x16 RoQ: one codebook, a frame of four 8x8 vq blocks, a frame
    /// copying it through zero motion, an empty frame, a mono and a stereo
    /// sound chunk.
    fn synthetic_roq() -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&0x1084u16.to_le_bytes());
        f.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
        f.extend_from_slice(&30u16.to_le_bytes());
        chunk(&mut f, ROQ_QUAD_INFO as u16, 0, &[16, 0, 16, 0, 8, 0, 4, 0]);
        // one 2x2 cell (y0..y3, u, v), one 4x4 cell made of 2x2 cell 0
        chunk(&mut f, ROQ_CODEBOOK as u16, 0x0101, &[10, 80, 160, 240, 100, 200, 0, 0, 0, 0]);
        chunk(&mut f, ZA_SOUND_MONO as u16, 0x0000, &[1, 2, 3, 129]);
        // four 8x8 blocks from vq8 cell 0: codes 10 10 10 10
        chunk(&mut f, ROQ_QUAD_VQ as u16, 0, &[0x00, 0xaa, 0, 0, 0, 0]);
        chunk(&mut f, ZA_SOUND_STEREO as u16, 0x1020, &[1, 2, 3, 4, 5, 6]);
        // four 8x8 motion blocks, motion byte 8*16+8 = no motion
        chunk(&mut f, ROQ_QUAD_VQ as u16, 0, &[0x00, 0x55, 136, 136, 136, 136]);
        // a frame skipping every block
        chunk(&mut f, ROQ_QUAD_VQ as u16, 0, &[0x00, 0x00]);
        f
    }

    fn temp_base(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("q3-client-cin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("baseq3/video")).unwrap();
        std::fs::write(dir.join("baseq3/default.cfg"), "").unwrap();
        dir
    }

    /// Runs `handle` with a clock stepping 1/30 s until it stops, uploading
    /// each frame; returns the number of decoded frames.
    fn play_through(ctx: &mut ClCtx, handle: i32, max_steps: usize) -> usize {
        let mut time = 0;
        for _ in 0..max_steps {
            time += 34;
            ctx.cl.cin.clock = Some(time);
            let status = ctx.cin_run_cinematic(handle).unwrap();
            if status == CinStatus::Stop {
                break;
            }
            ctx.cin_upload_cinematic(handle);
        }
        ctx.cl.cin.table[handle as usize].num_quads.max(0) as usize
    }

    #[test]
    fn synthetic_video_decodes() {
        let base = temp_base("synth");
        std::fs::write(base.join("baseq3/video/synth.roq"), synthetic_roq()).unwrap();
        let Some(mut com) = common(&base) else { return };
        let log = Rc::new(RefCell::new(Log::default()));
        let mut cl = client(&log);
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.cl.cin.clock = Some(0);

        assert_eq!(ctx.cin_play_cinematic("missing.roq", 0, 0, 64, 64, CIN_SHADER).unwrap(), -1);
        ctx.com.cvars.set("r_inGameVideo", "1");
        let h = ctx.cin_play_cinematic("synth.roq", 0, 0, 64, 64, CIN_SHADER).unwrap();
        assert_eq!(h, 0);
        // the same name again is the same handle
        assert_eq!(ctx.cin_play_cinematic("video/synth.roq", 0, 0, 64, 64, CIN_SHADER).unwrap(), 0);

        // first frame
        ctx.cl.cin.clock = Some(1);
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Play);
        assert!(ctx.cl.cin.table[0].buf.is_none());
        ctx.cl.cin.clock = Some(40);
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Play);
        ctx.cin_upload_cinematic(h);
        let first = log.borrow().last.clone();
        assert_eq!(first.len(), 16 * 16 * 4);
        let t = Tables::new();
        let px = |p: [u8; 4]| -> Vec<u8> { p.to_vec() };
        let (c0, c1, c2, c3) =
            (t.yuv_to_rgb24(10, 100, 200), t.yuv_to_rgb24(80, 100, 200), t.yuv_to_rgb24(160, 100, 200), t.yuv_to_rgb24(240, 100, 200));
        // 8x8 cell = 4x4 cell doubled; 4x4 cell = 2x2 cell 0 tiled:
        // rows y0 y1 y0 y1 / y2 y3 y2 y3
        let at = |x: usize, y: usize| first[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4].to_vec();
        assert_eq!(at(0, 0), px(c0));
        assert_eq!(at(1, 1), px(c0));
        assert_eq!(at(2, 0), px(c1));
        assert_eq!(at(0, 2), px(c2));
        assert_eq!(at(2, 2), px(c3));
        assert_eq!(at(4, 0), px(c0));
        assert_eq!(at(15, 15), px(c3));

        // the second frame copies the first through motion compensation
        ctx.cl.cin.clock = Some(80);
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Play);
        ctx.cin_upload_cinematic(h);
        assert_eq!(ctx.cl.cin.table[0].buf, Some(16 * 16 * 4));
        assert_eq!(log.borrow().last, first);

        {
            let log = log.borrow();
            assert_eq!(log.sound, vec![(4, 22050, 2, 1, 8), (3, 22050, 2, 2, 12)]);
            assert_eq!(log.uploads.len(), 2);
            let u = log.uploads[0];
            assert_eq!((u.0, u.1, u.2, u.3, u.4), (16, 16, 16, 16, true));
        }

        // a shader video doesn't skip ahead after a pause of over 100 msec
        ctx.cl.cin.clock = Some(1000);
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Play);
        assert_eq!(ctx.cl.cin.table[0].num_quads, 2);
        // end of file: the first chunk is short, so (as in C) the end is
        // seen before the last chunk is decoded
        ctx.cl.cin.clock = Some(1040);
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Stop);
        assert_eq!(ctx.cl.cin.table[0].num_quads, 2);
        assert!(ctx.cl.cin.table[0].file_name.is_empty());
        assert_eq!(ctx.cl.cin.current_handle, -1);
        // RoQShutdown left it idle
        assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Idle);

        // a looping video restarts
        ctx.cl.cin.clock = Some(0);
        let h = ctx.cin_play_cinematic("synth.roq", 0, 0, 64, 64, CIN_SHADER | CIN_LOOP | CIN_SILENT).unwrap();
        let mut statuses = Vec::new();
        for i in 1..20 {
            ctx.cl.cin.clock = Some(i * 34);
            statuses.push(ctx.cin_run_cinematic(h).unwrap());
        }
        assert!(!statuses.contains(&CinStatus::Stop), "{statuses:?}");
        assert!(!statuses.contains(&CinStatus::Stop));
        assert_eq!(ctx.cin_stop_cinematic(h), CinStatus::Stop);
        assert!(ctx.cl.cin.table[h as usize].file_name.is_empty());

        // a system cinematic changes the connection state
        ctx.com.cvars.set("nextmap", "map q3dm1");
        ctx.com.tokenize("cinematic synth.roq");
        ctx.cl.cin.clock = Some(5000);
        ctx.cl.cin.clock_step = 5;
        ctx.play_cinematic_cmd().unwrap_or_else(|_| panic!("cinematic"));
        assert_eq!(ctx.cl.cls.state, ConnState::Cinematic);
        assert!(log.borrow().stop_all >= 1);
        ctx.scr_stop_cinematic();
        assert_eq!(ctx.cl.cls.state, ConnState::Disconnected);
        assert_eq!(ctx.com.cvars.variable_string("nextmap"), "");
        assert_eq!(ctx.com.cbuf.next_line().as_deref(), Some("map q3dm1"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn malformed_videos_stop() {
        let base = temp_base("bad");
        // frame too large for the buffers
        let mut big = synthetic_roq();
        big[16..20].copy_from_slice(&[0, 8, 0, 8]); // 2048x2048
        std::fs::write(base.join("baseq3/video/big.roq"), &big).unwrap();
        // garbage after the header: random chunks
        let mut junk = synthetic_roq()[..8].to_vec();
        let mut x = 12345u32;
        for _ in 0..20000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            junk.push((x >> 16) as u8);
        }
        // a valid info chunk so the decoder runs on the junk
        junk.splice(8..8, synthetic_roq()[8..56].iter().copied());
        std::fs::write(base.join("baseq3/video/junk.roq"), &junk).unwrap();
        std::fs::write(base.join("baseq3/video/notroq.roq"), b"hello world, not a video").unwrap();
        let Some(mut com) = common(&base) else { return };
        let log = Rc::new(RefCell::new(Log::default()));
        let mut cl = client(&log);
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.cl.cin.clock = Some(0);

        assert_eq!(ctx.cin_play_cinematic("notroq.roq", 0, 0, 1, 1, CIN_SHADER).unwrap(), -1);
        assert!(ctx.cl.cin.table.iter().all(|c| c.file_name.is_empty()));

        for name in ["big.roq", "junk.roq"] {
            let h = ctx.cin_play_cinematic(name, 0, 0, 1, 1, CIN_SHADER).unwrap();
            assert!(h >= 0);
            play_through(&mut ctx, h, 2000);
            assert_eq!(ctx.cin_run_cinematic(h).unwrap(), CinStatus::Stop);
            ctx.cin_stop_cinematic(h);
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The number of chunks with id `id` in a RoQ file.
    fn count_chunks(d: &[u8], id: u32) -> usize {
        let (mut p, mut n) = (8, 0);
        while p + 8 <= d.len() {
            let cid = u32::from(d[p]) | u32::from(d[p + 1]) << 8;
            let size = u32::from_le_bytes(d[p + 2..p + 6].try_into().unwrap()) as usize;
            n += usize::from(cid == id);
            p += 8 + if cid == ROQ_PACKET { 0 } else { size };
        }
        n
    }

    /// The retail videos in pak0.pk3, decoded to the end.
    #[test]
    fn retail_videos_decode() {
        let build = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build");
        if !build.join("baseq3/pak0.pk3").is_file() {
            return;
        }
        let Some(mut com) = common(&build) else { return };
        let log = Rc::new(RefCell::new(Log::default()));
        let mut cl = client(&log);
        let mut ctx = ClCtx { cl: &mut cl, com: &mut com };
        ctx.com.cvars.set("r_inGameVideo", "1");

        // (name, has sound)
        let names = [("idlogo.RoQ", true), ("tier1.RoQ", true), ("demoEnd.RoQ", false)];
        for (name, has_sound) in names {
            let data = ctx.com.fs.read_file(&format!("video/{name}")).unwrap();
            let vq_chunks = count_chunks(&data, ROQ_QUAD_VQ);
            *log.borrow_mut() = Log::default();
            ctx.cl.cin.clock = Some(0);
            let h = ctx.cin_play_cinematic(name, 0, 0, 640, 480, CIN_SHADER).unwrap();
            assert!(h >= 0, "{name}");
            let size = ctx.cl.cin.table[h as usize].roq_size;
            let frames = play_through(&mut ctx, h, 100_000);
            let c = &ctx.cl.cin.table[h as usize];
            assert!(c.file_name.is_empty(), "{name} finished");
            let log = log.borrow();
            let (w, hgt) = (log.uploads[0].0, log.uploads[0].1);
            assert!(w > 0 && hgt > 0 && w <= 512 && hgt <= 512, "{name}: {w}x{hgt}");
            assert!(log.uploads.iter().all(|u| u.0 == w && u.1 == hgt && u.2 == w && u.3 == hgt));
            let mut hashes: Vec<u32> = log.uploads.iter().filter(|u| u.4).map(|u| u.5).collect();
            assert!(frames > 30, "{name}: {frames} frames");
            hashes.dedup();
            assert!(hashes.len() > frames / 2, "{name}: frames differ ({} distinct of {frames})", hashes.len());
            // not all black
            assert!(log.bright > frames / 4, "{name}: {} frames not black", log.bright);
            // RoQ_init doesn't count the first chunk in RoQPlayed, so the
            // end is noticed that many bytes late and the last chunk, still
            // in the read buffer, is decoded again meanwhile; with a short
            // first chunk the last one is dropped instead (both as in C)
            assert!(frames + 1 >= vq_chunks && frames < vq_chunks + 40, "{name}: {frames} frames, {vq_chunks} vq chunks");
            assert_eq!(!log.sound.is_empty(), has_sound, "{name} sound");
            if !has_sound {
                continue;
            }
            let samples: i64 = log.sound.iter().map(|s| i64::from(s.0)).sum();
            assert!(log.sound.iter().all(|s| s.1 == 22050 && s.2 == 2));
            // the sound lasts about as long as the video at 30 fps
            let secs = frames as f64 / 30.0;
            let sound_secs = samples as f64 / 22050.0;
            assert!((sound_secs - secs).abs() < secs * 0.2 + 1.0, "{name}: {sound_secs}s sound, {secs}s video");
            eprintln!("{name}: {size} bytes, {frames} frames {w}x{hgt}, {sound_secs:.1}s sound");
        }
    }
}
