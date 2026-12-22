//! The recording of a frame: what the GL back end sends to the driver as
//! it goes (`glDrawElements` under `GL_State`, `GL_Bind`, `glLoadMatrixf`,
//! `glViewport`, `glDepthRange`), kept on the CPU until the
//! [`WgpuBackend`](crate::WgpuBackend) submits it.
//!
//! The back end ([`crate::backend`], the ports of `RB_RenderDrawSurfList`,
//! `RB_SetGL2D`, `RB_BeginDrawingView`) sets the view state here: the
//! matrices and clip plane ([`Frame::set_uniforms`]), the viewport and
//! depth range ([`Frame::set_viewport`]), the start and end of each 3D
//! view. The [`WgpuTessSink`](crate::WgpuTessSink) (the stage iterators)
//! appends vertexes, indexes and [`Draw`]s under that state. Both hold the
//! same `Rc<RefCell<Frame>>`, borrowed only briefly (the back end never
//! holds it across `rb_surface` / `rb_end_surface`, which call the sink).
//!
//! The recording is emptied each time the back end submits it, at the end
//! of every `RB_ExecuteRenderCommands` (the queue runs more than once a
//! frame when the front end syncs, e.g. for cinematics), so texture
//! updates between runs land in order. The view state persists.

use q3_renderer::ImageIndex;

use crate::pipelines::{DrawUniforms, PipelineKey, SamplerKey, StageVertex, TargetFormats, TextureMode};
use crate::dlightshadow::DlightRecording;
use crate::reflect::ReflectDraw;
use crate::volumetric::SunMapGeometry;
use crate::shadowmap::ShadowRecording;

/// The identity matrix, column-major.
pub const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `glViewport` + `glScissor` (GL window coordinates: `y` from the bottom)
/// and `glDepthRange`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub min_depth: f32,
    pub max_depth: f32,
}

impl Default for Viewport {
    fn default() -> Viewport {
        Viewport { x: 0, y: 0, width: 1, height: 1, min_depth: 0.0, max_depth: 1.0 }
    }
}

/// A texture of a draw: the image and how it is sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TexBinding {
    pub image: ImageIndex,
    pub sampler: SamplerKey,
}

/// One `glDrawElements` of a stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draw {
    pub key: PipelineKey,
    /// Texture unit 0 (`GL_Bind` on TMU 0).
    pub tex0: TexBinding,
    /// Texture unit 1 for multitexture; `None` binds unit 0's texture
    /// again (the pipeline doesn't read it).
    pub tex1: Option<TexBinding>,
    /// Slot of [`Frame::uniforms`].
    pub uniform: u32,
    /// Index of [`Frame::viewports`].
    pub viewport: u32,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
}

/// What the back end submits, in command order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    /// `RB_BeginDrawingView`: a 3D view starts; its depth (and stencil)
    /// is cleared (`glClear( GL_DEPTH_BUFFER_BIT )`; outside the view's
    /// scissor too, which nothing after it can tell apart).
    BeginView,
    Draw(Draw),
    /// A world view (not `RDF_NOWORLDMODEL` or `RDF_HYPERSPACE`) is
    /// finished, before anything else lands on it: where post-processing
    /// runs (the hook of `r_bloom`/`r_ssao` in the GL back end). `viewport`
    /// is in GL window coordinates; `projection` is the view's GL
    /// projection (`viewParms.projectionMatrix`). `taa`: it is the
    /// frame's main view under `r_taa`, drawn jittered.
    /// `reflect`: the view's [`Frame::reflect`] draws, `(first, count)`
    /// (`r_ssr`, [`crate::reflect`]).
    /// `view`: the world's modelview (`viewParms.world.modelMatrix`).
    EndWorldView { viewport: [i32; 4], projection: [f32; 16], view: [f32; 16], taa: bool, reflect: (u32, u32) },
    /// Our extension (`r_sunShadows`): before the view that follows, its
    /// sun shadow map is drawn from the casters of
    /// [`ShadowRecording::views`]`[i]` ([`crate::shadowmap`]).
    ShadowMap(u32),
    /// Our extension (`r_dlightShadows`): before the view that follows,
    /// the cube shadow maps of its shadowed dlights are drawn from the
    /// casters of [`DlightRecording::views`]`[i]` ([`crate::dlightshadow`]).
    DlightShadowMap(u32),
    /// Our extension: a reflection probe's face view is finished; its
    /// pixels at `viewport` (GL window coordinates) go into layer `layer`
    /// of the probes' cube maps ([`crate::probes`]). No post-processing.
    CaptureProbe { viewport: [i32; 4], layer: u32 },
}

