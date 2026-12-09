//! Port of q3map/writebsp.c: shaders, planes, brushes, nodes, leafs and
//! models into the output BSP arrays, model numbers and light styles in
//! the entities, and writing the file.

use super::{Bsp, PLANENUM_LEAF, Tree};
use crate::bspfile::{
    DBrush, DBrushSide, DLeaf, DModel, DNode, DPlane, DShader, MAX_MAP_BRUSHES, MAX_MAP_BRUSHSIDES, MAX_MAP_LEAFBRUSHES,
    MAX_MAP_LEAFFACES, MAX_MAP_LEAFS, MAX_MAP_MODELS, MAX_MAP_NODES, MAX_MAP_SHADERS, qpath_from_str, qpath_str,
    unparse_entities,
};
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::{bail, printf, qprintf};

/// `MAX_SWITCHED_LIGHTS`.
const MAX_SWITCHED_LIGHTS: usize = 32;

/// `VectorCopy` of float bounds into a `dnode_t`/`dleaf_t` int array
/// (C's float to int conversion truncates).
fn to_int3(v: Vec3) -> [i32; 3] {
    [v[0] as i32, v[1] as i32, v[2] as i32]
}

impl Bsp {
    /// `EmitShader`: index of `shader` in the output shader lump (added if
    /// new); `None` means C's NULL (`"noshader"`), which is what the
    /// shaderless bevel sides pass.
    pub fn emit_shader(&mut self, shader: Option<&str>) -> Result<i32> {
        let shader = shader.unwrap_or("noshader");
        // dshaders[i].shader holds at most 63 characters
        let stored = qpath_str(&qpath_from_str(shader));
        for (i, s) in self.out.shaders.iter().enumerate() {
            if s.name().eq_ignore_ascii_case(shader) || (shader.len() >= 64 && s.name() == stored) {
                return Ok(i as i32);
            }
        }
        if self.out.shaders.len() == MAX_MAP_SHADERS {
            bail!("MAX_MAP_SHADERS");
        }
        let si = self.shader_info_for_shader(shader)?;
        self.out.shaders.push(DShader {
            shader: qpath_from_str(shader),
            surface_flags: self.shaders[si].surface_flags,
            content_flags: self.shaders[si].contents,
        });
        Ok(self.out.shaders.len() as i32 - 1)
    }

    /// `EmitPlanes`: every map plane (none can be discarded, all brushes
    /// are saved).
    fn emit_planes(&mut self) {
        for p in &self.planes {
            self.out.planes.push(DPlane {
                normal: p.normal.0,
                dist: p.dist,
            });
        }
    }

    /// `EmitLeaf`.
    fn emit_leaf(&mut self, tree: &Tree, node: usize) -> Result<()> {
        if self.out.leafs.len() >= MAX_MAP_LEAFS {
            bail!("MAX_MAP_LEAFS");
        }
        let n = &tree.nodes[node];
        let mut leaf = DLeaf {
            cluster: n.cluster,
            area: n.area,
            mins: to_int3(n.mins),
            maxs: to_int3(n.maxs),
            ..Default::default()
        };
        // write the leafbrushes
        leaf.first_leaf_brush = self.out.leaf_brushes.len() as i32;
        for b in n.brushlist.iter() {
            if self.out.leaf_brushes.len() >= MAX_MAP_LEAFBRUSHES {
                bail!("MAX_MAP_LEAFBRUSHES");
            }
            self.out.leaf_brushes.push(self.brushes[b.original].output_number);
        }
        leaf.num_leaf_brushes = self.out.leaf_brushes.len() as i32 - leaf.first_leaf_brush;

        // write the surfaces visible in this leaf
        if !n.opaque {
            // add the drawSurfRef_t drawsurfs
            leaf.first_leaf_surface = self.out.leaf_surfaces.len() as i32;
            for &r in n.draw_surf_refs.iter() {
                if self.out.leaf_surfaces.len() >= MAX_MAP_LEAFFACES {
                    bail!("MAX_MAP_LEAFFACES");
                }
                self.out.leaf_surfaces.push(r);
            }
            leaf.num_leaf_surfaces = self.out.leaf_surfaces.len() as i32 - leaf.first_leaf_surface;
        }
        // (no leaffaces in solids)
        self.out.leafs.push(leaf);
        Ok(())
    }

    /// `EmitDrawNode_r`: returns the node number, or `-numleafs` for a leaf.
    fn emit_draw_node_r(&mut self, tree: &Tree, node: usize) -> Result<i32> {
        let n = &tree.nodes[node];
        if n.planenum == PLANENUM_LEAF {
            self.emit_leaf(tree, node)?;
            return Ok(-(self.out.leafs.len() as i32));
        }
        // emit a node
        if self.out.nodes.len() == MAX_MAP_NODES {
            bail!("MAX_MAP_NODES");
        }
        if n.planenum & 1 != 0 {
            bail!("WriteDrawNodes_r: odd planenum");
        }
        let ni = self.out.nodes.len();
        self.out.nodes.push(DNode {
            plane_num: n.planenum,
            children: [0, 0],
            mins: to_int3(n.mins),
            maxs: to_int3(n.maxs),
        });
        // recursively output the other nodes
        for i in 0..2 {
            let c = n.children[i];
            if tree.nodes[c].planenum == PLANENUM_LEAF {
                self.out.nodes[ni].children[i] = -(self.out.leafs.len() as i32 + 1);
                self.emit_leaf(tree, c)?;
            } else {
                self.out.nodes[ni].children[i] = self.out.nodes.len() as i32;
                self.emit_draw_node_r(tree, c)?;
            }
        }
        Ok(ni as i32)
    }

