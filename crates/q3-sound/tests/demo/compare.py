"""Relink the macOS C reference with a clocked SDL DMA sink; compare with demo_mix."""
import argparse
from pathlib import Path
import csv
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import wave

import numpy as np


def reference(base, work, ioq3):
    obj = base / "CMakeFiles/quake3.dir"
    flags = dict(re.findall(r"^(C_DEFINES|C_INCLUDES|C_FLAGS) = (.*)$",
                            (obj/"flags.make").read_text(), re.M))
    link = shlex.split((obj/"link.txt").read_text())
    for name in ("client/cl_main", "client/snd_dma", "client/snd_mem", "sdl/sdl_snd"):
        source = base.parent / f"code/{name}.c"
        contents = source.read_text(encoding="latin-1")
        if name == "client/cl_main":
            key = "void CL_Frame ( int msec ) {"
            assert contents.count(key) == 1
            contents = contents.replace(key, key+"\n if (clc.demoplaying) ParityTick();")
        elif name == "sdl/sdl_snd":
            key = "SDL_PauseAudioDevice( snd_device, 0 );"
            assert contents.count(key) == 1
            contents = contents.replace(key, "/* advanced synchronously by ParityTick */")
            contents += """
static int parityMs;
int ParityMilliseconds(void) { return parityMs; }
void ParityTick(void) {
    static FILE *out;
    unsigned char block[4412];
    int start = parityMs * 22050LL / 1000;
    int frames;
    parityMs += 50;
    frames = parityMs * 22050LL / 1000 - start;
    if (!out) out = fopen(getenv("Q3_DEMO_PCM"), "wb");
    if (!out || dma.speed != 22050 || dma.channels != 2 || dma.samplebits != 16)
        exit(2);
    SNDDMA_AudioCallback(NULL, block, frames*4);
    if (fwrite(block, 4, frames, out) != frames || fflush(out)) exit(3);
}
"""
        else:
            assert "Com_Milliseconds()" in contents
            contents = contents.replace("Com_Milliseconds()", "ParityMilliseconds()")
        if name == "client/snd_dma" and ioq3:
            # Isolated ioquake3 changes for attribution. Never used in the retail measurement.
            for old, new in (("ch[i].", "ch->"),
                             ("= lenb/(lena*100);", "= fminf(50.0f, lenb/(lena*100));"),
                             ("intVolume = 256 * volume;", "intVolume = 256 * volume * s_volume->value;"),
                             ("(musicVolume + (s_musicVolume->value * 2))/4.0f", "s_musicVolume->value")):
                assert old in contents
                contents = contents.replace(old, new)
        copy = work/source.name
        copy.write_text(contents, encoding="latin-1")
        output = work/(source.stem+".o")
        subprocess.run([link[0], *shlex.split(" ".join(flags.values())),
                        "-iquote", source.parent, "-c", copy, "-o", output], check=True)
        link[link.index(f"CMakeFiles/quake3.dir/code/{name}.c.o")] = str(output)
    binary = work/"quake3-pcm"
    link[link.index("-o")+1] = str(binary)
    subprocess.run(link,cwd=base,check=True)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("base","rust","out"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("demos", nargs="+",type=Path)
    parser.add_argument("--music", default="0.25", help="s_musicvolume (use 0 for an effects-only control)")
    parser.add_argument("--ioq3-control",action="store_true",help="apply the documented music gain, doppler cap and duplicate-channel fixes to the C control")
    p = parser.parse_args()
    base, rust, out = [x.resolve() for x in (p.base,p.rust,p.out)]
    out.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory() as work, (out/"audio.tsv").open("w") as table:
        writer=csv.writer(table, delimiter="\t")
        writer.writerow(["demo","C_pairs","Rust_pairs","equal_stereo_pairs","RMSE","first_different_pair"])
        c = reference(base, Path(work), p.ioq3_control)
        for demo in p.demos:
            streams=[]
            for mode in ("C","Rust"):
                home=Path(work)/demo.stem/mode
                game=home/"baseq3"
                (game/"demos").mkdir(parents=True)
                name=demo.name
                if demo.is_file():
                    shutil.copy(demo,game/"demos"/name)
                elif name != "four.dm_68":
                    raise FileNotFoundError(demo)
                raw=out/f"{demo.stem}-{mode}.raw"
                args=[rust,base,home,name,raw,p.music]
                if mode=="C":
                    args=[c]
                    for k,v in {"fs_basepath":base,"fs_homepath":home,"vm_cgame":2,"vm_ui":2,
                                "r_fullscreen":0,"r_mode":3,"s_khz":22,"s_volume":0.8,
                                "s_musicvolume":p.music,"com_introplayed":1,"timedemo":1,"fixedtime":50,
                                "nextdemo":"quit"}.items():
                        args.extend(["+set",k,str(v)])
                    args.extend(["+demo",name])
                with (out/f"{demo.stem}-{mode}.log").open("wb") as log:
                    subprocess.run(args,cwd=home, stdout=log,stderr=subprocess.STDOUT,check=True,
                                   timeout=160,env={**os.environ,"SDL_AUDIODRIVER":"dummy","Q3_DEMO_PCM":str(raw)})
                data=raw.read_bytes()
                if not any(data):
                    raise RuntimeError(f"silent capture: {raw}")
                with wave.open(str(raw.with_suffix(".wav")),"wb") as wav:
                    wav.setparams((2,2,22050,0,"NONE","not compressed"))
                    wav.writeframes(data)
                streams.append(np.frombuffer(data,dtype="<i2").reshape(-1,2))
                raw.unlink()
            a,b=streams
            if len(a) != len(b):
                raise RuntimeError(f"{demo}: C produced {len(a)} stereo pairs, Rust {len(b)}")
            n = len(a)
            diff = a.astype(float) - b
            mismatches=np.flatnonzero(np.any(diff!=0,axis=1))
            writer.writerow([demo.name,len(a),len(b),n-len(mismatches),
                            f"{np.sqrt(np.mean(diff**2)):.6f}",int(mismatches[0]) if len(mismatches) else "-"])
            table.flush()


if __name__=="__main__":
    main()
