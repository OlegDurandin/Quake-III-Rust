"""Build measurement-only copies. The C checkout and shipping Rust binaries are unchanged."""
from pathlib import Path
import subprocess as sp, shutil, re, shlex, os
root=Path(__file__).resolve().parents[1]
out=root/'target/bench'
work=out/'source'
work.mkdir(parents=True,exist_ok=True)
for f in ['Cargo.toml','Cargo.lock']:
 shutil.copy(root/f,work/f)
shutil.copytree(root/'crates',work/'crates',dirs_exist_ok=True)
def patch(path,old,new):
 p=work/'crates'/path
 s=p.read_text()
 assert s.count(old)==1,(path,old)
 p.write_text(s.replace(old,new))
common=work/'crates/q3-common/src/lib.rs'
with common.open('a') as f:f.write('''
pub mod probe {
    use std::time::Instant;
    pub struct Span(pub &'static str,pub Instant);
    impl Drop for Span {
        fn drop(&mut self){if enabled() {eprintln!("PERF {} {}",self.0,self.1.elapsed().as_nanos());}}
    }
    fn enabled()->bool {static ON:std::sync::OnceLock<bool>=std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var_os("Q3_BENCH_SPANS").is_some())}
    pub fn span(name:&'static str)->Span{Span(name,Instant::now())}
    pub fn tick(){static START:std::sync::OnceLock<Instant>=std::sync::OnceLock::new();
        eprintln!("PERF tick {}",START.get_or_init(Instant::now).elapsed().as_nanos());}
}
''')
for path,name,label in [('q3-server/src/game.rs','game_run_frame','game'),('q3-server/src/game.rs','game_bot_start_frame','bot'),('q3-common/src/cm/mod.rs','load_map','cm'),('q3-renderer/src/tr_bsp.rs','re_load_world_map','world'),('q3-client/src/cgame.rs','cgame_rendering','cgame')]:
 p=work/'crates'/path;s=p.read_text();i=s.index(' {',s.index('fn '+name+'('))+2
 pre='crate' if path.startswith('q3-common') else 'q3_common'
 p.write_text(s[:i]+f'\n let _span={pre}::probe::span("{label}");\n'+s[i:])
p='q3-client/src/cgame.rs'
patch(p,'self.call_cgame(&args)?;\n        Ok(())','self.call_cgame(&args)?;\n        if self.cl.cls.state == ConnState::Active && std::env::var_os("Q3_BENCH_LOAD").is_some() { eprintln!("PERF active"); }\n        Ok(())')
patch(p,'self.cl.clc.time_demo_frames += 1;', 'q3_common::probe::tick(); self.cl.clc.time_demo_frames += 1;')
patch(p,'self.call_cgame(&args)?;\n\n        // we will send','{let _span=q3_common::probe::span("init");self.call_cgame(&args)?;}\n\n        // we will send')
calls=['CG_R_REGISTERMODEL','CG_R_REGISTERSKIN','CG_R_REGISTERSHADER','CG_R_REGISTERSHADERNOMIP','CG_R_REGISTERFONT','CG_S_REGISTERSOUND']
patch(p,'let common = match a.num() {','let _scope=matches!(a.num(), '+' | '.join(calls)+').then(|| q3_common::probe::span("resource"));\n        let common = match a.num() {')
# Confirm the module selected by the factory, even with developer logging disabled.
for branch, marker in [('return Ok(Some(Module::Native(factory())));', 'native'),
                       ('Ok(Some(Module::Qvm(Vm::load(K::NAME, &image)?)))', 'qvm')]:
    patch('q3-client/src/modules.rs', branch,
          f'eprintln!("PERF module {{}} {marker}", K::NAME);\n        ' + branch)