/// A frame's recording. See the module docs.
pub struct Frame {
    /// Formats of the scene targets (part of every [`PipelineKey`]).
    pub targets: TargetFormats,
    /// `r_textureMode` (`GL_TextureMode`), read at each run of the queue.
    pub texture_mode: TextureMode,
    /// `r_ext_texture_filter_anisotropic` ? `r_ext_max_anisotropy` : 1.
    pub anisotropy: u16,
    pub vertices: Vec<StageVertex>,
    pub indices: Vec<u32>,
    pub uniforms: Vec<DrawUniforms>,
    pub viewports: Vec<Viewport>,
    pub ops: Vec<Op>,

    /// The view state: current matrices and clip plane, and whether it
    /// has a slot in `uniforms` yet.
    uniform_value: DrawUniforms,
    uniform_slot: Option<u32>,
    viewport_value: Viewport,
    viewport_slot: Option<u32>,
    /// `GL_CLIP_PLANE0` is on (a portal view).
    pub clip_plane: bool,
    /// The indexes of the batch in the sink: `(first, count)` in
    /// `indices`, shared by the stages of a batch.
    pub batch_indices: Option<(u32, u32)>,
    /// The sun shadows of the recorded views (our extension).
    pub shadow: ShadowRecording,
    /// Their dlight shadows (our extension).
    pub dlight: DlightRecording,
    /// Motion vectors of the main view's models (our extension,
    /// [`crate::motion`]).
    pub motion: crate::motion::MotionRecording,
    /// `r_ssr` is on: record the reflective surfaces (our extension).
    pub ssr: bool,
    /// Metals of the material maps reflect too ([`crate::reflect`];
    /// another back end's choice).
    pub metal_reflect: bool,
    /// The self-lit stages' gain (our extension, another back end's
    /// choice; 0, the default, for none): [`crate::stage::emissive_scale`].
    pub emissive: f32,
    /// The static pass reflects the reflection probes (`LitKey::env`):
    /// asked for and the map's probes are ready.
    pub env: bool,
    /// The reflective surfaces of the recorded views ([`crate::reflect`]).
    pub reflect: Vec<ReflectDraw>,
    /// The first of [`Frame::reflect`] not yet given to an
    /// [`Op::EndWorldView`].
    pub reflect_start: u32,
    /// The main world view's dynamic lights and the world's fog volumes,
    /// for a [`crate::view_stage::ViewStage`] (our extension).
    pub main_lights: Vec<crate::view_stage::ViewLight>,
    pub main_fogs: Vec<crate::view_stage::ViewFog>,
    /// `r_volumetric` is on: views ask for the world's sun map (our
    /// extension, [`crate::volumetric`]).
    pub volumetric: bool,
    /// The map whose sun map is made or asked for; kept across frames.
    pub sun_map_name: Option<String>,
    /// A new sun map for the back end to draw (`Some(None)`: the map has
    /// none), taken at the next submit.
    pub sun_map_build: Option<Option<Box<SunMapGeometry>>>,
}

impl Frame {
    pub fn new(targets: TargetFormats) -> Frame {
        Frame {
            targets,
            texture_mode: TextureMode::default(),
            anisotropy: 1,
            vertices: Vec::new(),
            indices: Vec::new(),
            uniforms: Vec::new(),
            viewports: Vec::new(),
            ops: Vec::new(),
            uniform_value: DrawUniforms { modelview: IDENTITY, projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES },
            uniform_slot: None,
            viewport_value: Viewport::default(),
            viewport_slot: None,
            clip_plane: false,
            batch_indices: None,
            shadow: ShadowRecording::default(),
            dlight: DlightRecording::default(),
            main_lights: Vec::new(),
            main_fogs: Vec::new(),
            motion: Default::default(),
            ssr: false,
            metal_reflect: false,
            emissive: 0.0,
            env: false,
            reflect: Vec::new(),
            reflect_start: 0,
            volumetric: false,
            sun_map_name: None,
            sun_map_build: None,
        }
    }

