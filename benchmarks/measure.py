"""Interleaved release runs. Every launch gets a private home and a persistent log."""
from pathlib import Path
import argparse, csv, ctypes, json, math, os, re, shutil, statistics as stats
import subprocess as sp
import tempfile
import time

root=Path(__file__).resolve().parents[1]
out=root/'target/bench'
base=Path(os.environ.get('Q3_C_BUILD',root/'../Quake-III-Arena/build')).resolve()
fixtures=root/'crates/q3-renderer/tests/demo/fixtures'
raw=Path(os.environ.get('Q3_BENCH_RUN',out)).resolve()
raw.mkdir(exist_ok=True,parents=True)
engines={'C':out/'C','Rust':out/'build/release/quake3'}
bots='Sarge Visor Major Hunter Slash Ranger Doom Xaero'.split()

def hardware():
    cg=ctypes.CDLL('/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics')
    display=cg.CGMainDisplayID()
    cg.CGDisplayCopyDisplayMode.restype=ctypes.c_void_p
    mode=cg.CGDisplayCopyDisplayMode(display)
    if not mode: raise RuntimeError('No active main display')
    dimensions=[]
    for axis in ['Width','Height']:
        fn=getattr(cg,'CGDisplayModeGetPixel'+axis)
        fn.argtypes=[ctypes.c_void_p]
        fn.restype=ctypes.c_size_t
        dimensions.append(fn(mode))
    return tuple(dimensions)

