"""Compare two macOS benchmarks/build.py binaries at presentation, after gamma."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile


def capture(exe, base, probe, log, gamma, overbright, intensity):
    with tempfile.TemporaryDirectory() as home:
        settings = dict(fs_basepath=base, fs_homepath=home, r_mode=-1,
                        r_customwidth=640, r_customheight=480, r_fullscreen=0,
                        r_swapInterval=0, r_gamma=gamma, r_overBrightBits=overbright,
                        r_intensity=intensity, r_picmip=1, com_introplayed=1,
                        com_maxfps=0, fixedtime=50, in_mouse=0, net_port=0,
                        net_ip='127.0.0.1', timedemo=1, nextdemo='quit')
        cmd = [exe]
        for key, value in settings.items():
            cmd.extend(['+set', key, str(value)])
        env = dict(os.environ, DYLD_INSERT_LIBRARIES=str(probe), Q3_GAMMA_LOG=str(log))
        with log.open('wb') as stream:
            subprocess.run(cmd + ['+demo', 'four'], cwd=base, env=env, stdout=stream,
                           stderr=subprocess.STDOUT, check=True, timeout=60)
    data = log.read_bytes()
    frames = re.findall(rb'^PIX (\d+) (\d+) (\d+) ([0-9a-f]{64})$', data, re.M)
    if (len(re.findall(rb'^PERF tick ', data, re.M)) != 1260 or
            [int(row[0]) for row in frames] != [40, 160, 320, 640, 960, 1200]):
        raise RuntimeError(f'Incomplete capture, check benchmark instrumentation in {log}')
    return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('before', 'after', 'base', 'out'):
        parser.add_argument('--' + name, type=Path, required=True)
    args = parser.parse_args()
    base, out = args.base.resolve(), args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    probe = out / 'gamma_probe.dylib'
    subprocess.run(['clang', '-dynamiclib', '-Wno-deprecated-declarations', '-framework',
                    'AppKit', '-framework', 'OpenGL', Path(__file__).with_name('gamma_probe.m'),
                    '-o', probe], check=True)
    for gamma, overbright, intensity in [(1, 0, 1), (1, 1, 1), (1.3, 0, 1),
                                       (1.3, 1, 1), (1.3, 1, 1.5)]:
        key = f'g{gamma}-ob{overbright}-i{intensity}'
        before, after = [capture(exe.resolve(), base, probe, out / f'{key}-{tag}.log',
                                 gamma, overbright, intensity)
                         for tag, exe in [('before', args.before), ('after', args.after)]]
        # Apple's legacy driver can validate an unloaded sampler even when
        # the shader branch reading that sampler is never taken.
        warning = b'is unloadable and bound to sampler'
        if (warning in (out / f'{key}-after.log').read_bytes() and
                warning not in (out / f'{key}-before.log').read_bytes()):
            raise RuntimeError(f'{key}: new OpenGL sampler warning')
        for old, new in zip(before, after):
            if old != new:
                raise RuntimeError(f'{key}, frame {old[0].decode()}: {old} != {new}')
        print(f'{key}: {len(after)} identical RGBA frames', flush=True)


if __name__ == '__main__':
    main()
