//! Portal visibility, from q3map/vis.c and visflow.c.
use crate::bsp::fp::{cross, dot, vector_length, vector_normalize};
use crate::{Error, Result, Vec3, bspfile::BspFile, threads::Threads};
use std::{path::Path, sync::OnceLock};
mod flow;
mod merge;
#[cfg(all(test, unix))]
pub(crate) mod tests;

#[derive(Clone, Copy)]
struct Plane {
    n: Vec3,
    d: f32,
}
impl Plane {
    fn distance(self, p: Vec3) -> f32 {
        dot(p, self.n) - self.d
    }
    fn flipped(self) -> Self {
        Self {
            n: -self.n,
            d: -self.d,
        }
    }
}
/// `PlaneFromWinding`.
fn plane(w: &[Vec3]) -> Plane {
    let n = vector_normalize(cross(w[0] - w[1], w[2] - w[1])).0;
    Plane { n, d: dot(w[0], n) }
}
#[derive(Clone)]
struct Portal {
    w: Vec<Vec3>,
    plane: Plane,
    dest: usize,
    center: Vec3,
    radius: f32,
    hint: bool,
    removed: bool,
}
impl Portal {
    /// `SetPortalSphere`.
    fn set_sphere(&mut self) {
        let sum = self.w.iter().copied().fold(Vec3::ZERO, |a, b| a + b);
        self.center = Vec3(sum.0.map(|x| x / self.w.len() as f32));
        self.radius = self
            .w
            .iter()
            .map(|&x| vector_length(x - self.center) as f32)
            .fold(0., f32::max);
    }
}
struct Graph {
    portals: Vec<Portal>,
    leaves: Vec<Vec<usize>>,
    faces: Vec<Vec<Portal>>,
    merged: Vec<Option<usize>>,
}
/// `LoadPortals`.
fn load_portals(data: &str) -> Result<Graph> {
    let data = data.replace(['(', ')'], " ");
    let mut tokens = data.split_whitespace();
    fn number<T: std::str::FromStr>(t: &mut std::str::SplitWhitespace) -> Result<T> {
        t.next()
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Error("invalid PRT number".into()))
    }
    if tokens.next() != Some("PRT1") {
        return Err(Error("expected PRT1".into()));
    }
    let count: usize = number(&mut tokens)?;
    let num: usize = number(&mut tokens)?;
    let faces: usize = number(&mut tokens)?;
    if count == 0
        || count > crate::bspfile::MAX_MAP_LEAFS
        || 8 + count * count.div_ceil(64) * 8 > crate::bspfile::MAX_MAP_VISIBILITY
        || num > 16384
    {
        return Err(Error("PRT exceeds vis limits".into()));
    }
    let mut g = Graph {
        portals: vec![],
        leaves: vec![vec![]; count],
        faces: vec![vec![]; count],
        merged: vec![None; count],
    };
    for i in 0..num
        .checked_add(faces)
        .ok_or_else(|| Error("PRT count overflow".into()))?
    {
        let n: usize = number(&mut tokens)?;
        let from: usize = number(&mut tokens)?;
        let (dest, hint) = if i < num {
            (number(&mut tokens)?, number::<i32>(&mut tokens)? != 0)
        } else {
            (usize::MAX, false)
        };
        if !(3..=64).contains(&n) || from >= count || (i < num && dest >= count) {
            return Err(Error(format!("invalid PRT polygon {i}")));
        }
        let mut w = Vec::with_capacity(n);
        for _ in 0..n {
            let mut p = Vec3::ZERO;
            for v in &mut p.0 {
                *v = number::<f64>(&mut tokens)? as f32;
            }
            w.push(p);
        }
        let pl = plane(&w);
        let mut p = Portal {
            w,
            plane: pl.flipped(),
            dest,
            center: Vec3::ZERO,
            radius: 0.,
            hint,
            removed: false,
        };
        p.set_sphere();
        if i >= num {
            g.faces[from].push(p);
            continue;
        }
        g.leaves[from].push(g.portals.len());
        g.portals.push(p.clone());
        p.w.reverse();
        p.dest = from;
        p.plane = pl;
        p.set_sphere();
        g.leaves[dest].push(g.portals.len());
        g.portals.push(p);
    }
    Ok(g)
}
type Bits = Vec<u64>;
fn has(bits: &[u64], i: usize) -> bool {
    bits[i / 64] & (1 << (i % 64)) != 0
}
fn set(bits: &mut [u64], i: usize) {
    bits[i / 64] |= 1 << (i % 64)
}
impl Graph {
    /// `SimpleFlood`: explicit leaf work stack.
    fn flood(&self, first: usize, front: &[u64]) -> Bits {
        let mut bits = vec![0; front.len()];
        let mut stack = vec![first];
        while let Some(leaf) = stack.pop() {
            for &idx in &self.leaves[leaf] {
                if has(front, idx) && !has(&bits, idx) {
                    set(&mut bits, idx);
                    stack.push(self.portals[idx].dest)
                }
            }
        }
        bits
    }
    /// `BasePortalVis`.
    fn base_vis(&self, idx: usize) -> Bits {
        let p = &self.portals[idx];
        let mut front = vec![0; self.portals.len().div_ceil(64)];
        if !p.removed {
            for (j, q) in self.portals.iter().enumerate() {
                if idx != j
                    && !q.removed
                    && q.w.iter().any(|&v| p.plane.distance(v) as f64 > 0.1)
                    && p.w.iter().any(|&v| (q.plane.distance(v) as f64) < -0.1)
                {
                    set(&mut front, j)
                }
            }
        }
        self.flood(p.dest, &front)
    }
    /// `ClusterMerge`.
    fn cluster_merge(&self, i: usize, vis: &[Bits], row: &mut [u8]) {
        let root = self.root(i);
        row[root / 8] |= 1 << (root % 8);
        let mut bits = vec![0; self.portals.len().div_ceil(64)];
        for &j in &self.leaves[root] {
            if !self.portals[j].removed {
                for (a, b) in bits.iter_mut().zip(&vis[j]) {
                    *a |= b
                }
                set(&mut bits, j)
            }
        }
        self.leaf_vector_from_portal_vector(&bits, row);
    }
    /// `LeafVectorFromPortalVector`.
    fn leaf_vector_from_portal_vector(&self, bits: &[u64], row: &mut [u8]) {
        for (j, p) in self.portals.iter().enumerate() {
            if has(bits, j) {
                row[p.dest / 8] |= 1 << (p.dest % 8)
            }
        }
        for j in 0..self.leaves.len() {
            let r = self.root(j);
            if row[r / 8] & (1 << (r % 8)) != 0 {
                row[j / 8] |= 1 << (j % 8)
            }
        }
    }
    /// `CalcVis`.
    fn calc(&self, o: &Options) -> Vec<u8> {
        let n = self.portals.len();
        let floods = parallel(o.threads, n, |i| self.base_vis(i));
        let vis = if o.fast {
            floods
        } else {
            self.flow(o, &floods)
        };
        let count = self.leaves.len();
        let bytes = count.div_ceil(64) * 8;
        let mut out = vec![0; 8 + bytes * count];
        out[..4].copy_from_slice(&(count as i32).to_le_bytes());
        out[4..8].copy_from_slice(&(bytes as i32).to_le_bytes());
        for (i, row) in out[8..].chunks_exact_mut(bytes).enumerate() {
            self.cluster_merge(i, &vis, row);
            if o.verbose {
                println!(
                    "cluster {i}: {} visible",
                    row.iter().map(|x| x.count_ones()).sum::<u32>()
                )
            }
        }
        out
    }
    fn root(&self, mut i: usize) -> usize {
        while let Some(j) = self.merged[i] {
            i = j
        }
        i
    }
}
fn parallel<T: Send + Sync>(threads: Threads, n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let slots: Vec<_> = (0..n).map(|_| OnceLock::new()).collect();
    threads.run_on_individual(n, false, |i| {
        slots[i].get_or_init(|| f(i));
    });
    slots.into_iter().map(|x| x.into_inner().unwrap()).collect()
}
#[derive(Default)]
struct Options {
    threads: Threads,
    fast: bool,
    merge: bool,
    no_passage: bool,
    passage_only: bool,
    no_sort: bool,
    verbose: bool,
}
/// `VisMain`. The reference parses -level but never consults testlevel.
pub fn main(args: &[String]) -> Result<()> {
    let (name, flags) = args
        .split_last()
        .ok_or_else(|| Error("missing BSP filename".into()))?;
    let mut o = Options::default();
    let mut save = false;
    let mut tmp = false;
    let mut it = flags.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-threads" | "-level" => {
                let v = it
                    .next()
                    .and_then(|s| s.parse::<i32>().ok())
                    .ok_or_else(|| Error(format!("expected integer after {a}")))?;
                if a == "-threads" {
                    o.threads = Threads::from_arg(v)
                }
            }
            "-fast" => o.fast = true,
            "-merge" => o.merge = true,
            "-nopassage" => o.no_passage = true,
            "-passageOnly" => o.passage_only = true,
            "-nosort" => o.no_sort = true,
            "-v" => o.verbose = true,
            "-saveprt" => save = true,
            "-tmpin" => tmp = true,
            "-tmpout" => {}
            _ => return Err(Error(format!("unknown vis option {a}"))),
        }
    }
    let path = std::path::absolute(Path::new(name))
        .map_err(|e| Error(e.to_string()))?
        .with_extension("bsp");
    let path = if tmp {
        Path::new("/tmp").join(path.strip_prefix("/").unwrap_or(&path))
    } else {
        path
    };
    let prt = path.with_extension("prt");
    let mut bsp = BspFile::load_file(&path)?;
    let mut graph = load_portals(
        &std::fs::read_to_string(&prt).map_err(|e| Error(format!("{}: {e}", prt.display())))?,
    )?;
    if o.merge {
        graph.merge_leaves();
        graph.merge_leaf_portals()
    }
    bsp.visibility = graph.calc(&o);
    bsp.write_file(path)?;
    if !save {
        std::fs::remove_file(prt).map_err(|e| Error(e.to_string()))?
    }
    Ok(())
}
