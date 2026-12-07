"""Build the baseq3 dylibs and an arm64-native copy of the C dispatcher.

The QVM still has 32-bit words. Only the two native modules use full-width
syscall slots. The game and cgame switch statements come from the C checkout.
"""
from pathlib import Path
import os, re, shlex, subprocess as sp
root=Path(__file__).resolve().parents[1]
out=root/'target/bench'
native=out/'native'
native.mkdir(exist_ok=True)
base=Path(os.environ.get('Q3_C_BUILD',root/'../Quake-III-Arena/build')).resolve()
code=base.parent/'code'
obj=base/'CMakeFiles/quake3.dir'
flags=dict(re.findall(r'^(C_DEFINES|C_INCLUDES|C_FLAGS) = (.*)$',(obj/'flags.make').read_text(),re.M))
args=shlex.split(' '.join(flags.values()))
link=shlex.split((obj/'link.txt').read_text())
cc=link[0]

def compile_copy(unit,src):
    original=code/(unit+'.c')
    dest=native/original.name
    dest.write_text(src,encoding='latin1')
    o=dest.with_suffix('.o')
    sp.run([cc,*args,'-iquote',original.parent,'-c',dest,'-o',o],check=True)
    link[link.index(f'CMakeFiles/quake3.dir/code/{unit}.c.o')]=str(o)

for module,directory,prefix,dispatch,unit in [('qagame','game','g','SV_GameSystemCalls','server/sv_game'),('cgame','cgame','cg','CL_CgameSystemCalls','client/cl_cgame')]:
    asm=code/directory/(directory+'.q3asm')
    files=[]
    for name in asm.read_text().splitlines()[1:]:
        name=name.strip().split('\\')[-1]
        if not name or name=='bg_lib':continue
        src=code/directory/(name+'.c')
        if not src.exists():src=code/'game'/(name+'.c')
        if name==prefix+'_syscalls':
            s=src.read_text(encoding='latin1')
            start=s.index('static int (QDECL *syscall)')
            end=s.index('int PASSFLOAT',start)
            bridge='extern int Bench'+dispatch+'(intptr_t *args);\nvoid dllEntry(void *p) {(void)p;}\n'
            s=s[:start]+bridge+s[end:]
            def convert(m):
                operands=m[1].split(',')
                return 'Bench'+dispatch+'((intptr_t[]){'+','.join('(intptr_t)('+v.strip()+')' for v in operands)+'})'
            s=re.sub(r'\bsyscall\(\s*([^;]+?)\s*\)(?=;)',convert,s)
            src=native/src.name
            src.write_text('#include <stdint.h>\n'+s)
        files.append(src)
    sp.run([cc,*args,'-fno-strict-aliasing','-fPIC','-dynamiclib','-undefined','dynamic_lookup','-iquote',code/directory,*files,'-o',native/(module+'arm64.dylib')],check=True)
    src=(out/(Path(unit).name+'.c')).read_text(encoding='latin1')
    start=src.index('int '+dispatch+'( int *args )')
    end=src.index('\n}',start)+2
    wide=src[start:end].replace(dispatch,'Bench'+dispatch).replace('int *args','intptr_t *args')
    compile_copy(unit,src+'\n#undef VMA\n#undef VMF\n#define VMA(i) ((void *)args[i])\n#define VMF(i) (*(float *)&args[i])\n'+wide+'\n')

# A variadic function and a fixed-arity function have different calling
# conventions on Apple Silicon. vmMain has thirteen fixed integer arguments.
vm=(code/'qcommon/vm.c').read_text(encoding='latin1')
start=vm.index('r = vm->entryPoint( callnum')
end=vm.index(';',start)
vm=vm[:start]+'r = ((int (*)('+','.join(['int']*13)+'))vm->entryPoint)(callnum,'+','.join('args['+str(i)+']' for i in range(12))+')'+vm[end:]
compile_copy('qcommon/vm',vm)
for unit in ['qcommon/cm_load','renderer/tr_bsp','server/sv_bot','server/sv_main','server/sv_init']:
    link[link.index('CMakeFiles/quake3.dir/code/'+unit+'.c.o')]=str(out/(Path(unit).name+'.o'))
link[link.index('-o')+1]=str(out/'C-native')
link.append('-Wl,-export_dynamic')
sp.run(link,cwd=base,check=True)
