//! Port of common/aselib.c: the 3D Studio MAX ASCII export (`.ase`) reader
//! used by `InsertASEModel`.
//!
//! Only what q3map uses is ported: `ASE_Load(filename, qfalse, qfalse)`
//! (not verbose, no animation grabbing), `ASE_GetNumSurfaces`,
//! `ASE_GetSurfaceName` and the first frame of `ASE_GetSurfaceAnimation`.
//! The C global `ase` becomes an [`Ase`] value.
//!
//! Deviations: where C writes past a `calloc`ed array (more
//! `*MESH_VERTEX`/`*MESH_TVERT` lines than declared, more faces than
//! `*MESH_NUMFACES`, face indexes past the vertex list, too many materials)
//! this port raises an error instead of corrupting memory; an out-of-range
//! `*MATERIAL_REF` reads an empty material name (C reads zeroed or foreign
//! memory).

use crate::cmdlib::{Result, atof, atoi, try_load_file};
use crate::{bail, printf};

/// `MAX_ASE_MATERIALS`.
const MAX_ASE_MATERIALS: usize = 32;
/// `MAX_ASE_OBJECTS`.
const MAX_ASE_OBJECTS: usize = 64;
/// `MAX_ASE_ANIMATION_FRAMES`.
const MAX_ASE_ANIMATION_FRAMES: usize = 512;

/// `aseVertex_t` (position only; normals and st are never filled in).
#[derive(Debug, Clone, Copy, Default)]
struct AseVertex {
    x: f32,
    y: f32,
    z: f32,
}

/// `aseMesh_t`.
#[derive(Debug, Clone, Default)]
struct AseMesh {
    num_faces: i32,
    num_vertexes: i32,
    num_tvertexes: i32,
    vertexes: Option<Vec<AseVertex>>,
    /// `aseTVertex_t`: `(s, t)`.
    tvertexes: Option<Vec<[f32; 2]>>,
    faces: Option<Vec<[i32; 3]>>,
    tfaces: Option<Vec<[i32; 3]>>,
    current_face: usize,
    current_vertex: usize,
}

/// `aseGeomObject_t` (with its `aseMeshAnimation_t`).
#[derive(Debug, Clone, Default)]
struct AseGeomObject {
    name: String,
    material_ref: i32,
    num_animations: i32,
    frames: Vec<AseMesh>,
    num_frames: usize,
    current_frame: usize,
}

/// `triangle_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Triangle {
    pub verts: [[f32; 3]; 3],
    pub normals: [[f32; 3]; 3],
    pub texcoords: [[f32; 2]; 3],
}

/// `polyset_t`.
#[derive(Debug, Clone, Default)]
pub struct Polyset {
    pub name: String,
    pub materialname: String,
    pub triangles: Vec<Triangle>,
}

/// `ase_t`: a loaded ASE file.
#[derive(Debug, Default)]
pub struct Ase {
    num_materials: usize,
    materials: Vec<String>,
    objects: Vec<AseGeomObject>,
    buffer: Vec<u8>,
    curpos: usize,
    current_object: usize,
    gamedir: String,
    /// `s_token`.
    token: String,
}

/// `ch <= 32` on a signed `char`: bytes 0x80.. count as whitespace too.
fn is_delim(c: u8) -> bool {
    c <= 32 || c >= 0x80
}

/// `strstr(s, prefix) == s`.
fn starts(s: &str, prefix: &str) -> bool {
    s.starts_with(prefix)
}

type Parser = fn(&mut Ase, &str) -> Result<()>;

impl Ase {
    /// `ASE_Load( filename, qfalse, qfalse )`. `gamedir` is the q3map
    /// global used to convert `*BITMAP` paths to game paths.
    pub fn load(filename: &str, gamedir: &str) -> Result<Ase> {
        let Some(buffer) = try_load_file(filename) else {
            bail!("File not found '{}'", filename);
        };
        printf!("Processing '{}'\n", filename);
        let mut ase = Ase::from_bytes(buffer, gamedir);
        ase.process()?;
        Ok(ase)
    }