    /// `SetModelNumbers`: `"model" "*N"` on the brush entities.
    pub fn set_model_numbers(&mut self) {
        let mut models = 1;
        for e in self.entities.iter_mut().skip(1) {
            if !e.brushes.is_empty() || !e.patches.is_empty() {
                e.ent.set_key_value("model", &format!("*{models}"));
                models += 1;
            }
        }
    }

    /// `SetLightStyles`: any light that is controlled (has a targetname)
    /// gets a unique style number.
    pub fn set_light_styles(&mut self) -> Result<()> {
        let mut lighttargets: Vec<String> = Vec::new();
        for e in self.entities.iter_mut().skip(1) {
            let t = e.ent.value_for_key("classname");
            if t.len() < 5 || !t.as_bytes()[..5].eq_ignore_ascii_case(b"light") {
                continue;
            }
            let t = e.ent.value_for_key("targetname").to_owned();
            if t.is_empty() {
                continue;
            }
            // find this targetname
            let j = match lighttargets.iter().position(|l| *l == t) {
                Some(j) => j,
                None => {
                    if lighttargets.len() == MAX_SWITCHED_LIGHTS {
                        bail!("stylenum == MAX_SWITCHED_LIGHTS");
                    }
                    lighttargets.push(t);
                    lighttargets.len() - 1
                }
            };
            e.ent.set_key_value("style", &format!("{}", 32 + j));
        }
        Ok(())
    }

    /// `BeginBSPFile`.
    pub fn begin_bsp_file(&mut self) {
        // these values may actually be initialized
        // if the file existed when loaded, so clear them explicitly
        self.out.models.clear();
        self.out.nodes.clear();
        self.out.brush_sides.clear();
        self.out.leaf_surfaces.clear();
        self.out.leaf_brushes.clear();
        // leave leaf 0 as an error, because leafs are referenced as
        // negative number nodes
        self.out.leafs.clear();
        self.out.leafs.push(DLeaf::default());
    }

    /// `EndBSPFile`: planes and entities into the arrays, then writes
    /// `<source>.bsp`.
    pub fn end_bsp_file(&mut self) -> Result<()> {
        self.emit_planes();
        self.unparse_entities()?;
        // write the map
        let path = format!("{}.bsp", self.source);
        printf!("Writing {}\n", path);
        self.out.write_file(&path)
    }

    /// `UnparseEntities` of the map entities into the entity lump.
    pub fn unparse_entities(&mut self) -> Result<()> {
        let ents: Vec<_> = self.entities.iter().map(|e| e.ent.clone()).collect();
        self.out.entities = unparse_entities(&ents)?;
        Ok(())
    }

    /// `EmitBrushes`.
    fn emit_brushes(&mut self, list: &[usize]) -> Result<()> {
        for &bi in list {
            if self.out.brushes.len() == MAX_MAP_BRUSHES {
                bail!("MAX_MAP_BRUSHES");
            }
            self.brushes[bi].output_number = self.out.brushes.len() as i32;
            let content_name = self.brushes[bi].content_shader.map(|s| self.shaders[s].shader.clone());
            let shader_num = self.emit_shader(content_name.as_deref())?;
            let mut db = DBrush {
                first_side: self.out.brush_sides.len() as i32,
                num_sides: 0,
                shader_num,
            };
            // don't emit any generated backSide sides
            for j in 0..self.brushes[bi].sides.len() {
                let s = &self.brushes[bi].sides[j];
                if s.back_side {
                    continue;
                }
                if self.out.brush_sides.len() == MAX_MAP_BRUSHSIDES {
                    bail!("MAX_MAP_BRUSHSIDES ");
                }
                let plane_num = s.planenum;
                let name = s.shader.map(|x| self.shaders[x].shader.clone());
                let shader_num = self.emit_shader(name.as_deref())?;
                self.out.brush_sides.push(DBrushSide { plane_num, shader_num });
                db.num_sides += 1;
            }
            self.out.brushes.push(db);
        }
        Ok(())
    }

    /// `BeginModel`: bounds of the entity's brushes and patches, and its
    /// brushes into the output.
    pub fn begin_model(&mut self) -> Result<()> {
        if self.out.models.len() == MAX_MAP_MODELS {
            bail!("MAX_MAP_MODELS");
        }
        let e = self.entity_num;
        // bound the brushes
        let (mut mins, mut maxs) = clear_bounds();
        let list: Vec<usize> = self.entities[e].brushes.iter().copied().collect();
        for &b in &list {
            let b = &self.brushes[b];
            if b.sides.is_empty() {
                continue; // not a real brush (origin brush, etc)
            }
            add_point_to_bounds(b.mins, &mut mins, &mut maxs);
            add_point_to_bounds(b.maxs, &mut mins, &mut maxs);
        }
        for p in self.entities[e].patches.iter() {
            for v in &p.mesh.verts {
                add_point_to_bounds(Vec3(v.xyz), &mut mins, &mut maxs);
            }
        }
        self.out.models.push(DModel {
            mins: mins.0,
            maxs: maxs.0,
            first_surface: self.out.surfaces.len() as i32,
            first_brush: self.out.brushes.len() as i32,
            ..Default::default()
        });
        self.emit_brushes(&list)
    }

    /// `EndModel`: the tree into nodes and leafs, and the model's counts.
    pub fn end_model(&mut self, tree: &Tree, headnode: usize) -> Result<()> {
        qprintf!("--- EndModel ---\n");
        self.emit_draw_node_r(tree, headnode)?;
        let m = self.out.models.len() - 1;
        let num_surfaces = self.out.surfaces.len() as i32 - self.out.models[m].first_surface;
        let num_brushes = self.out.brushes.len() as i32 - self.out.models[m].first_brush;
        self.out.models[m].num_surfaces = num_surfaces;
        self.out.models[m].num_brushes = num_brushes;
        Ok(())
    }
}
