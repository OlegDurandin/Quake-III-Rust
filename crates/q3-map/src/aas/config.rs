//! bspc/aas_cfg.c. Read structure fields with the same preprocessor as bot scripts.
use crate::{Error, Result, Vec3};
use q3_botlib::{BotImport, aasfile::AasBBox, libvar::LibVars, precomp::Source, structs::*};
pub(super) struct Config {
    pub bboxes: Vec<AasBBox>,
    pub gravity: Vec3,
    pub steepness: f32,
    pub vars: LibVars,
}
impl Default for Config {
    /// `DefaultCfg`.
    fn default() -> Self {
        Self {
            bboxes: [(2, 0, 32.), (4, 1, 16.)]
                .map(|(presencetype, flags, z)| AasBBox {
                    presencetype,
                    flags,
                    mins: Vec3([-15., -15., -24.]),
                    maxs: Vec3([15., 15., z]),
                })
                .to_vec(),
            gravity: Vec3([0., 0., -1.]),
            steepness: 0.7,
            vars: LibVars::default(),
        }
    }
}
const BBOX: StructDef = StructDef {
    fields: &[
        FieldDef::new("presencetype", FT_INT),
        FieldDef::new("flags", FT_INT),
        FieldDef::array("mins", FT_FLOAT, 3),
        FieldDef::array("maxs", FT_FLOAT, 3),
    ],
};
const SETTINGS: StructDef = StructDef {
    fields: &[
        FieldDef::array("phys_gravitydirection", FT_FLOAT, 3),
        FieldDef::new("phys_friction", FT_FLOAT),
        FieldDef::new("phys_stopspeed", FT_FLOAT),
        FieldDef::new("phys_gravity", FT_FLOAT),
        FieldDef::new("phys_waterfriction", FT_FLOAT),
        FieldDef::new("phys_watergravity", FT_FLOAT),
        FieldDef::new("phys_maxvelocity", FT_FLOAT),
        FieldDef::new("phys_maxwalkvelocity", FT_FLOAT),
        FieldDef::new("phys_maxcrouchvelocity", FT_FLOAT),
        FieldDef::new("phys_maxswimvelocity", FT_FLOAT),
        FieldDef::new("phys_walkaccelerate", FT_FLOAT),
        FieldDef::new("phys_airaccelerate", FT_FLOAT),
        FieldDef::new("phys_swimaccelerate", FT_FLOAT),
        FieldDef::new("phys_maxstep", FT_FLOAT),
        FieldDef::new("phys_maxsteepness", FT_FLOAT),
        FieldDef::new("phys_maxwaterjump", FT_FLOAT),
        FieldDef::new("phys_maxbarrier", FT_FLOAT),
        FieldDef::new("phys_jumpvel", FT_FLOAT),
        FieldDef::new("phys_falldelta5", FT_FLOAT),
        FieldDef::new("phys_falldelta10", FT_FLOAT),
        FieldDef::new("rs_waterjump", FT_FLOAT),
        FieldDef::new("rs_teleport", FT_FLOAT),
        FieldDef::new("rs_barrierjump", FT_FLOAT),
        FieldDef::new("rs_startcrouch", FT_FLOAT),
        FieldDef::new("rs_startgrapple", FT_FLOAT),
        FieldDef::new("rs_startwalkoffledge", FT_FLOAT),
        FieldDef::new("rs_startjump", FT_FLOAT),
        FieldDef::new("rs_rocketjump", FT_FLOAT),
        FieldDef::new("rs_bfgjump", FT_FLOAT),
        FieldDef::new("rs_jumppad", FT_FLOAT),
        FieldDef::new("rs_aircontrolledjumppad", FT_FLOAT),
        FieldDef::new("rs_funcbob", FT_FLOAT),
        FieldDef::new("rs_startelevator", FT_FLOAT),
        FieldDef::new("rs_falldamage5", FT_FLOAT),
        FieldDef::new("rs_falldamage10", FT_FLOAT),
        FieldDef::new("rs_maxjumpfallheight", FT_FLOAT),
    ],
};
/// `SetCfgLibVars`. C's custom configuration is zero-initialized.
fn set_vars(value: &StructValue) -> LibVars {
    let mut vars = LibVars::default();
    let mut gravity = [0.; 3];
    value.floats_into("phys_gravitydirection", &mut gravity);
    vars.set("phys_gravitydirection", &format!("{:.6}", gravity[0]));
    for f in &SETTINGS.fields[1..] {
        vars.set(f.name, &format!("{:.6}", value.float_or(f.name, 0.)));
    }
    vars
}
/// `LoadCfgFile`.
pub(super) fn load(path: &str, imp: &mut dyn BotImport) -> Result<Config> {
    let mut source =
        Source::load_file(imp, path).ok_or_else(|| Error(format!("could not open {path}")))?;
    let mut settings = StructValue::new();
    let mut bboxes = vec![];
    while let Some(t) = source.read_token(imp) {
        if t.string.eq_ignore_ascii_case("bbox") {
            if bboxes.len() == 5 {
                return Err(Error("too many AAS bounding boxes".into()));
            }
            let b = read_structure(&mut source, imp, &BBOX)
                .ok_or_else(|| Error("invalid bbox".into()))?;
            let mut mins = Vec3::ZERO;
            let mut maxs = Vec3::ZERO;
            b.floats_into("mins", &mut mins.0);
            b.floats_into("maxs", &mut maxs.0);
            bboxes.push(AasBBox {
                presencetype: b.int_or("presencetype", 0),
                flags: b.int_or("flags", 0),
                mins,
                maxs,
            });
        } else if t.string.eq_ignore_ascii_case("settings")
            && !read_structure_into(&mut source, imp, &SETTINGS, &mut settings)
        {
            return Err(Error("invalid AAS settings".into()));
        }
    }
    let mut gravity = Vec3::ZERO;
    settings.floats_into("phys_gravitydirection", &mut gravity.0);
    if bboxes.is_empty() || !(0.9..=1.1).contains(&crate::mathlib::vector_length(gravity)) {
        return Err(Error("invalid AAS gravity or no bounding boxes".into()));
    }
    Ok(Config {
        bboxes,
        gravity,
        steepness: settings.float_or("phys_maxsteepness", 0.),
        vars: set_vars(&settings),
    })
}
