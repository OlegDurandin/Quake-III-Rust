"""Capture retail and native menu frames using a test-only build of the engine."""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
# Drive both VMs through the same export boundary. Production command registration
# is unchanged. Inject before ordinary command lookup in a disposable binary.
DRIVER = '''
        if name == "screenshot" {
            println!("Menu capture {} server_time={} client_time={}",
                self.com.args.argv(1), self.sv.time,
                self.cl.as_ref().map_or(0, |cl| cl.cls.realtime));
        }
        if name == "test_ui" {
            let args: Vec<i32> = self.com.args.as_slice()[1..].iter()
                .map(|s| s.parse().expect("integer UI argument")).collect();
            let cl = self.cl.as_mut().expect("client");
            cl.with_ctx(&mut self.com, |ctx| ctx.call_ui(&args))?;
            return Ok(());
        }
'''


def build_driver():
    build = ROOT / "target/ui-menu-driver"
    build.mkdir(exist_ok=True)
    source = ROOT / "crates/quake3/src"
    text = (source / "main.rs").read_text()
    anchor = "        match self.com.cmds.lookup(&name) {"
    assert text.count(anchor) == 1
    text = text.replace(anchor, DRIVER + anchor)
    text = text.replace("            match ev.kind {", """            if matches!(ev.kind, SysEventKind::Key { .. } | SysEventKind::Mouse { .. } | SysEventKind::Char(_)) {
                continue;
            }
            match ev.kind {""")
    # CL_SystemInfoChanged resets cheat cvars on joining a server. Supply the
    # same frame duration to both clients even after fixedtime has been reset.
    text = text.replace("let msec = self.modify_msec(msec);",
                        "let _ = self.modify_msec(msec); let msec = 50;")
    # Queue input outside Cbuf. Menu actions append spmap/disconnect to Cbuf,
    # and must execute before the next test input.
    hook = "        self.cbuf_execute();"
    assert text.count(hook) == 1
    frame_driver = r'''        thread_local! {
            static ROUTE: std::cell::RefCell<std::collections::VecDeque<String>> =
                std::cell::RefCell::new(std::fs::read_to_string("route.txt").unwrap()
                    .lines().map(str::to_owned).collect());
            static WAIT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        let delay = WAIT.with(|w| w.get());
        if delay > 0 {
            WAIT.with(|w| w.set(delay - 1));
        } else {
            while let Some(line) = ROUTE.with(|q| q.borrow_mut().pop_front()) {
                if let Some(frames) = line.strip_prefix("wait ") {
                    WAIT.with(|w| w.set(frames.parse::<u32>().unwrap().saturating_sub(1)));
                    break;
                }
                self.execute_string(&line)?;
            }
        }
'''
    (build / "main.rs").write_text(text.replace(hook, frame_driver + hook))
    shutil.copyfile(source / "platform.rs", build / "platform.rs")
    deps = (source.parent / "Cargo.toml").read_text().split("[dependencies]")[1].split("[dev-dependencies]")[0]
    deps = "".join(f'{name} = {{ path = "{ROOT / "crates" / name}" }}\n'
                   for name in (line.split(".")[0] for line in deps.splitlines() if line.strip()))
    (build / "Cargo.toml").write_text('[package]\nname="menu-capture"\nversion="0.1.0"\nedition="2024"\n'
                                      '[[bin]]\nname="menu-capture"\npath="main.rs"\n[workspace]\n'
                                      '[profile.release]\ndebug=1\n[dependencies]\n' + deps)
    # Cargo excludes sources located under target/ from its normal file scan.
    # Fingerprint the generated source so that changes to the driver also rebuild it.
    binary = "menu-capture-" + hashlib.sha256((build / "main.rs").read_bytes()
                                              + (build / "platform.rs").read_bytes()).hexdigest()[:12]
    manifest = build / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace('name="menu-capture"', f'name="{binary}"'))
    shutil.copyfile(ROOT / "Cargo.lock", build / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--offline", "--target-dir", ROOT / "target",
                    "--manifest-path", build / "Cargo.toml"], check=True)
    return ROOT / "target/release" / binary