def run(engine,case,rep,options,commands,demo=None,spans=False,baseline=None):
    key=f'{case}-{engine}-{rep:02d}'
    directory = raw / 'before' if baseline else raw
    dest=directory/(key+'.json')
    opts=dict(fs_basepath=base,dedicated=0,vm_ui=2,vm_cgame=2,vm_game=2,sv_pure=0,r_fullscreen=0,r_mode=3,r_gamma=1,r_picmip=1,r_swapInterval=0,s_khz=22,com_introplayed=1,com_maxfps=0,fixedtime=50,net_ip='127.0.0.1',net_port=0,sv_master1='',sv_master2='',cl_motd=0,g_log='',in_mouse=0)
    opts.update(options)
    shipped = case.startswith('shipped-')
    if shipped:
        for key_name in ['vm_game', 'vm_cgame', 'vm_ui']:
            if key_name not in options:
                opts.pop(key_name)
    if rep == 1 and (engine == 'C' or shipped):
        inputs = directory / 'inputs'
        inputs.mkdir(exist_ok=True)
        (inputs / (case+('-'+engine if shipped else '')+'.json')).write_text(json.dumps(
            {'cvars': opts, 'commands': commands, 'demo': demo, 'seed': 1},
            default=str, indent=2) + '\n')
    if dest.exists(): return
    power=sp.check_output(['pmset','-g','batt'],text=True)
    if 'AC Power' not in power: raise RuntimeError('AC power required, reconnect charger and resume')
    with tempfile.TemporaryDirectory() as h:
        game=Path(h)/'baseq3'
        game.mkdir()
        opts['fs_homepath']=h
        if demo and demo!='four':
            (game/'demos').mkdir()
            shutil.copyfile(fixtures/(demo+'.dm_68'),game/'demos'/(demo+'.dm_68'))
        if not shipped:
            for dll in (out/'native').glob('*.dylib'): (game/dll.name).symlink_to(dll)
        (game/'bench.cfg').write_text('\n'.join(commands)+'\n')
        native=(case.startswith('cgame') or case.startswith('server') and options.get('vm_game')==0)
        exe=out/'C-native' if engine=='C' and native else engines[engine]
        args=['/usr/bin/time','-l',baseline or exe]
        for k,v in opts.items():args.extend(['+set',k,str(v)])
        log=directory/(key+'.log')
        with log.open('wb') as f:
            kwargs=dict(cwd=base,stderr=sp.STDOUT,env={**os.environ,**({'Q3_BENCH_SPANS':'1'} if spans else {}),**({'Q3_BENCH_LOAD':'1'} if case.startswith('load') else {})})
            if case.startswith('load'):
                start=time.monotonic_ns()
                first=None
                with sp.Popen(args+['+exec','bench.cfg'],stdout=sp.PIPE,**kwargs) as process:
                    for line in process.stdout:
                        if first is None and line.startswith(b'PERF active'):first=(time.monotonic_ns()-start)/1e6
                        f.write(line)
                    if process.wait()!=0 or first is None:raise RuntimeError(key)
            else:
                rc=sp.run(args+['+exec','bench.cfg'],stdout=f,timeout=140,**kwargs).returncode
                if rc and case.startswith('server'):
                    dest.write_text(json.dumps(dict(engine=engine,case=case,trial=rep,exit_code=rc))+'\n')
                    print(key,'failed',rc,flush=True)
                    return
                if rc:raise RuntimeError((key,rc))
    s=log.read_text(errors='replace')
    result={'engine':engine,'case':case,'trial':rep,'rss_MiB':int(re.search(r'(\d+)\s+maximum resident set size',s)[1])/1048576}
    if case.startswith(('render','cgame')) or shipped:
        ticks=list(map(int,re.findall(r'^PERF tick (\d+)',s,re.M)))
        if len(ticks)<100 or (demo=='four' and len(ticks)!=1260):raise ValueError((key,len(ticks)))
        ms=[(b-a)/1e6 for a,b in zip(ticks,ticks[1:])]
        def low(p):return 1000/stats.mean(sorted(ms,reverse=True)[:math.ceil(len(ms)*p)])
        result.update(frames=len(ticks),FPS=1000/stats.mean(ms),low1=low(.01),low01=low(.001),worst_ms=max(ms))
        modes=re.findall(r'MODE:.*?, (\d+) x (\d+)',s)
        result['size']='x'.join(modes[-1])
        if (case.startswith('render') or shipped) and result['size']!=case.split('-')[2]:raise ValueError((key,result['size']))
        if (case.startswith('render') or shipped) and 'rendering primitives: single glDrawElements' not in s:raise ValueError(key)
    if shipped:
        expected = 'native' if case.endswith('-native') else 'qvm'
        for module in ('ui', 'cgame'):
            if engine == 'Rust':
                loaded = re.findall(r'^PERF module '+module+r' (\w+)$',s,re.M)
            else:
                loaded = re.findall(r'^Loading vm file vm/'+module+r'\.(qvm)\.',s,re.M)
            if set(loaded) != {expected}:
                raise ValueError((key, module, expected, loaded))
        if len(ticks) != {'four':1260,'q3dm6':357,'q3ctf2':357}[demo]:
            raise ValueError((key, 'incomplete demo'))
        result['module'] = expected
    if native and engine=='C':
        dll='qagamearm64.dylib' if case.startswith('server') else 'cgamearm64.dylib'
        if not re.search(r'Sys_LoadDll\([^\n]*'+dll+r'\): succeeded',s):raise ValueError((key,'native module not loaded'))
    if spans:
        spans_by_name={}
        for name,val in re.findall(r'^PERF (\w+) (\d+)',s,re.M):
            spans_by_name.setdefault(name,[]).append(int(val)/1e6)
        if case.startswith('server'):
            blocks=s.split('map: '+case.split('-')[1]+'\n')[1:]
            counts=[len(re.findall(r'^\s*\d+\s+-?\d+\s+\d+\s+\S+.*\bbot\b',b,re.M)) for b in blocks]
            if not counts or any(n!=options['sv_maxclients'] for n in counts):
                issues=re.findall(r'^.*(?:G_Alloc: failed|Server command overflow|ERROR:).*$',s,re.M)
                dest.write_text(json.dumps(dict(engine=engine,case=case,trial=rep,bot_counts=counts,failure=issues[0][:180] if issues else 'bot count'))+'\n')
                print(key,'incomplete server',counts,flush=True)
                return
            post=blocks[0]
            for name in ['game','bot']:
                v=[int(x)/1e6 for x in re.findall(r"^PERF "+name+r" (\d+)",post,re.M)]
                if len(v)<200:raise ValueError((key,name,len(v)))
                result[name+'_ms']=stats.mean(v[:200])
        elif case.startswith('load'):
            result['first_frame_ms']=first
            for name in ['cm','world','init']:result[name+'_ms']=spans_by_name[name][0]
            result['resource_ms']=sum(int(x)/1e6 for x in re.findall(r'^PERF resource (\d+)',s.split('PERF init ')[0],re.M))
        else:result['cgame_ms']=stats.mean(spans_by_name['cgame'][-len(ticks):])
    dest.write_text(json.dumps(result)+'\n')
    print(key,flush=True)

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('suites',nargs='*',default=['render','load','server','cgame'])
    parser.add_argument('--trials',type=int,default=10)
    args=parser.parse_args()
    baseline = os.environ.get('Q3_SHIPPED_BASELINE') if 'shipped' in args.suites else None
    if 'shipped' in args.suites and not baseline and (raw/'before/binary.sha256').exists():
        raise RuntimeError('Set Q3_SHIPPED_BASELINE to resume this paired run')
    if baseline:
        import hashlib
        baseline = Path(baseline).resolve()
        directory = raw / 'before'
        directory.mkdir(exist_ok=True)
        provenance = directory / 'binary.sha256'
        digest = hashlib.sha256(baseline.read_bytes()).hexdigest() + '\n'
        if provenance.exists() and provenance.read_text() != digest:
            raise RuntimeError('Baseline binary changed; choose a fresh Q3_BENCH_RUN')
        provenance.write_text(digest)
    retina=hardware()
    env={k:sp.check_output(v,text=True).strip() for k,v in {'macOS':['sw_vers'],'rustc':['rustc','-Vv'],'clang':['clang','--version'],'model':['sysctl','-n','hw.model'],'cpu':['sysctl','-n','machdep.cpu.brand_string'],'power':['pmset','-g','batt']}.items()}
    env.update(retina=list(retina))
    metadata = raw / 'environment.json'
    if metadata.exists():
        previous = json.loads(metadata.read_text())
        if any(previous.get(k) != env[k] for k in env if k != 'power'):
            raise RuntimeError('Toolchain, OS or display changed; choose a fresh Q3_BENCH_RUN')
    else:
        metadata.write_text(json.dumps(env,indent=2))
    for rep in range(1,args.trials+1):
        order=list(engines) if rep%2 else list(reversed(engines))
        if 'shipped' in args.suites:
            arms = [('C','qvm',{}), ('Rust','native',{}), ('Rust','qvm',{'vm_ui':2,'vm_cgame':2})]
            # Balance position and alternate the direction of the three-way comparison.
            offset = (rep - 1) % 3
            arms = arms[offset:] + arms[:offset]
            if rep % 2 == 0:
                arms.reverse()
            for demo in ['four','q3dm6','q3ctf2']:
                for w,h in [(1280,960),(1920,1080),retina]:
                    for engine,mode,vm in arms:
                        binaries = [None]
                        if baseline and mode == 'native':
                            binaries = [baseline, None] if rep % 2 else [None, baseline]
                        for before in binaries:
                            run(engine,f'shipped-{demo}-{w}x{h}-{mode}',rep,
                                dict(r_mode=-1,r_customwidth=w//2,r_customheight=h//2,
                                     timedemo=1,nextdemo='quit',**vm),['demo '+demo],demo,
                                baseline=before)
        if 'render' in args.suites:
            for demo in ['four','q3dm6','q3ctf2']:
                for w,h in [(1280,960),(1920,1080),retina]:
                    for prim in [0,2]:
                        for engine in order:
                            run(engine,f'render-{demo}-{w}x{h}-{prim}',rep,dict(r_mode=-1,r_customwidth=w//2,r_customheight=h//2,r_primitives=prim,timedemo=1,nextdemo='quit'),['demo '+demo],demo)
        if 'load' in args.suites:
            for m in ['q3dm17','q3ctf1','q3dm6']:
                for engine in order:run(engine,'load-'+m,rep,{},['map '+m,'wait 120','quit'],spans=True)
        if 'server' in args.suites:
            for m in ['q3dm17','q3dm6','q3ctf1']:
                for n in [8,32]:
                    for vm in [0,2]:
                        for engine in order:
                            opts=dict(dedicated=1,vm_game=vm,sv_maxclients=n,g_gametype=4 if m=='q3ctf1' else 0,timelimit=0,fraglimit=0,sv_fps=20)
                            commands=['map '+m,'wait 10']
                            for i in range(n):
                                team=('red' if i%2 else 'blue') if m=='q3ctf1' else 'free'
                                commands.append(f'addbot {bots[i%8]} 4 {team} 0')
                                if n==32 and i%4==3:commands.append('wait 4')
                            commands+=['wait 30','status','wait 205','status','quit']
                            run(engine,f'server-{m}-{n}-{vm}',rep,opts,commands,spans=True)
        if 'cgame' in args.suites:
            for demo in ['four','q3dm6','q3ctf2']:
                for engine in order:run(engine,'cgame-'+demo,rep,dict(vm_cgame=0,timedemo=1,nextdemo='quit'),['demo '+demo],demo,True)
if __name__=='__main__':main()
