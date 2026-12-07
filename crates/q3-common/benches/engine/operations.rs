//! Criterion driver for benchmarks/run.sh. Private entry points are exposed only
//! in the generated benchmark workspace. Retail assets are read at runtime.
use criterion::Criterion;
use q3_bg::{Pmove, PmoveEnv};
use q3_common::{
    cm::ClipMap,
    common::Common,
    cvar::Cvars,
    fs::{FileSystem, FsConfig},
    msg::Msg,
};
use q3_shared::{
    math::Vec3,
    state::{EntityState, PlayerState, Trace},
};
use std::{
    ffi::{CString, c_char},
    hint::black_box,
    path::PathBuf,
    time::Duration,
};

unsafe extern "C" {
    fn bench_boot(base: *const c_char, home: *const c_char);
    fn bench_geometry(point: i32, rows: *const f32, count: i32) -> i32;
    fn bench_delta() -> i32;
    fn bench_huff(input: *const u8, len: i32) -> i32;
    fn bench_image(name: *const c_char, data: *const u8, len: i32) -> i32;
    fn bench_pmove() -> i32;
    fn bench_audio_init();
    fn bench_audio() -> i32;
    fn bench_snapshot() -> i32;
}

struct EmptyWorld;
impl PmoveEnv for EmptyWorld {
    fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> Trace {
        unreachable!()
    }
    fn point_contents(&mut self, _: Vec3, _: i32) -> i32 {
        0
    }
}

fn movement() -> i32 {
    let mut ps = PlayerState {
        pm_type: q3_bg::PM_NOCLIP,
        speed: 320,
        ..Default::default()
    };
    ps.stats[q3_bg::STAT_HEALTH] = 100;
    let mut pm = Pmove::new(&mut ps);
    pm.cmd.forwardmove = 80;
    for i in 1..=32 {
        pm.cmd.server_time = i * 16;
        q3_bg::pmove(&mut pm, &mut EmptyWorld);
    }
    ps.origin[0].to_bits() as i32
}

fn delta() -> i32 {
    let mut msg = Msg::new(8192);
    let from = EntityState::default();
    for i in 1..=64 {
        let mut to = EntityState {
            number: i,
            frame: i,
            ..Default::default()
        };
        to.origin[0] = i as f32 * 0.25;
        msg.write_delta_entity(Some(&from), Some(&to), false)
            .unwrap();
    }
    msg.begin_reading();
    (0..64)
        .map(|_| {
            let n = msg.read_bits(10);
            msg.read_delta_entity(&from, n).unwrap().frame
        })
        .sum()
}

fn pair(
    c: &mut Criterion,
    name: &str,
    mut original: impl FnMut() -> i32,
    mut rust: impl FnMut() -> i32,
) {
    assert_eq!(original(), rust(), "{name} output check");
    let mut group = c.benchmark_group(name);
    group.bench_function("C", |b| b.iter(|| black_box(original())));
    group.bench_function("Rust", |b| b.iter(|| black_box(rust())));
    group.finish();
}