    fn from_bytes(buffer: Vec<u8>, gamedir: &str) -> Ase {
        Ase {
            materials: vec![String::new(); MAX_ASE_MATERIALS],
            objects: vec![AseGeomObject::default(); MAX_ASE_OBJECTS],
            buffer,
            gamedir: gamedir.to_owned(),
            ..Default::default()
        }
    }

    /// `ASE_GetNumSurfaces`.
    pub fn num_surfaces(&self) -> usize {
        self.current_object
    }

    /// `ASE_GetSurfaceName`.
    pub fn surface_name(&self, which: usize) -> Option<&str> {
        let o = &self.objects[which];
        (o.num_frames != 0).then_some(o.name.as_str())
    }

    /// The first polyset of `ASE_GetSurfaceAnimation( which, &numFrames,
    /// -1, -1, -1 )`, or `None` when the surface has no frames (or, as
    /// `InsertASEModel` also checks, no name).
    pub fn surface_animation(&self, which: usize) -> Option<Polyset> {
        let o = &self.objects[which];
        if o.num_frames == 0 {
            return None;
        }
        self.surface_name(which)?;
        let mesh = &o.frames[0];
        let material = usize::try_from(o.material_ref)
            .ok()
            .and_then(|r| self.materials.get(r))
            .cloned()
            .unwrap_or_default();
        let mut pset = Polyset { name: o.name.clone(), materialname: material, triangles: Vec::new() };
        let verts = mesh.vertexes.as_deref().unwrap_or(&[]);
        let faces = mesh.faces.as_deref().unwrap_or(&[]);
        for t in 0..mesh.num_faces.max(0) as usize {
            let mut tri = Triangle::default();
            for k in 0..3 {
                let v = faces
                    .get(t)
                    .and_then(|f| usize::try_from(f[k]).ok())
                    .and_then(|i| verts.get(i))
                    .copied()
                    .unwrap_or_default();
                tri.verts[k] = [v.x, v.y, v.z];
                if let (Some(tv), Some(tf)) = (&mesh.tvertexes, &mesh.tfaces)
                    && let Some(st) = tf.get(t).and_then(|f| usize::try_from(f[k]).ok()).and_then(|i| tv.get(i)) {
                        tri.texcoords[k] = *st;
                    }
            }
            pset.triangles.push(tri);
        }
        Some(pset)
    }

    /// `ASE_GetCurrentMesh`.
    fn current_mesh(&mut self) -> Result<&mut AseMesh> {
        if self.current_object >= MAX_ASE_OBJECTS {
            bail!("Too many GEOMOBJECTs");
        }
        let o = &mut self.objects[self.current_object];
        if o.current_frame >= MAX_ASE_ANIMATION_FRAMES {
            bail!("Too many MESHes");
        }
        if o.frames.len() <= o.current_frame {
            o.frames.resize_with(o.current_frame + 1, AseMesh::default);
        }
        Ok(&mut o.frames[o.current_frame])
    }

    /// `ASE_GetToken`.
    fn get_token(&mut self, rest_of_line: bool) -> bool {
        let len = self.buffer.len();
        if self.curpos == len {
            return false;
        }
        // skip over crap
        while self.curpos < len && is_delim(self.buffer[self.curpos]) {
            self.curpos += 1;
        }
        let start = self.curpos;
        let mut end = len;
        while self.curpos < len {
            let c = self.buffer[self.curpos];
            self.curpos += 1;
            if (is_delim(c) && !rest_of_line) || c == b'\n' || c == b'\r' {
                end = self.curpos - 1;
                break;
            }
            end = self.curpos;
        }
        self.token = self.buffer[start..end].iter().map(|&c| c as char).collect();
        true
    }

    fn next(&mut self) -> String {
        self.get_token(false);
        self.token.clone()
    }