    /// True if nothing is recorded.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Empties the recording after a submit; the view state stays.
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.uniforms.clear();
        self.viewports.clear();
        self.ops.clear();
        self.uniform_slot = None;
        self.viewport_slot = None;
        self.batch_indices = None;
        self.shadow.clear();
        self.dlight.clear();
        self.motion.clear();
        self.reflect.clear();
        self.reflect_start = 0;
        self.main_lights.clear();
        self.main_fogs.clear();
    }

    /// `glLoadMatrixf` / the projection / `glClipPlane`: the uniforms of
    /// the draws from now on.
    pub fn set_uniforms(&mut self, u: DrawUniforms) {
        if u != self.uniform_value {
            self.uniform_value = u;
            self.uniform_slot = None;
        }
    }

    pub fn uniforms_value(&self) -> DrawUniforms {
        self.uniform_value
    }

    /// `glLoadMatrixf( modelview )`.
    pub fn set_modelview(&mut self, m: [f32; 16]) {
        let mut u = self.uniform_value;
        u.modelview = m;
        self.set_uniforms(u);
    }

    /// Our extension: the entity's local space in the world's
    /// ([`DrawUniforms::to_world`]), set with its modelview.
    pub fn set_to_world(&mut self, t: [[f32; 4]; 3]) {
        let mut u = self.uniform_value;
        u.to_world = t;
        self.set_uniforms(u);
    }

    /// `glViewport` + `glScissor` + `glDepthRange`.
    pub fn set_viewport(&mut self, v: Viewport) {
        if v != self.viewport_value {
            self.viewport_value = v;
            self.viewport_slot = None;
        }
    }

    pub fn viewport_value(&self) -> Viewport {
        self.viewport_value
    }

    /// `glDepthRange` alone.
    pub fn set_depth_range(&mut self, min_depth: f32, max_depth: f32) {
        let v = Viewport { min_depth, max_depth, ..self.viewport_value };
        self.set_viewport(v);
    }

    /// The uniform slot for the next draw (allocated on first use).
    pub fn uniform_slot(&mut self) -> u32 {
        *self.uniform_slot.get_or_insert_with(|| {
            self.uniforms.push(self.uniform_value);
            self.uniforms.len() as u32 - 1
        })
    }

    /// The viewport slot for the next draw (allocated on first use).
    pub fn viewport_slot(&mut self) -> u32 {
        *self.viewport_slot.get_or_insert_with(|| {
            self.viewports.push(self.viewport_value);
            self.viewports.len() as u32 - 1
        })
    }

    /// Appends a uniform slot outside the view state (the sun shadow
    /// map's casters); returns it.
    pub fn push_uniform(&mut self, u: DrawUniforms) -> u32 {
        self.uniforms.push(u);
        self.uniforms.len() as u32 - 1
    }

    /// Appends `verts`; returns their base vertex.
    pub fn push_vertices(&mut self, verts: impl Iterator<Item = StageVertex>) -> i32 {
        let base = self.vertices.len() as i32;
        self.vertices.extend(verts);
        base
    }

    /// Appends `idx`; returns `(first, count)`.
    pub fn push_indices(&mut self, idx: &[u32]) -> (u32, u32) {
        let first = self.indices.len() as u32;
        self.indices.extend_from_slice(idx);
        (first, idx.len() as u32)
    }

    /// [`Frame::draw`] with the colour scaled by `scale` (a self-lit
    /// stage, `DrawUniforms::emissive`; our extension): its own uniform
    /// slot, and the view state's back after it. 1 or less: a plain draw.
    pub fn draw_scaled(&mut self, key: PipelineKey, tex0: TexBinding, tex1: Option<TexBinding>, indices: (u32, u32), base_vertex: i32, scale: f32) {
        if scale <= 1.0 {
            return self.draw(key, tex0, tex1, indices, base_vertex);
        }
        let (value, slot) = (self.uniform_value, self.uniform_slot);
        self.uniform_value.emissive = [scale - 1.0, 0.0, 0.0, 0.0];
        self.uniform_slot = None;
        self.draw(key, tex0, tex1, indices, base_vertex);
        (self.uniform_value, self.uniform_slot) = (value, slot);
    }

    /// Records a draw of `indices` (`(first, count)`) over the vertexes at
    /// `base_vertex`, under the current view state.
    pub fn draw(&mut self, key: PipelineKey, tex0: TexBinding, tex1: Option<TexBinding>, indices: (u32, u32), base_vertex: i32) {
        if indices.1 == 0 {
            return;
        }
        let uniform = self.uniform_slot();
        let viewport = self.viewport_slot();
        self.ops.push(Op::Draw(Draw { key, tex0, tex1, uniform, viewport, first_index: indices.0, index_count: indices.1, base_vertex }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_renderer::CullType;

    use crate::pipelines::TexEnv;

    fn targets() -> TargetFormats {
        TargetFormats { color: wgpu::TextureFormat::Rgba16Float, sample_count: 1, depth: Some(wgpu::TextureFormat::Depth24PlusStencil8) }
    }

    #[test]
    fn slots_are_shared_until_the_state_changes() {
        let mut f = Frame::new(targets());
        let key = PipelineKey::new(0, CullType::TwoSided, false, false, TexEnv::None, false, targets());
        let t = TexBinding { image: 0, sampler: SamplerKey::default() };
        let idx = f.push_indices(&[0, 1, 2]);
        f.draw(key, t, None, idx, 0);
        f.draw(key, t, None, idx, 0);
        f.set_modelview([2.0; 16]);
        f.draw(key, t, None, idx, 0);
        f.set_depth_range(0.0, 0.3);
        f.draw(key, t, None, idx, 0);
        // an empty draw records nothing
        f.draw(key, t, None, (3, 0), 0);
        let d: Vec<_> = f.ops.iter().map(|o| if let Op::Draw(d) = o { (d.uniform, d.viewport) } else { panic!() }).collect();
        assert_eq!(d, [(0, 0), (0, 0), (1, 0), (1, 1)]);
        assert_eq!(f.uniforms.len(), 2);
        assert_eq!(f.viewports[1].max_depth, 0.3);

        // the state survives a submit and gets a new slot
        f.clear();
        assert!(f.is_empty());
        f.draw(key, t, None, (0, 3), 0);
        assert_eq!(f.uniforms, [DrawUniforms { modelview: [2.0; 16], projection: IDENTITY, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES }]);
        assert_eq!(f.viewports[0].max_depth, 0.3);
    }

    #[test]
    fn a_scaled_draw_gets_its_own_slot_and_the_state_comes_back() {
        let mut f = Frame::new(targets());
        let key = PipelineKey::new(0, CullType::TwoSided, false, false, TexEnv::None, false, targets());
        let t = TexBinding { image: 0, sampler: SamplerKey::default() };
        let idx = f.push_indices(&[0, 1, 2]);
        f.draw(key, t, None, idx, 0);
        f.draw_scaled(key, t, None, idx, 0, 3.0);
        f.draw(key, t, None, idx, 0);
        // 1 or less is a plain draw
        f.draw_scaled(key, t, None, idx, 0, 1.0);
        let d: Vec<_> = f.ops.iter().map(|o| if let Op::Draw(d) = o { d.uniform } else { panic!() }).collect();
        assert_eq!(d, [0, 1, 0, 0]);
        assert_eq!(f.uniforms.len(), 2);
        assert_eq!(f.uniforms[0].emissive, [0.0; 4]);
        assert_eq!(f.uniforms[1].emissive, [2.0, 0.0, 0.0, 0.0]);
        assert_eq!(f.uniforms[1].modelview, f.uniforms[0].modelview);
        // the same pipeline: no variant per brightness
        let keys: Vec<_> = f.ops.iter().map(|o| if let Op::Draw(d) = o { d.key } else { panic!() }).collect();
        assert!(keys.iter().all(|k| *k == key));
    }
}
