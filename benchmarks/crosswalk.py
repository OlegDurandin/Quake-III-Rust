"""Index source comments against identifiers present in the GPL C tree.

A matched identifier is a navigation aid, not confirmation of a bug.
"""
import csv, io, re, subprocess as sp, tarfile
from bisect import bisect_right
from collections import defaultdict
from pathlib import Path
from audit import candidates, croot, out, rev, root

def norm(s):return re.sub(r'[^a-z0-9]','',s.lower())
def main():
    candidates()
    names=defaultdict(list)
    clean=re.compile(r'/\*[\s\S]*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"')
    def space(m):return re.sub(r'[^\n]',' ',m[0])
    with sp.Popen(['git','-C',str(croot),'archive',rev,'code'],stdout=sp.PIPE) as archive:
        with tarfile.open(fileobj=archive.stdout,mode='r|') as tar:
            for file in tar:
                if not file.name.endswith('.c'):continue
                src=clean.sub(space,tar.extractfile(file).read().decode('latin1'))
                for m in re.finditer(r'\b(\w+)\s*\([^;{}]*?\)\s*\{',src):
                    name=m[1]
                    if name in ('if','for','switch','while'):continue
                    names[norm(name)].append((name,file.name,src.count('\n',0,m.start())+1))
        if archive.wait()!=0:raise RuntimeError('git archive failed')
    with (out/'annotations.tsv').open() as f:raw=list(csv.DictReader(f,delimiter='\t'))
    review=[]
    for path in dict.fromkeys(r['file'] for r in raw):
        lines=(root/path).read_text().splitlines()
        fns=[]
        for i,s in enumerate(lines):
            m=re.search(r'\bfn (\w+)\s*[<(]',s)
            if not m:continue
            j=i
            while j and (lines[j-1].lstrip().startswith(('///','#[','//')) or not lines[j-1].strip()):j-=1
            fns.append((j+1,i+1,m[1]))
        for row in (r for r in raw if r['file']==path):
            i=int(row['line'])
            idx=bisect_right([fn[0] for fn in fns],i)-1
            fn=fns[idx] if idx>=0 else (i,i,'')
            docs=' '.join(lines[fn[0]-1:fn[1]-1])
            poss=re.findall(r'`([A-Za-z_]\w+)`',row['comment']+' '+docs)
            poss+=[fn[2]]
            matches=[]
            for n in poss:
                if norm(n) in names:
                    matches=names[norm(n)];break
            headers='; '.join(f'{a} {b}:{c}' for a,b,c in matches)
            review.append([path,i,fn[2],headers,row['comment']])
    with (root/'benchmarks/findings.tsv').open() as f:
        findings=list(csv.DictReader(f,delimiter='\t'))
    with (out/'source-index.tsv').open('w') as f:
        writer=csv.writer(f,delimiter='\t')
        writer.writerow(['Rust','line','nearby Rust function','candidate GPL definitions','comment','related verified functions'])
        for row in review:
            related={r['C function'] for r in findings if row[0]=='crates/'+r['Rust file']
                     and r['C function']+' code/'+r['C file']+':' in row[3]}
            writer.writerow([*row,', '.join(sorted(related))])
    print('candidate definitions matched',sum(bool(row[3]) for row in review),'/',len(review))
if __name__=='__main__':main()