    /// `ASE_ParseBracedBlock`.
    fn parse_braced_block(&mut self, parser: Option<Parser>) -> Result<()> {
        let mut indent = 0;
        while self.get_token(false) {
            if self.token == "{" {
                indent += 1;
            } else if self.token == "}" {
                indent -= 1;
                if indent == 0 {
                    break;
                } else if indent < 0 {
                    bail!("Unexpected '}}'");
                }
            } else if let Some(p) = parser {
                let t = self.token.clone();
                p(self, &t)?;
            }
        }
        Ok(())
    }

    /// `ASE_SkipEnclosingBraces`.
    fn skip_enclosing_braces(&mut self) -> Result<()> {
        self.parse_braced_block(None)
    }

    /// `ASE_SkipRestOfLine`.
    fn skip_rest_of_line(&mut self) {
        self.get_token(true);
    }

    /// `ASE_KeyMAP_DIFFUSE`.
    fn key_map_diffuse(&mut self, token: &str) -> Result<()> {
        if token != "*BITMAP" {
            return Ok(());
        }
        self.get_token(false);
        let mut buffer: String = self.token.chars().skip(1).collect();
        if let Some(q) = buffer.find('"') {
            buffer.truncate(q);
        }
        let buffer = buffer.replace('\\', "/");
        let gamedir = self.gamedir.clone();
        let (bb, gb) = (buffer.as_bytes(), gamedir.as_bytes());
        let at = |b: &[u8], i: usize| b.get(i).copied().unwrap_or(0);
        let (mut buf1, mut buf2): (&str, &str) = (&buffer, &gamedir);
        // need to compare win32 volumes to potential unix junk
        if (at(gb, 1) == b':' && at(bb, 0) == b'/' && at(bb, 1) == b'/')
            || (at(bb, 1) == b':' && at(gb, 0) == b'/' && at(gb, 1) == b'/')
        {
            if at(bb, 1) == b':' {
                buf1 = &buffer[2..];
                buf2 = &gamedir[2..];
            } else {
                buf1 = &gamedir[2..];
                buf2 = &buffer[2..];
            }
            let mut count = 0;
            while let Some(c) = buf2.bytes().next() {
                if count >= 2 {
                    break;
                }
                if c == b'/' {
                    count += 1;
                }
                buf2 = &buf2[1..];
            }
        }
        let buff1 = buf1.to_ascii_lowercase();
        let buff2 = buf2.to_ascii_lowercase();
        let needle = buff1.get(2..).unwrap_or("");
        let n = self.num_materials;
        if n >= MAX_ASE_MATERIALS {
            bail!("Too many materials!");
        }
        if let Some(pos) = buff2.find(needle) {
            let from = (pos + buff1.len()).saturating_sub(2).min(buff2.len());
            self.materials[n] = buff2[from..].to_owned();
        } else {
            self.materials[n] = format!("(not converted: '{}')", buffer);
            printf!("WARNING: illegal material name '{}'\n", buffer);
        }
        Ok(())
    }

    /// `ASE_KeyMATERIAL`.
    fn key_material(&mut self, token: &str) -> Result<()> {
        if token == "*MAP_DIFFUSE" {
            self.parse_braced_block(Some(Ase::key_map_diffuse))?;
        }
        Ok(())
    }

    /// `ASE_KeyMATERIAL_LIST`.
    fn key_material_list(&mut self, token: &str) -> Result<()> {
        if token == "*MATERIAL_COUNT" {
            let t = self.next();
            if atoi(&t) > MAX_ASE_MATERIALS as i32 {
                bail!("Too many materials!");
            }
            self.num_materials = 0;
        } else if token == "*MATERIAL" {
            self.parse_braced_block(Some(Ase::key_material))?;
            self.num_materials += 1;
        }
        Ok(())
    }

