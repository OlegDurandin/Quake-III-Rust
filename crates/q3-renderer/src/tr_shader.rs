//! Shader scripts: parsing, lookup, sorting, remapping. Port of
//! `tr_shader.c`. Group A.

use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::{ImageIndex, ShaderIndex, TrRenderer};

/// `FILE_HASH_SIZE` of tr_shader.c.
pub const SHADER_FILE_HASH_SIZE: usize = 1024;

/// The statics of tr_shader.c (the shader being parsed, its stages and
/// texmods are locals of the parser in Rust).
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderModState {
    /// `hashTable`: shader indexes per name hash (C chains through
    /// `shader_t.next`, newest first).
    pub hash_table: Vec<Vec<ShaderIndex>>,
    /// `s_shaderText`: all scripts/*.shader files concatenated.
    pub shader_text: String,
}

impl Default for ShaderModState {
    fn default() -> Self {
        ShaderModState {
            hash_table: vec![Vec::new(); SHADER_FILE_HASH_SIZE],
            shader_text: String::new(),
        }
    }
}

impl TrRenderer {
    /// `RE_RegisterShaderLightMap`: a shader handle (0 = default shader if
    /// it failed).
    pub fn re_register_shader_light_map(
        &mut self,
        com: &mut Common,
        name: &str,
        lightmap_index: i32,
    ) -> Q3Result<i32> {
        let _ = (com, name, lightmap_index);
        todo!("RE_RegisterShaderLightMap")
    }

    /// `RE_RegisterShader`: a shader for 2D or entity use
    /// (`LIGHTMAP_2D`, raw images mipmapped).
    pub fn re_register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        let _ = (com, name);
        todo!("RE_RegisterShader")
    }

    /// `RE_RegisterShaderNoMip`: for 2D graphics (no mipmaps, no picmip).
    pub fn re_register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        let _ = (com, name);
        todo!("RE_RegisterShaderNoMip")
    }

    /// `RE_RegisterShaderFromImage`: a shader for an already created image
    /// (fonts).
    pub fn re_register_shader_from_image(
        &mut self,
        name: &str,
        lightmap_index: i32,
        image: ImageIndex,
        mip_raw_image: bool,
    ) -> Q3Result<i32> {
        let _ = (name, lightmap_index, image, mip_raw_image);
        todo!("RE_RegisterShaderFromImage")
    }

    /// `R_FindShader`: finds or creates (from the scripts, or from an image
    /// file of that name) the shader for `name` and `lightmap_index`.
    pub fn r_find_shader(
        &mut self,
        com: &mut Common,
        name: &str,
        lightmap_index: i32,
        mip_raw_image: bool,
    ) -> Q3Result<ShaderIndex> {
        let _ = (com, name, lightmap_index, mip_raw_image);
        todo!("R_FindShader")
    }

    /// `R_GetShaderByHandle`: bad handles warn and give the default shader.
    pub fn r_get_shader_by_handle(&self, h_shader: i32) -> ShaderIndex {
        let _ = h_shader;
        todo!("R_GetShaderByHandle")
    }

    /// `R_FindShaderByName`: an already loaded shader, or the default
    /// shader.
    pub fn r_find_shader_by_name(&self, name: &str) -> ShaderIndex {
        let _ = name;
        todo!("R_FindShaderByName")
    }

    /// `R_InitShaders`: clears the shaders, creates the internal ones and
    /// scans scripts/*.shader (`ScanAndLoadShaderFiles`).
    pub fn r_init_shaders(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("R_InitShaders")
    }

    /// `R_ShaderList_f` (`shaderlist`).
    pub fn r_shader_list_f(&self) {
        todo!("R_ShaderList_f")
    }

    /// `R_RemapShader`: makes every shader named `old_shader` draw as
    /// `new_shader` from `time_offset`.
    pub fn r_remap_shader(
        &mut self,
        com: &mut Common,
        old_shader: &str,
        new_shader: &str,
        time_offset: &str,
    ) -> Q3Result<()> {
        let _ = (com, old_shader, new_shader, time_offset);
        todo!("R_RemapShader")
    }
}