def commands():
    seq = ["wait 5"]
    def key(n):
        seq.extend([f"test_ui 3 {n} 1", f"test_ui 3 {n} 0", "wait 1"])
    def main():
        seq.extend(["test_ui 7 1", "wait 2"])
    def shot(name):
        seq.extend(["wait 3", f"screenshot {name}", "wait 2"])
    main()
    shot("main")
    key(133)
    key(133)
    key(13)
    shot("setup")
    key(13)
    shot("player")
    key(27)
    key(133)
    key(13)
    shot("controls")
    key(27)
    key(133)
    key(13)
    shot("video")
    main()
    for _ in range(3):
        key(133)
    key(13)
    shot("demos")
    main()
    key(13)
    shot("level")
    main()
    key(133)
    key(13)
    shot("browser")
    # Move to the virtual origin, then click CREATE.
    seq.extend(["test_ui 4 -2000 -2000", "test_ui 4 445 445"])
    key(178)
    shot("startserver")
    seq.extend(["demo four.dm_68", "wait 40", "test_ui 7 2", "wait 2"])
    shot("ingame")
    return seq + ["quit", ""]


def match_commands():
    # The fresh profile starts in the training arena. A one-minute match
    # exercises the real timelimit, intermission and server-issued postgame.
    return [
        "wait 8", "test_ui 7 1", "test_ui 3 13 1", "wait 4",
        "test_ui 4 -2000 -2000", "test_ui 4 580 445", "test_ui 3 178 1",
        "wait 4", "screenshot skill", "test_ui 3 13 1", "wait 150",
        "screenshot playing", "set timelimit 1", "wait 400", "cmd kill", "wait 685", "screenshot intermission",
        "wait 30", "screenshot podium", "wait 260", "screenshot results",
        "test_ui 4 -2000 -2000", "test_ui 4 58 445", "test_ui 3 178 1",
        "wait 40", "screenshot returned", "quit",
    ]


def capture(binary, base, out, mode, match=False, r_mode=3):
    with tempfile.TemporaryDirectory() as home:
        game = Path(home) / "baseq3"
        game.mkdir()
        route = match_commands() if match else commands()
        (Path(home) / "route.txt").write_text("\n".join(route))
        settings = dict(fs_basepath=base, fs_homepath=home, vm_ui=mode, ui_cdkeychecked=1, ui_browserMaster=0,
                        vm_game=0, vm_cgame=0, sv_pure=0, r_fullscreen=0, r_mode=r_mode, fixedtime=50,
                        com_introplayed=1, com_maxfps=125, con_notifytime=0, s_volume=0)
        args = [binary]
        for name, value in settings.items():
            args.extend(["+set", name, str(value)])
        dest = out / ("match" if match else str(mode))
        dest.mkdir(exist_ok=True)
        with (dest / "engine.log").open("w") as log:
            subprocess.run(args, cwd=home, stdout=log, stderr=log,
                           timeout=120, check=True)
        output = (dest / "engine.log").read_text(errors="replace")
        for marker in (["Crash^7 entered the game", "Timelimit hit.", "Menu capture returned server_time=0"]
                       if match else ["Menu capture main", "Menu capture ingame"]):
            if marker not in output:
                raise RuntimeError(f"Missing {marker!r} in {dest / 'engine.log'}")
        for name in [line.split()[1] for line in route if line.startswith("screenshot ")]:
            shutil.copyfile(game / "screenshots" / (name + ".tga"), dest / (name + ".tga"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path, help="directory containing retail baseq3")
    parser.add_argument("out", type=Path)
    parser.add_argument("--build-only", action="store_true")
    parser.add_argument("--r-mode", type=int, default=3, help="Quake video mode; mode 0 gives 640x480 physical pixels on a 2x Retina display")
    parser.add_argument("--match", action="store_true", help="run the all-native single-player route")
    args = parser.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    binary = build_driver()
    if not args.build_only:
        for mode in ((0,) if args.match else (2, 0)):
            capture(binary, args.base.resolve(), args.out, mode, args.match, args.r_mode)