    /// `ASE_KeyMESH_VERTEX_LIST`.
    fn key_mesh_vertex_list(&mut self, token: &str) -> Result<()> {
        if token != "*MESH_VERTEX" {
            bail!("Unknown token '{}' while parsing MESH_VERTEX_LIST", token);
        }
        self.get_token(false); // skip number
        let y = atof(&self.next()) as f32;
        let x = -atof(&self.next()) as f32;
        let z = atof(&self.next()) as f32;
        let m = self.current_mesh()?;
        let cur = m.current_vertex;
        match m.vertexes.as_mut().and_then(|v| v.get_mut(cur)) {
            Some(v) => *v = AseVertex { x, y, z },
            None => bail!("pMesh->currentVertex >= pMesh->numVertexes"),
        }
        m.current_vertex += 1;
        Ok(())
    }

    /// `ASE_KeyMESH_FACE_LIST`.
    fn key_mesh_face_list(&mut self, token: &str) -> Result<()> {
        if token != "*MESH_FACE" {
            bail!("Unknown token '{}' while parsing MESH_FACE_LIST", token);
        }
        self.get_token(false); // skip face number
        self.get_token(false); // skip label
        let a = atoi(&self.next()); // first vertex
        self.get_token(false); // skip label
        let c = atoi(&self.next()); // second vertex
        self.get_token(false); // skip label
        let b = atoi(&self.next()); // third vertex
        self.get_token(true);
        let m = self.current_mesh()?;
        let cur = m.current_face;
        match m.faces.as_mut().and_then(|f| f.get_mut(cur)) {
            Some(f) => *f = [a, b, c],
            None => bail!("ASE: more faces than MESH_NUMFACES"),
        }
        m.current_face += 1;
        Ok(())
    }

    /// `ASE_KeyTFACE_LIST`.
    fn key_tface_list(&mut self, token: &str) -> Result<()> {
        if token != "*MESH_TFACE" {
            bail!("Unknown token '{}' in MESH_TFACE", token);
        }
        self.get_token(false);
        let a = atoi(&self.next());
        let c = atoi(&self.next());
        let b = atoi(&self.next());
        let m = self.current_mesh()?;
        let cur = m.current_face;
        match m.tfaces.as_mut().and_then(|f| f.get_mut(cur)) {
            Some(f) => *f = [a, b, c],
            None => bail!("ASE: more tfaces than MESH_NUMFACES"),
        }
        m.current_face += 1;
        Ok(())
    }

    /// `ASE_KeyMESH_TVERTLIST`.
    fn key_mesh_tvertlist(&mut self, token: &str) -> Result<()> {
        if token != "*MESH_TVERT" {
            // C passes no argument for the %s
            bail!("Unknown token '{}' while parsing MESH_TVERTLIST", token);
        }
        self.get_token(false);
        let u = self.next();
        let v = self.next();
        self.get_token(false);
        let s = atof(&u) as f32;
        let t = (1.0 - atof(&v)) as f32;
        let m = self.current_mesh()?;
        let cur = m.current_vertex;
        match m.tvertexes.as_mut().and_then(|tv| tv.get_mut(cur)) {
            Some(tv) => *tv = [s, t],
            None => bail!("pMesh->currentVertex > pMesh->numTVertexes"),
        }
        m.current_vertex += 1;
        Ok(())
    }

