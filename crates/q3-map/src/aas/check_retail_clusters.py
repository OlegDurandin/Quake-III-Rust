"""Reproduce the q3ctf1 pak0 face-flood comparison with the local GPL build."""
import struct
import subprocess
import tempfile
import zipfile
from pathlib import Path


def cluster_counts(aas):
    # AAS v5 XORs the checksum and lump directory starting after the version.
    header = bytes(b ^ ((i * 119) & 255) for i, b in enumerate(aas[8:124]))
    def records(index, size):
        _, length = struct.unpack_from("<ii", header, 4 + 8 * index)
        return length // size
    return records(11, 20), records(13, 16)


def build_variant(root, build, work, source, body, object_name, name):
    """Relink bspc with exactly one replacement object."""
    patched = work / source.name
    patched.write_text(body)
    obj = work / object_name
    subprocess.run(["clang", "-O2", "-w", "-std=gnu89", "-DBSPC", "-DLINUX",
                    "-Dstricmp=strcasecmp", "-Wno-implicit-function-declaration",
                    "-Wno-int-conversion", "-include", root / "maps/tools/compat.h",
                    "-I", build / "shim", "-I", source.parent, "-c", patched,
                    "-o", obj], check=True)
    objects = sorted((build / "obj/bspc").glob("*.o"))
    assert any(p.name == obj.name for p in objects)
    tool = work / name
    subprocess.run(["clang", "-o", tool, *[obj if p.name == obj.name else p for p in objects],
                    "-lm", "-lpthread"], check=True, capture_output=True)
    return tool


def check_rebuilt_maps(root, build, pak, work):
    """Compare maps for which the stock GPL ancestor check aborts."""
    rust = root / "target/release/bspc"
    source = build / "src/code/bspc/brushbsp.c"
    if not rust.is_file() or not source.is_file():
        return
    body = source.read_text()
    changes = [
        ("void CheckPlaneAgainstParents", "int CheckPlaneAgainstParents"),
        ('if (p->planenum == pnum) Error("Tried parent");', "if (p->planenum == pnum) return 0;"),
        ("} //end of the function CheckPlaneAgainstParants",
         "return 1;\n} //end of the function CheckPlaneAgainstParants"),
        ("CheckPlaneAgainstParents (pnum, node);",
         "if (!CheckPlaneAgainstParents (pnum, node)) continue;"),
    ]
    for old, new in changes:
        assert body.count(old) == 1
        body = body.replace(old, new)
    reference = build_variant(root, build, work, source, body, "brushbsp_c.o", "bspc-parent")
    with zipfile.ZipFile(pak) as archive:
        for name in ("q3dm1", "q3dm6", "q3ctf1"):
            entry = f"maps/{name}.bsp"
            if entry not in archive.namelist():
                continue
            bsp = work / f"{name}.bsp"
            bsp.write_bytes(archive.read(entry))
            outputs = []
            for tool in (reference, rust):
                dest = work / (tool.name + ".out")
                dest.mkdir(exist_ok=True)
                subprocess.run([tool, "-threads", "1", "-output", ".", "-bsp2aas", "../" + bsp.name],
                               cwd=dest, stdout=subprocess.DEVNULL, check=True)
                outputs.append((dest / f"{name}.aas").read_bytes())
            assert outputs[0] == outputs[1], name
            print(f"{name}: diagnostic C and Rust match in all {len(outputs[0])} bytes")


def main():
    root = Path(__file__).resolve().parents[4]
    build = root / "target/map-tools"
    pak = root.parent / "Quake-III-Arena/build/baseq3/pak0.pk3"
    source = build / "src/code/botlib/be_aas_cluster.c"
    objects = sorted((build / "obj/bspc").glob("*.o"))
    stock = build / "bin/bspc"
    if not (stock.is_file() and source.is_file() and pak.is_file() and objects):
        return
    with tempfile.TemporaryDirectory(dir=root / "target", prefix="aas-ctf-") as tmp:
        work = Path(tmp)
        with zipfile.ZipFile(pak) as archive:
            if not {"maps/q3ctf1.aas", "maps/q3ctf1.bsp"} <= set(archive.namelist()):
                return
            retail = archive.read("maps/q3ctf1.aas")
            (work / "q3ctf1.bsp").write_bytes(archive.read("maps/q3ctf1.bsp"))

        source_text = source.read_text()
        default = "int nofaceflood = qtrue;"
        assert source_text.count(default) == 1
        face = build_variant(root, build, work, source,
                             source_text.replace(default, "int nofaceflood = qfalse;"),
                             "___botlib_be_aas_cluster_c.o", "bspc-face")
        out = work / "q3ctf1.aas"
        for tool, expected in [(stock, (8, 7)), (face, (37, 8))]:
            out.write_bytes(retail)
            subprocess.run([tool, "-threads", "1", "-output", ".", "-cluster", "q3ctf1.bsp"],
                           cwd=work, check=True, stdout=subprocess.DEVNULL)
            data = out.read_bytes()
            assert cluster_counts(data) == expected
            if tool == face:
                assert data == retail
        check_rebuilt_maps(root, build, pak, work)
        print("q3ctf1 pak0: GPL 8 portals / 7 clusters; face flood 37 / 8, byte-identical")


if __name__ == "__main__":
    main()