fn main() {
    let mut c = Criterion::default()
        .without_plots()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(200))
        .measurement_time(Duration::from_millis(500))
        .configure_from_args();
    let base = std::env::var("Q3_C_BUILD").unwrap();
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let home = std::env::var("Q3_BENCH_HOME").unwrap();
    let mut vars = Cvars::new();
    for (k, v) in [
        ("vm_game", "2"),
        ("sv_pure", "0"),
        ("g_log", ""),
        ("dedicated", "1"),
    ] {
        vars.set(k, v);
    }
    let fs = FileSystem::new(
        &mut vars,
        &FsConfig {
            base_path: base.clone(),
            home_path: home.clone(),
        },
    )
    .unwrap();
    let mut com = Common::new(vars, fs);
    unsafe {
        bench_boot(
            CString::new(base.clone()).unwrap().as_ptr(),
            CString::new(home).unwrap().as_ptr(),
        );
    }
    let mut cm = ClipMap::new(&mut com.cvars);
    let pak =
        q3_common::fs::pk3::ZipArchive::open(&PathBuf::from(base).join("baseq3/pak0.pk3")).unwrap();
    cm.load_map("maps/q3dm17.bsp", false, |n| pak.read(pak.find(n)?).ok())
        .unwrap();
    let rows: Vec<[f32; 12]> = (0..64)
        .map(|i| {
            let x = (i * 17 - 512) as f32;
            [x, 0., 128., x, 256., -128., -15., -15., -24., 15., 15., 32.]
        })
        .collect();
    for (point, name) in [(0, "CM_BoxTrace_64"), (1, "CM_PointContents_64")] {
        pair(
            &mut c,
            name,
            || unsafe { bench_geometry(point, rows.as_ptr().cast(), rows.len() as i32) },
            || {
                rows.iter()
                    .map(|r| {
                        let v = |i: usize| Vec3::new(r[i], r[i + 1], r[i + 2]);
                        if point == 1 {
                            cm.point_contents(v(0), 0).unwrap()
                        } else {
                            (cm.box_trace(v(0), v(3), v(6), v(9), 0, -1, false)
                                .unwrap()
                                .fraction
                                * 10000.0
                                + 0.5) as i32
                        }
                    })
                    .fold(0, i32::wrapping_add)
            },
        );
    }
    pair(
        &mut c,
        "delta_entity_64",
        || unsafe { bench_delta() },
        delta,
    );
    let data: Vec<u8> = (0..256).map(|i| (i % 37) as u8).collect();
    pair(
        &mut c,
        "adaptive_Huffman_256",
        || unsafe { bench_huff(data.as_ptr(), 256) },
        || {
            let mut v = data.clone();
            q3_common::huffman::compress(&mut v, 0);
            q3_common::huffman::decompress(&mut v, 0, 8192);
            (v == data) as i32
        },
    );
    for ext in ["jpg", "tga"] {
        let name = format!("image.{ext}");
        let cname = CString::new(name.as_str()).unwrap();
        let data = std::fs::read(out.join(&name)).unwrap();
        pair(
            &mut c,
            ext,
            || unsafe { bench_image(cname.as_ptr(), data.as_ptr(), data.len() as i32) },
            || {
                let img = if ext == "jpg" {
                    q3_renderer::tr_image_jpg::load_jpg(&name, &data)
                } else {
                    q3_renderer::tr_image_tga::load_tga(&name, &data)
                }
                .unwrap();
                (img.width * img.height) ^ i32::from(img.data[img.data.len() - 4])
            },
        );
    }
    pair(
        &mut c,
        "Pmove_noclip_32",
        || unsafe { bench_pmove() },
        movement,
    );
    unsafe { bench_audio_init() };
    let mut snd = q3_sound::Sound::new(Box::<q3_sound::NullDevice>::default());
    snd.s_init(&mut com);
    for (i, p) in snd.rawsamples.iter_mut().take(512).enumerate() {
        p.left = i as i32 * 256;
        p.right = -p.left;
    }
    pair(
        &mut c,
        "S_PaintChannels_512",
        || unsafe { bench_audio() },
        || {
            snd.paintedtime = 0;
            snd.rawend = 512;
            snd.paint_channels(512);
            let mut last = 0;
            snd.device
                .paint(&mut |buf| last = i16::from_ne_bytes(buf[2044..2046].try_into().unwrap()));
            i32::from(last)
        },
    );
    let mut sv = q3_server::Server::new(&mut com);
    sv.with_ctx(&mut com, |ctx| {
        ctx.spawn_server("q3dm17", false).unwrap();
        ctx.sv.clients[0].userinfo = r"\name\Bench".into();
        assert!(ctx.game_client_connect(0, true, false).unwrap().is_none());
        ctx.client_enter_world(0, None).unwrap();
        pair(
            &mut c,
            "SV_BuildClientSnapshot",
            || unsafe { bench_snapshot() },
            || {
                ctx.build_client_snapshot(0).unwrap();
                let cl = &ctx.sv.clients[0];
                cl.frames[cl.netchan.outgoing_sequence as usize % cl.frames.len()].num_entities
                    as i32
            },
        );
    });
    c.final_summary();
}
