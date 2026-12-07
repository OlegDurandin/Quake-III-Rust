from pathlib import Path
import tempfile, os, subprocess as sp
root=Path(__file__).resolve().parents[1]
manifest=root/'target/bench/micro/Cargo.toml'
raw=Path(os.environ['Q3_BENCH_RUN'])
with (raw/'micro-build.log').open('wb') as log:
    sp.run(['/usr/bin/python3',root/'benchmarks/build_micro.py'],cwd=root,stdout=log,stderr=sp.STDOUT,check=True)
for i in range(1,11):
    if 'AC Power' not in sp.check_output(['pmset','-g','batt'],text=True):raise RuntimeError('AC power required')
    d=raw/('micro-%02d'%i)
    if (d/'ok').exists():continue
    d.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as h, (d/'stdout.log').open('wb') as log:
        env={**os.environ,'CRITERION_HOME':str(d),'Q3_BENCH_HOME':h}
        sp.run(['cargo','bench','--offline','--manifest-path',str(manifest)],stdout=log,stderr=sp.STDOUT,env=env,check=True)
    (d/'ok').touch()
    print(d.name,flush=True)