    /// `ASE_KeyMESH`.
    fn key_mesh(&mut self, token: &str) -> Result<()> {
        match token {
            "*TIMEVALUE" => {
                self.get_token(false);
            }
            "*MESH_NUMVERTEX" => {
                let n = atoi(&self.next());
                self.current_mesh()?.num_vertexes = n;
            }
            "*MESH_NUMFACES" => {
                let n = atoi(&self.next());
                self.current_mesh()?.num_faces = n;
            }
            "*MESH_NUMTVFACES" => {
                let n = atoi(&self.next());
                if n != self.current_mesh()?.num_faces {
                    bail!("MESH_NUMTVFACES != MESH_NUMFACES");
                }
            }
            "*MESH_NUMTVERTEX" => {
                let n = atoi(&self.next());
                self.current_mesh()?.num_tvertexes = n;
            }
            "*MESH_VERTEX_LIST" => {
                let m = self.current_mesh()?;
                m.vertexes = Some(vec![AseVertex::default(); m.num_vertexes.max(0) as usize]);
                m.current_vertex = 0;
                self.parse_braced_block(Some(Ase::key_mesh_vertex_list))?;
            }
            "*MESH_TVERTLIST" => {
                let m = self.current_mesh()?;
                m.current_vertex = 0;
                m.tvertexes = Some(vec![[0.0; 2]; m.num_tvertexes.max(0) as usize]);
                self.parse_braced_block(Some(Ase::key_mesh_tvertlist))?;
            }
            "*MESH_FACE_LIST" => {
                let m = self.current_mesh()?;
                m.faces = Some(vec![[0; 3]; m.num_faces.max(0) as usize]);
                m.current_face = 0;
                self.parse_braced_block(Some(Ase::key_mesh_face_list))?;
            }
            "*MESH_TFACELIST" => {
                let m = self.current_mesh()?;
                m.tfaces = Some(vec![[0; 3]; m.num_faces.max(0) as usize]);
                m.current_face = 0;
                self.parse_braced_block(Some(Ase::key_tface_list))?;
            }
            "*MESH_NORMALS" => self.parse_braced_block(None)?,
            _ => {}
        }
        Ok(())
    }

    /// `ASE_KeyGEOMOBJECT` (with `grabAnims` false).
    fn key_geomobject(&mut self, token: &str) -> Result<()> {
        match token {
            "*NODE_NAME" => {
                self.get_token(true);
                let mut name: String = self.token.chars().skip(1).collect();
                if let Some(q) = name.find('"') {
                    name.truncate(q);
                }
                if starts(&name, "tag") {
                    while name.find('_') != name.rfind('_') {
                        let i = name.rfind('_').unwrap();
                        name.truncate(i);
                    }
                    while let Some(i) = name.rfind(' ') {
                        name.truncate(i);
                    }
                }
                self.objects[self.current_object].name = name;
            }
            "*NODE_PARENT" => self.skip_rest_of_line(),
            // ignore unused data blocks
            "*NODE_TM" | "*TM_ANIMATION" => self.parse_braced_block(None)?,
            // ignore regular meshes that aren't part of animation
            "*MESH" => {
                self.current_mesh()?;
                self.parse_braced_block(Some(Ase::key_mesh))?;
                let o = &mut self.objects[self.current_object];
                o.current_frame += 1;
                if o.current_frame == MAX_ASE_ANIMATION_FRAMES {
                    bail!("Too many animation frames");
                }
                o.num_frames = o.current_frame;
                o.num_animations += 1;
            }
            // according to spec these are obsolete
            "*MATERIAL_REF" => {
                let r = atoi(&self.next());
                self.objects[self.current_object].material_ref = r;
            }
            // loads a sequence of animation frames
            "*MESH_ANIMATION" => self.skip_enclosing_braces()?,
            // skip unused info
            "*PROP_MOTIONBLUR" | "*PROP_CASTSHADOW" | "*PROP_RECVSHADOW" => self.skip_rest_of_line(),
            _ => {}
        }
        Ok(())
    }