patch('q3-server/src/game.rs','(self.sv.time, self.com.milliseconds())','(self.sv.time, 1)')
base=Path(os.environ.get('Q3_C_BUILD',root/'../Quake-III-Arena/build')).resolve()
obj=base/'CMakeFiles/quake3.dir'
flags=dict(re.findall(r'^(C_DEFINES|C_INCLUDES|C_FLAGS) = (.*)$',(obj/'flags.make').read_text(),re.M))
link=shlex.split((obj/'link.txt').read_text())
header='''
#include <time.h>
#include <stdlib.h>
#include <stdio.h>
typedef struct { const char *name; unsigned long long start; } PerfSpan;
static unsigned long long pn(void) {return clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);}
static void done(PerfSpan *s){static int enabled=-1; if(enabled<0) enabled=getenv("Q3_BENCH_SPANS")!=NULL; if(enabled && s->name) fprintf(stderr,"PERF %s %llu\\n",s->name,pn()-s->start);}
#define SPAN(label) PerfSpan span __attribute__((cleanup(done)))={label,pn()}
'''
for name in ['client/cl_cgame','qcommon/cm_load','renderer/tr_bsp','server/sv_init','server/sv_main','server/sv_bot','server/sv_game']:
 source=base.parent/'code'/(name+'.c');s=source.read_text(encoding='latin1')
 changes={
 'cl_cgame':[('VM_Call( cgvm, CG_DRAW_ACTIVE_FRAME, cl.serverTime, stereo, clc.demoplaying );','{SPAN("cgame"); VM_Call( cgvm, CG_DRAW_ACTIVE_FRAME, cl.serverTime, stereo, clc.demoplaying ); if(cls.state==CA_ACTIVE && getenv("Q3_BENCH_LOAD")) fprintf(stderr,"PERF active\\n");}'),('clc.timeDemoFrames++;','fprintf(stderr,"PERF tick %llu\\n",pn()); clc.timeDemoFrames++;'),('VM_Call( cgvm, CG_INIT, clc.serverMessageSequence, clc.lastExecutedServerCommand, clc.clientNum );','{SPAN("init"); VM_Call( cgvm, CG_INIT, clc.serverMessageSequence, clc.lastExecutedServerCommand, clc.clientNum );}'),('int CL_CgameSystemCalls( int *args ) {','int CL_CgameSystemCalls( int *args ) { PerfSpan span __attribute__((cleanup(done)))={0,0};switch(args[0]){'+''.join('case '+c+':' for c in calls)+'span.name="resource";span.start=pn();break;}')],
 'sv_init':[('srand(Com_Milliseconds());','srand(1);')],
 'cm_load':[('int *checksum ) {\n','int *checksum ) {\nSPAN("cm");')],
 'tr_bsp':[('void RE_LoadWorldMap( const char *name ) {','void RE_LoadWorldMap( const char *name ) {SPAN("world");')],
 'sv_main':[('VM_Call( gvm, GAME_RUN_FRAME, svs.time );','{SPAN("game"); VM_Call( gvm, GAME_RUN_FRAME, svs.time );}')],
 'sv_bot':[('VM_Call( gvm, BOTAI_START_FRAME, time );','{SPAN("bot"); VM_Call( gvm, BOTAI_START_FRAME, time );}')],
 'sv_game':[('GAME_INIT, svs.time, Com_Milliseconds(), restart','GAME_INIT, svs.time, 1, restart')]}[source.stem]
 for old,new in changes:
  assert s.count(old)==1,(name,old);s=s.replace(old,new)
 dest=out/source.name;dest.write_text(header+s,encoding='latin1');o=dest.with_suffix('.o')
 sp.run([link[0],*shlex.split(' '.join(flags.values())),'-iquote',source.parent,'-c',dest,'-o',o],check=True)
 link[link.index(f'CMakeFiles/quake3.dir/code/{name}.c.o')]=str(o)
link[link.index('-o')+1]=str(out/'C');sp.run(link,cwd=base,check=True)
sp.run(['cargo','build','--locked','--release','-p','quake3','--bin','quake3'],cwd=work,env={**os.environ,'CARGO_TARGET_DIR':str(out/'build')},check=True)
