"""Compile the benchmarks outside the engine workspace, including private-symbol probes."""
from pathlib import Path
import os, re, shlex, shutil, subprocess as sp, zipfile
root=Path(__file__).resolve().parents[1]
out=root/'target/bench'
work=out/'micro'
work.mkdir(exist_ok=True)
base=Path(os.environ.get('Q3_C_BUILD',root/'../Quake-III-Arena/build')).resolve()
code=base.parent/'code'
obj=base/'CMakeFiles/quake3.dir'
flags=dict(re.findall(r'^(C_DEFINES|C_INCLUDES|C_FLAGS) = (.*)$',(obj/'flags.make').read_text(),re.M))
args=shlex.split(' '.join(flags.values()))
link=shlex.split((obj/'link.txt').read_text())
src=code/'server/sv_snapshot.c'
snap=work/src.name
snap.write_text(src.read_text()+'\nint bench_snapshot(void){client_t *cl=&svs.clients[0]; SV_BuildClientSnapshot(cl); return cl->frames[cl->netchan.outgoingSequence & PACKET_MASK].num_entities;}\n')
for src in [snap,*[root/'benchmarks'/n for n in ('micro.c','micro_image.c','micro_sound.c')],*[code/'game'/n for n in ('bg_pmove.c','bg_slidemove.c','bg_misc.c')]]:
    o=work/(src.stem+'.o')
    sp.run([link[0],*args,'-std=gnu99','-I',code,'-iquote',code/'server','-c',src,'-o',o],check=True)
    if src==snap:link[link.index('CMakeFiles/quake3.dir/code/server/sv_snapshot.c.o')]=str(o)
    else:link.append(str(o))
link[link.index('-o')+1]=str(work/'libq3bench.dylib')
link.extend(['-dynamiclib','-install_name',str(work/'libq3bench.dylib')])
link[link.index('CMakeFiles/quake3.dir/code/server/sv_game.c.o')]=str(out/'sv_game.o')
sp.run(link,cwd=base,check=True)
with zipfile.ZipFile(base/'baseq3/pak0.pk3') as z:
    for ext in ['jpg','tga']:
        item=next(i for i in sorted(z.infolist(),key=lambda i:i.filename) if i.filename.startswith('textures/') and i.filename.lower().endswith('.'+ext) and i.file_size>8192)
        (work/('image.'+ext)).write_bytes(z.read(item))
        print(ext,item.filename,flush=True)
# Expose the private entry points only inside a benchmark copy.
copy=out/'micro-source'
shutil.copytree(root/'crates',copy/'crates',dirs_exist_ok=True)
for path in ['Cargo.toml','Cargo.lock']:shutil.copyfile(root/path,copy/path)
game=copy/'crates/q3-server/src/game.rs'
game.write_text(game.read_text().replace('(self.sv.time, self.com.milliseconds())','(self.sv.time, 1)'))
shutil.copyfile(root/'benchmarks/Cargo.micro.lock',work/'Cargo.lock')
for path,name in [('q3-server/src/client.rs','client_enter_world'),('q3-server/src/game.rs','game_client_connect'),('q3-sound/src/mix.rs','paint_channels'),('q3-server/src/snapshot.rs','build_client_snapshot')]:
    p=copy/'crates'/path
    s,n=re.subn(r'^    (?:pub\(crate\) )?fn '+name+r'\(', '    pub fn '+name+'(',p.read_text(),flags=re.M)
    assert n==1,name
    p.write_text(s)
deps=['shared','common','bg','sound','server','renderer']
manifest='''[package]
name="q3-micro"
version="0.1.0"
edition="2024"

[workspace]

[dependencies]
criterion={version="=0.5.1", default-features=false}
'''
for dep in deps: manifest+=f'q3-{dep}={{path="../micro-source/crates/q3-{dep}"}}\n'
manifest+='\n[[bench]]\nname="engine"\npath="engine.rs"\nharness=false\n'
(work/'Cargo.toml').write_text(manifest)
(work/'build.rs').write_text('fn main(){println!("cargo:rustc-link-search=native={}",env!("CARGO_MANIFEST_DIR"));println!("cargo:rustc-link-lib=dylib=q3bench");}')
shutil.copyfile(root/'crates/q3-common/benches/engine/operations.rs',work/'engine.rs')
sp.run(['cargo','bench','--no-run','--locked','--manifest-path',str(work/'Cargo.toml')],check=True)
