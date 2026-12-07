"""List audit leads and look up functions in the unmodified GPL source tree."""
from pathlib import Path
import collections, csv, re, subprocess as sp, sys
root=Path(__file__).resolve().parents[1]
croot=root.parent/'Quake-III-Arena'
rev='dbe4ddb'
out=root/'target/bench/audit'
out.mkdir(parents=True,exist_ok=True)
terms=re.compile(r'ioq3[ -]fix|\bcrash(?:es)?\b|reads? (?:one )?past|loops? forever|infinite loop|uninitiali[sz]ed|out[- ]of[- ]bounds|\bnull\b|dangling|off.by.one|one past|\boverflows?\b|divide by zero|division by zero|use.after.free',re.I)
def candidates():
    rows=[]
    for p in sorted((root/'crates').rglob('*.rs')):
        if 'benches' in p.parts:continue
        for n,line in enumerate(p.read_text().splitlines(),1):
            # Search comments rather than treating Rust enum variants such as
            # ConnState::Uninitialized or Option::None as reports of defects.
            pos=line.find('//')
            if pos<0:continue
            comment=line[pos:]
            if terms.search(comment):rows.append((str(p.relative_to(root)),n,comment.strip()))
    with (out/'annotations.tsv').open('w') as f:
        csv.writer(f,delimiter='\t').writerows([('file','line','comment'),*rows])
    print(len(rows),'candidate lines;',sum('ioq3 fix' in r[2].lower() for r in rows),'with ioq3 fix')

def body(path,name):
    text=sp.check_output(['git','-C',str(croot),'show',rev+':code/'+path]).decode('latin1')
    pattern=r'(?m)^[ \t]*(?:(?:static|const|ID_INLINE|unsigned|long|struct|void|signed|QDECL|int|float|char|\w+)\s*[*\s]+)+'+re.escape(name)+r'\s*\([^;{}]*?\)\s*\{'
    m=re.search(pattern,text)
    if not m:raise ValueError((path,name))
    start=text.index('{',m.start(),m.end())
    clean=re.sub(r'//[^\n]*|/\*[\s\S]*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'',lambda m:' '*(len(m[0])),text[start:])
    depth=0
    for i,c in enumerate(clean):
        if c=='{':depth+=1
        if c=='}':
            depth-=1
            if depth==0:break
    first=text[:start].count('\n')+1
    return first,text[m.start():start+i+1]
if __name__=='__main__':
    candidates()
    for arg in sys.argv[1:]:
        filename,name=arg.split(':')
        l,s=body(filename,name)
        print(filename,l,name,s)
