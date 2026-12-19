//! Static props (our extension, stage 4 of the renderer replacement):
//! models a map places with `misc_prop` entities, drawn by the renderer
//! itself in every view of the world, as entities lit by the light grid.
//!
//! Retail places static models with `misc_model`, which q3map bakes into
//! the BSP as vertex-lit triangles. A prop stays a model instead: it gets
//! the light grid, the dynamic lights, the sun and dynamic light shadows,
//! the specular and the material maps of a model, and any model format the
//! renderer reads (MD3, glTF). The game has no `misc_prop` and ignores it
//! (it prints that it has no spawn function); the cgame never sees it.
//!
//! Keys: `model` (required), `origin`, `angles` ("pitch yaw roll") or
//! `angle` (yaw), `modelscale` (default 1). `r_staticProps 0` hides them.

use q3_client::refapi::{RT_MODEL, RefEntity};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::com_printf;
use q3_shared::math::{Vec3, angles_to_axis};
use q3_shared::parse::Parser;

use crate::TrRenderer;

/// A `misc_prop` entity.
#[derive(Debug, Clone, PartialEq)]
pub struct PropDef {
    pub model: String,
    pub origin: [f32; 3],
    /// Pitch, yaw, roll in degrees.
    pub angles: [f32; 3],
    pub scale: f32,
}

/// The entities of an entity string: each one's key/value pairs, in
/// order (brush models' brushes are not in the BSP's string).
pub fn parse_entities(entities: &str) -> Vec<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut p = Parser::new("entities", entities);
    loop {
        let t = p.parse_ext(true);
        if t.is_empty() {
            break;
        }
        if t != "{" {
            continue;
        }
        let mut keys: Vec<(String, String)> = Vec::new();
        loop {
            let k = p.parse_ext(true);
            if k.is_empty() || k == "}" {
                break;
            }
            let v = p.parse_ext(false);
            keys.push((k.to_owned(), v.to_owned()));
        }
        out.push(keys);
    }
    out
}

/// The value of `key` (any case) among an entity's pairs.
pub fn entity_value<'a>(keys: &'a [(String, String)], key: &str) -> Option<&'a str> {
    keys.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

/// Three numbers of a key such as `origin` (missing ones 0).
pub fn entity_vec3(v: Option<&str>) -> [f32; 3] {
    let mut r = [0f32; 3];
    for (o, s) in r.iter_mut().zip(v.unwrap_or("").split_whitespace()) {
        *o = s.parse().unwrap_or(0.0);
    }
    r
}

/// Every `misc_prop` of an entity string, in order. Entities without a
/// model are skipped.
pub fn parse_props(entities: &str) -> Vec<PropDef> {
    let mut out = Vec::new();
    for keys in parse_entities(entities) {
        let get = |name: &str| entity_value(&keys, name);
        if !get("classname").is_some_and(|c| c.eq_ignore_ascii_case("misc_prop")) {
            continue;
        }
        let Some(model) = get("model").filter(|m| !m.is_empty()) else { continue };
        let vec3 = entity_vec3;
        let mut angles = vec3(get("angles"));
        if get("angles").is_none() {
            angles[1] = get("angle").and_then(|a| a.parse().ok()).unwrap_or(0.0);
        }
        let scale = get("modelscale").and_then(|s| s.parse::<f32>().ok()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        out.push(PropDef { model: model.to_owned(), origin: vec3(get("origin")), angles, scale });
    }
    out
}

/// The entity drawing prop `d` with model handle `h_model`.
pub fn prop_entity(d: &PropDef, h_model: i32) -> RefEntity {
    let axis = angles_to_axis(Vec3::new(d.angles[0], d.angles[1], d.angles[2]));
    let o = Vec3::new(d.origin[0], d.origin[1], d.origin[2]);
    RefEntity {
        re_type: RT_MODEL,
        h_model,
        origin: o,
        oldorigin: o,
        lighting_origin: o,
        axis: axis.map(|a| a * d.scale),
        non_normalized_axes: (d.scale != 1.0) as i32,
        shader_rgba: [255; 4],
        ..Default::default()
    }
}

impl TrRenderer {
    /// Registers the props of the world just loaded (after
    /// `RE_LoadWorldMap`).
    pub(crate) fn r_register_props(&mut self, com: &mut Common) -> Q3Result<()> {
        self.props.clear();
        let Some(world) = self.tr.world.as_ref() else { return Ok(()) };
        let defs = parse_props(&world.entity_string);
        for d in &defs {
            let h = self.re_register_model(com, &d.model)?;
            if h == 0 {
                com_printf!("^3WARNING: misc_prop: no model {}\n", d.model);
                continue;
            }
            self.props.push(prop_entity(d, h));
        }
        Ok(())
    }

    /// Adds the props to the scene of a world view (`RE_RenderScene`).
    pub(crate) fn r_add_props(&mut self) -> Q3Result<()> {
        if self.cvars.r_static_props.integer() == 0 {
            return Ok(());
        }
        for i in 0..self.props.len() {
            let e = self.props[i];
            self.re_add_ref_entity_to_scene(&e)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_props() {
        let text = r#"{ "classname" "worldspawn" }
{ "classname" "misc_prop" "model" "models/props/crate.glb" "origin" "8 16 -24" "angle" "90" }
{ "classname" "misc_prop" "model" "a.md3" "angles" "10 20 30" "modelscale" "2" }
{ "classname" "misc_prop" "origin" "0 0 0" }
{ "classname" "misc_model" "model" "b.md3" }"#;
        let p = parse_props(text);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], PropDef { model: "models/props/crate.glb".into(), origin: [8.0, 16.0, -24.0], angles: [0.0, 90.0, 0.0], scale: 1.0 });
        assert_eq!(p[1].angles, [10.0, 20.0, 30.0]);
        assert_eq!(p[1].scale, 2.0);
    }

    #[test]
    fn entity_is_scaled_and_turned() {
        let d = PropDef { model: "m".into(), origin: [1.0, 2.0, 3.0], angles: [0.0, 90.0, 0.0], scale: 2.0 };
        let e = prop_entity(&d, 7);
        assert_eq!(e.h_model, 7);
        assert_eq!(e.non_normalized_axes, 1);
        // yaw 90: forward is +Y, twice as long
        assert!((e.axis[0][1] - 2.0).abs() < 1e-5 && e.axis[0][0].abs() < 1e-5);
    }
}