    /// `ASE_Process` (`CollapseObjects` is a no-op in C and is omitted).
    fn process(&mut self) -> Result<()> {
        while self.get_token(false) {
            let t = self.token.clone();
            match t.as_str() {
                "*3DSMAX_ASCIIEXPORT" | "*COMMENT" => self.skip_rest_of_line(),
                "*SCENE" => self.skip_enclosing_braces()?,
                "*MATERIAL_LIST" => self.parse_braced_block(Some(Ase::key_material_list))?,
                "*GEOMOBJECT" => {
                    self.parse_braced_block(Some(Ase::key_geomobject))?;
                    let name = &self.objects[self.current_object].name;
                    if name.contains("Bip") || name.contains("ignore_") {
                        // ASE_FreeGeomObject
                        self.objects[self.current_object] = AseGeomObject::default();
                    } else {
                        self.current_object += 1;
                        if self.current_object == MAX_ASE_OBJECTS {
                            bail!("Too many GEOMOBJECTs");
                        }
                    }
                }
                "" => {}
                _ => printf!("Unknown token '{}'\n", t),
            }
        }
        if self.current_object == 0 {
            bail!("No animation data!");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"*3DSMAX_ASCIIEXPORT	200
*COMMENT "test"
*SCENE {
	*SCENE_FILENAME "x.max"
}
*MATERIAL_LIST {
	*MATERIAL_COUNT 1
	*MATERIAL 0 {
		*MATERIAL_NAME "m"
		*MAP_DIFFUSE {
			*MAP_NAME "Map #1"
			*BITMAP "C:\Quake3\baseq3\textures\base\wall.tga"
		}
	}
}
*GEOMOBJECT {
	*NODE_NAME "Box01"
	*NODE_TM {
		*NODE_NAME "Box01"
	}
	*MESH {
		*TIMEVALUE 0
		*MESH_NUMVERTEX 3
		*MESH_NUMFACES 1
		*MESH_VERTEX_LIST {
			*MESH_VERTEX    0	1.0	2.0	3.0
			*MESH_VERTEX    1	4.0	5.0	6.0
			*MESH_VERTEX    2	7.0	8.0	9.0
		}
		*MESH_FACE_LIST {
			*MESH_FACE    0:    A:    0 B:    1 C:    2 AB:    1 BC:    1 CA:    0	 *MESH_SMOOTHING 1 	*MESH_MTLID 0
		}
		*MESH_NUMTVERTEX 3
		*MESH_TVERTLIST {
			*MESH_TVERT 0	0.0	0.0	0.0
			*MESH_TVERT 1	1.0	0.0	0.0
			*MESH_TVERT 2	0.0	0.25	0.0
		}
		*MESH_NUMTVFACES 1
		*MESH_TFACELIST {
			*MESH_TFACE 0	0	1	2
		}
	}
	*PROP_MOTIONBLUR 0
	*MATERIAL_REF 0
}
*GEOMOBJECT {
	*NODE_NAME "Bip01"
}
"#;

    #[test]
    fn parse_sample() {
        let mut ase = Ase::from_bytes(SAMPLE.as_bytes().to_vec(), "c:/quake3/baseq3/");
        ase.process().unwrap();
        assert_eq!(ase.num_surfaces(), 1);
        assert_eq!(ase.surface_name(0), Some("Box01"));
        let p = ase.surface_animation(0).unwrap();
        // gamedir does not contain the bitmap path: C's (inverted) test fails
        assert_eq!(p.materialname, "(not converted: 'C:/Quake3/baseq3/textures/base/wall.tga')");
        assert_eq!(p.triangles.len(), 1);
        let t = &p.triangles[0];
        // faces [a, c, b]; vertex (y = v1, x = -v2, z)
        assert_eq!(t.verts[0], [-2.0, 1.0, 3.0]);
        assert_eq!(t.verts[1], [-8.0, 7.0, 9.0]);
        assert_eq!(t.verts[2], [-5.0, 4.0, 6.0]);
        assert_eq!(t.texcoords[0], [0.0, 1.0]);
        assert_eq!(t.texcoords[1], [0.0, 0.75]);
        assert_eq!(t.texcoords[2], [1.0, 1.0]);
    }

    #[test]
    fn tag_names_trimmed() {
        let src = "*GEOMOBJECT {\n*NODE_NAME \"tag_weapon_01 x\"\n}\n";
        let mut ase = Ase::from_bytes(src.as_bytes().to_vec(), "/q/");
        ase.process().unwrap();
        assert_eq!(ase.objects[0].name, "tag_weapon");
        assert_eq!(ase.surface_name(0), None);
    }
}
