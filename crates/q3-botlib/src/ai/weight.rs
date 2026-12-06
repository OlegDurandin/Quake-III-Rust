//! Fuzzy weights: the `weight "name" { switch(index) { case n: ... } }`
//! files bots use to rate items and weapons from their inventory.
//!
//! Port of `code/botlib/be_ai_weight.c`. The C `fuzzyseperator_t` linked
//! lists (`next`) become vectors: a switch is a `Vec<FuzzySeparator>` in
//! case order and an entry with an empty `child` list is a leaf holding a
//! weight. The C cache of loaded files (`weightFileList`) is a slot table
//! in [`WeightState`]; [`Botlib::read_weight_config`] returns slot indices.
//!
//! Randomness: C used `rand()` through the `random()` / `crandom()`
//! macros. [`CRand`] is a small deterministic stand-in (the MSVC `rand`
//! LCG); bot decisions don't need bit-identical random streams.

use crate::precomp::Source;
use crate::script::{TT_INTEGER, TT_NUMBER, TT_STRING, strip_double_quotes};
use crate::{BotImport, Botlib, PRT_ERROR, PRT_MESSAGE};

/// `WT_BALANCE`: a `balance(weight, min, max)` leaf that evolution and
/// scaling may change.
pub const WT_BALANCE: i32 = 1;
/// `MAX_WEIGHTS`: weights per file.
pub const MAX_WEIGHTS: usize = 128;
/// `MAX_INVENTORYVALUE`: the case value of `default`.
pub const MAX_INVENTORYVALUE: i32 = 999999;
/// `MAX_WEIGHT_FILES`: size of the cache of loaded files.
pub const MAX_WEIGHT_FILES: usize = 128;
/// `MAX_QPATH`: the C config kept at most 63 characters of the file name.
const MAX_QPATH: usize = 64;

/// A C-`rand()`-like generator: the classic MSVC LCG, 15-bit results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CRand(pub u32);

impl Default for CRand {
    /// Seeded with 1, like a C program that never calls `srand`.
    fn default() -> Self {
        CRand(1)
    }
}

impl CRand {
    /// `rand()`: `0..=0x7fff`.
    pub fn rand(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        ((self.0 >> 16) & 0x7fff) as i32
    }

    /// The `random()` macro: `[0, 1]` as a float.
    pub fn random(&mut self) -> f32 {
        (self.rand() & 0x7fff) as f32 / 0x7fff as f32
    }

    /// The `crandom()` macro: `[-1, 1]`, a double expression in C.
    pub fn crandom(&mut self) -> f64 {
        2.0 * (self.random() as f64 - 0.5)
    }
}

/// `fuzzyseperator_t`: one `case` (or `default`) of a switch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuzzySeparator {
    /// Inventory index the switch tests.
    pub index: i32,
    /// Upper bound (exclusive) of the inventory values of this case;
    /// [`MAX_INVENTORYVALUE`] for `default`.
    pub value: i32,
    /// 0 or [`WT_BALANCE`].
    pub kind: i32,
    pub weight: f32,
    pub minweight: f32,
    pub maxweight: f32,
    /// Nested switch; empty for a leaf.
    pub child: Vec<FuzzySeparator>,
}

/// `weight_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Weight {
    pub name: String,
    /// The top-level switch (a single leaf for a plain `return`).
    pub separators: Vec<FuzzySeparator>,
}

/// `weightconfig_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeightConfig {
    pub weights: Vec<Weight>,
    pub filename: String,
}

/// Loaded weight configurations (`weightFileList` plus the configs loaded
/// with `bot_reloadcharacters` set, which C kept outside the cache).
#[derive(Default)]
pub struct WeightState {
    configs: Vec<Option<WeightSlot>>,
    /// Shared random generator of the AI modules (C `rand()`).
    pub rng: CRand,
}

struct WeightSlot {
    config: WeightConfig,
    /// In the filename cache (loaded without `bot_reloadcharacters`).
    cached: bool,
}

/// `ReadValue`: a non-negative number (a leading `-` is warned about and
/// dropped). ioq3 fix: any token is accepted after the `-` and checked
/// below, with a "Missing return value" error at the end of the file.
fn read_value(source: &mut Source, imp: &mut dyn BotImport) -> Option<f32> {
    let mut token = source.expect_any_token(imp)?;
    if token.string == "-" {
        source.source_warning("negative value set to zero");
        match source.expect_any_token(imp) {
            Some(t) => token = t,
            None => {
                source.source_error("Missing return value");
                return None;
            }
        }
    }
    if token.kind != TT_NUMBER {
        source.source_error(&format!("invalid return value {}", token.string));
        return None;
    }
    Some(token.floatvalue as f32)
}

/// `ReadFuzzyWeight`: the part after `return`: `balance(w, min, max);` or
/// `w;`.
fn read_fuzzy_weight(source: &mut Source, imp: &mut dyn BotImport, fs: &mut FuzzySeparator) -> bool {
    if source.check_token_string(imp, "balance") {
        fs.kind = WT_BALANCE;
        if !source.expect_token_string(imp, "(") {
            return false;
        }
        let Some(w) = read_value(source, imp) else { return false };
        fs.weight = w;
        if !source.expect_token_string(imp, ",") {
            return false;
        }
        let Some(w) = read_value(source, imp) else { return false };
        fs.minweight = w;
        if !source.expect_token_string(imp, ",") {
            return false;
        }
        let Some(w) = read_value(source, imp) else { return false };
        fs.maxweight = w;
        if !source.expect_token_string(imp, ")") {
            return false;
        }
    } else {
        fs.kind = 0;
        let Some(w) = read_value(source, imp) else { return false };
        fs.weight = w;
        fs.minweight = w;
        fs.maxweight = w;
    }
    source.expect_token_string(imp, ";")
}

/// `ReadFuzzySeperators_r`: a switch after the `switch` keyword. A switch
/// without `default` gets one returning 0.
fn read_fuzzy_separators(source: &mut Source, imp: &mut dyn BotImport) -> Option<Vec<FuzzySeparator>> {
    if !source.expect_token_string(imp, "(") {
        return None;
    }
    let token = source.expect_token_type(imp, TT_NUMBER, TT_INTEGER)?;
    let index = token.intvalue as i32;
    if !source.expect_token_string(imp, ")") || !source.expect_token_string(imp, "{") {
        return None;
    }
    let mut list = Vec::new();
    let mut founddefault = false;
    let mut token = source.expect_any_token(imp)?;
    loop {
        let def = token.string == "default";
        if !def && token.string != "case" {
            source.source_error(&format!("invalid name {}", token.string));
            return None;
        }
        let mut fs = FuzzySeparator { index, ..Default::default() };
        if def {
            if founddefault {
                source.source_error("switch already has a default");
                return None;
            }
            fs.value = MAX_INVENTORYVALUE;
            founddefault = true;
        } else {
            fs.value = source.expect_token_type(imp, TT_NUMBER, TT_INTEGER)?.intvalue as i32;
        }
        if !source.expect_token_string(imp, ":") {
            return None;
        }
        token = source.expect_any_token(imp)?;
        let newindent = token.string == "{";
        if newindent {
            token = source.expect_any_token(imp)?;
        }
        match token.string.as_str() {
            "return" => {
                if !read_fuzzy_weight(source, imp, &mut fs) {
                    return None;
                }
            }
            "switch" => fs.child = read_fuzzy_separators(source, imp)?,
            _ => {
                source.source_error(&format!("invalid name {}", token.string));
                return None;
            }
        }
        if newindent && !source.expect_token_string(imp, "}") {
            return None;
        }
        list.push(fs);
        token = source.expect_any_token(imp)?;
        if token.string == "}" {
            break;
        }
    }
    if !founddefault {
        source.source_warning("switch without default");
        list.push(FuzzySeparator { index, value: MAX_INVENTORYVALUE, ..Default::default() });
    }
    Some(list)
}

/// Reads all `weight` definitions of an open source (the parsing loop of
/// `ReadWeightConfig`).
fn parse_weight_config(source: &mut Source, imp: &mut dyn BotImport, filename: &str) -> Option<WeightConfig> {
    let mut config =
        WeightConfig { weights: Vec::new(), filename: filename.chars().take(MAX_QPATH - 1).collect() };
    while let Some(token) = source.read_token(imp) {
        if token.string != "weight" {
            source.source_error(&format!("invalid name {}", token.string));
            return None;
        }
        if config.weights.len() >= MAX_WEIGHTS {
            source.source_warning("too many fuzzy weights");
            break;
        }
        let mut name = source.expect_token_type(imp, TT_STRING, 0)?.string;
        strip_double_quotes(&mut name);
        let mut token = source.expect_any_token(imp)?;
        let newindent = token.string == "{";
        if newindent {
            token = source.expect_any_token(imp)?;
        }
        let separators = match token.string.as_str() {
            "switch" => read_fuzzy_separators(source, imp)?,
            "return" => {
                let mut fs = FuzzySeparator { index: 0, value: MAX_INVENTORYVALUE, ..Default::default() };
                if !read_fuzzy_weight(source, imp, &mut fs) {
                    return None;
                }
                vec![fs]
            }
            _ => {
                source.source_error(&format!("invalid name {}", token.string));
                return None;
            }
        };
        if newindent && !source.expect_token_string(imp, "}") {
            return None;
        }
        config.weights.push(Weight { name, separators });
    }
    Some(config)
}

/// [`parse_weight_config`] over an in-memory text (for tests and tools).
pub fn parse_weight_config_text(imp: &mut dyn BotImport, text: &str, name: &str) -> Option<WeightConfig> {
    let mut source = Source::load_memory(text, name);
    parse_weight_config(&mut source, imp, name)
}

/// `FindFuzzyWeight`: index of the weight called `name`, or -1.
pub fn find_fuzzy_weight(wc: &WeightConfig, name: &str) -> i32 {
    wc.weights.iter().position(|w| w.name == name).map_or(-1, |i| i as i32)
}

/// `inventory[index]`; indices outside the inventory read as 0 (C read
/// out of bounds).
fn inv(inventory: &[i32], index: i32) -> i32 {
    usize::try_from(index).ok().and_then(|i| inventory.get(i)).copied().unwrap_or(0)
}

/// Interpolation factor between case `fs` and the next one, or `None`
/// when the next one is `default` (then its weight is used as is).
///
/// ioq3 fix: retail divided integers (the factor was always 0, so the
/// next case's weight was returned) and swapped the two weights; ioq3
/// interpolates linearly from this case's weight to the next one's and
/// does not interpolate towards `default`.
fn interpolation(inventory: &[i32], fs: &FuzzySeparator, next: &FuzzySeparator) -> Option<f32> {
    if next.value == MAX_INVENTORYVALUE {
        return None;
    }
    let num = inv(inventory, fs.index).wrapping_sub(fs.value) as f32;
    Some(num / next.value.wrapping_sub(fs.value) as f32)
}

/// `FuzzyWeight_r`.
fn fuzzy_weight_r(inventory: &[i32], list: &[FuzzySeparator]) -> f32 {
    let Some(fs) = list.first() else { return 0.0 };
    let value = inv(inventory, fs.index);
    if value < fs.value {
        return if fs.child.is_empty() { fs.weight } else { fuzzy_weight_r(inventory, &fs.child) };
    }
    if let Some(next) = list.get(1) {
        if value < next.value {
            let w1 = if fs.child.is_empty() { fs.weight } else { fuzzy_weight_r(inventory, &fs.child) };
            let w2 = if next.child.is_empty() { next.weight } else { fuzzy_weight_r(inventory, &next.child) };
            return match interpolation(inventory, fs, next) {
                Some(scale) => (1.0 - scale) * w1 + scale * w2,
                None => w2,
            };
        }
        return fuzzy_weight_r(inventory, &list[1..]);
    }
    fs.weight
}

/// A random weight between a balance leaf's bounds.
fn undecided_leaf(fs: &FuzzySeparator, rng: &mut CRand) -> f32 {
    fs.minweight + rng.random() * (fs.maxweight - fs.minweight)
}

/// `FuzzyWeightUndecided_r`. As in C, a nested switch of the next case is
/// evaluated with the decided [`fuzzy_weight_r`].
fn fuzzy_weight_undecided_r(inventory: &[i32], list: &[FuzzySeparator], rng: &mut CRand) -> f32 {
    let Some(fs) = list.first() else { return 0.0 };
    let value = inv(inventory, fs.index);
    if value < fs.value {
        return if fs.child.is_empty() {
            undecided_leaf(fs, rng)
        } else {
            fuzzy_weight_undecided_r(inventory, &fs.child, rng)
        };
    }
    if let Some(next) = list.get(1) {
        if value < next.value {
            let w1 = if fs.child.is_empty() {
                undecided_leaf(fs, rng)
            } else {
                fuzzy_weight_undecided_r(inventory, &fs.child, rng)
            };
            let w2 = if next.child.is_empty() { undecided_leaf(next, rng) } else { fuzzy_weight_r(inventory, &next.child) };
            return match interpolation(inventory, fs, next) {
                Some(scale) => (1.0 - scale) * w1 + scale * w2,
                None => w2,
            };
        }
        return fuzzy_weight_undecided_r(inventory, &list[1..], rng);
    }
    fs.weight
}

/// `FuzzyWeight`: weight `weightnum` of `wc` for `inventory` (0 for an
/// invalid weight number, which C did not check).
pub fn fuzzy_weight(inventory: &[i32], wc: &WeightConfig, weightnum: i32) -> f32 {
    match usize::try_from(weightnum).ok().and_then(|i| wc.weights.get(i)) {
        Some(w) => fuzzy_weight_r(inventory, &w.separators),
        None => 0.0,
    }
}

/// `FuzzyWeightUndecided`: like [`fuzzy_weight`] with balance leaves
/// replaced by a random value between their bounds.
pub fn fuzzy_weight_undecided_with(inventory: &[i32], wc: &WeightConfig, weightnum: i32, rng: &mut CRand) -> f32 {
    match usize::try_from(weightnum).ok().and_then(|i| wc.weights.get(i)) {
        Some(w) => fuzzy_weight_undecided_r(inventory, &w.separators, rng),
        None => 0.0,
    }
}

/// `EvolveFuzzySeperator_r`: random walk of the balance leaves, with a
/// rare big jump that may widen the bounds.
fn evolve_fuzzy_separators(list: &mut [FuzzySeparator], rng: &mut CRand) {
    for fs in list {
        if !fs.child.is_empty() {
            evolve_fuzzy_separators(&mut fs.child, rng);
        } else if fs.kind == WT_BALANCE {
            let range = (fs.maxweight - fs.minweight) as f64;
            if (rng.random() as f64) < 0.01 {
                fs.weight = (fs.weight as f64 + rng.crandom() * range) as f32;
            } else {
                fs.weight = (fs.weight as f64 + rng.crandom() * range * 0.5) as f32;
            }
            if fs.weight < fs.minweight {
                fs.minweight = fs.weight;
            } else if fs.weight > fs.maxweight {
                fs.maxweight = fs.weight;
            }
        }
    }
}

/// `EvolveWeightConfig`.
pub fn evolve_weight_config(config: &mut WeightConfig, rng: &mut CRand) {
    for w in &mut config.weights {
        evolve_fuzzy_separators(&mut w.separators, rng);
    }
}

/// `ScaleFuzzySeperator_r`.
fn scale_fuzzy_separators(list: &mut [FuzzySeparator], scale: f32) {
    for fs in list {
        if !fs.child.is_empty() {
            scale_fuzzy_separators(&mut fs.child, scale);
        } else if fs.kind == WT_BALANCE {
            fs.weight = ((fs.maxweight + fs.minweight) * scale).clamp_c(fs.minweight, fs.maxweight);
        }
    }
}

trait ClampC {
    fn clamp_c(self, min: f32, max: f32) -> f32;
}

impl ClampC for f32 {
    /// C's `if (v < min) v = min; else if (v > max) v = max;` (never
    /// panics, unlike `f32::clamp`, when `min > max`).
    fn clamp_c(self, min: f32, max: f32) -> f32 {
        if self < min {
            min
        } else if self > max {
            max
        } else {
            self
        }
    }
}

/// `ScaleWeight`: sets the balance leaves of weight `name` to
/// `(min + max) * scale` (scale clamped to `[0, 1]`) within their bounds.
pub fn scale_weight(config: &mut WeightConfig, name: &str, scale: f32) {
    let scale = scale.clamp_c(0.0, 1.0);
    if let Some(w) = config.weights.iter_mut().find(|w| w.name == name) {
        scale_fuzzy_separators(&mut w.separators, scale);
    }
}

/// `ScaleFuzzySeperatorBalanceRange_r`.
fn scale_fuzzy_separator_balance_range(list: &mut [FuzzySeparator], scale: f32) {
    for fs in list {
        if !fs.child.is_empty() {
            scale_fuzzy_separator_balance_range(&mut fs.child, scale);
        } else if fs.kind == WT_BALANCE {
            let mid = ((fs.minweight + fs.maxweight) as f64 * 0.5) as f32;
            fs.maxweight = mid + (fs.maxweight - mid) * scale;
            fs.minweight = mid + (fs.minweight - mid) * scale;
            if fs.maxweight < fs.minweight {
                fs.maxweight = fs.minweight;
            }
        }
    }
}

/// `ScaleFuzzyBalanceRange`: scales every balance range around its middle
/// (scale clamped to `[0, 100]`).
pub fn scale_fuzzy_balance_range(config: &mut WeightConfig, scale: f32) {
    let scale = scale.clamp_c(0.0, 100.0);
    for w in &mut config.weights {
        scale_fuzzy_separator_balance_range(&mut w.separators, scale);
    }
}

/// `InterbreedFuzzySeperator_r`. Retail quirks kept (ioq3 has them too):
/// a nested switch is bred from `fs2` with itself, and the out minimum is
/// raised (not lowered) to the new weight.
fn interbreed_fuzzy_separators(l1: &[FuzzySeparator], l2: &[FuzzySeparator], lout: &mut [FuzzySeparator]) -> bool {
    for (i, fs1) in l1.iter().enumerate() {
        if i > 0 && (i >= l2.len() || i >= lout.len()) {
            bot_print!(PRT_ERROR, "cannot interbreed weight configs, unequal next\n");
            return false;
        }
        let (Some(fs2), Some(fsout)) = (l2.get(i), lout.get_mut(i)) else { return false };
        if !fs1.child.is_empty() {
            if fs2.child.is_empty() || fsout.child.is_empty() {
                bot_print!(PRT_ERROR, "cannot interbreed weight configs, unequal child\n");
                return false;
            }
            if !interbreed_fuzzy_separators(&fs2.child, &fs2.child, &mut fsout.child) {
                return false;
            }
        } else if fs1.kind == WT_BALANCE {
            if fs2.kind != WT_BALANCE || fsout.kind != WT_BALANCE {
                bot_print!(PRT_ERROR, "cannot interbreed weight configs, unequal balance\n");
                return false;
            }
            fsout.weight = (fs1.weight + fs2.weight) / 2.0;
            if fsout.weight > fsout.maxweight {
                fsout.maxweight = fsout.weight;
            }
            if fsout.weight > fsout.minweight {
                fsout.minweight = fsout.weight;
            }
        }
    }
    true
}

/// `InterbreedWeightConfigs`: the balance weights of `configout` become
/// the average of those of `config1` and `config2`.
pub fn interbreed_weight_configs(config1: &WeightConfig, config2: &WeightConfig, configout: &mut WeightConfig) {
    if config1.weights.len() != config2.weights.len() || config1.weights.len() != configout.weights.len() {
        bot_print!(PRT_ERROR, "cannot interbreed weight configs, unequal numweights\n");
        return;
    }
    for ((w1, w2), wout) in config1.weights.iter().zip(&config2.weights).zip(&mut configout.weights) {
        interbreed_fuzzy_separators(&w1.separators, &w2.separators, &mut wout.separators);
    }
}

/// `WriteFloat`: `%f` without trailing zeros (and dot).
fn write_float(out: &mut String, value: f32) {
    let mut s = format!("{:.6}", value);
    while s.len() > 1 {
        let c = s.as_bytes()[s.len() - 1];
        if c != b'0' && c != b'.' {
            break;
        }
        s.pop();
        if c == b'.' {
            break;
        }
    }
    out.push_str(&s);
}

/// `WriteFuzzyWeight`.
fn write_fuzzy_weight(out: &mut String, fs: &FuzzySeparator) {
    if fs.kind == WT_BALANCE {
        out.push_str(" return balance(");
        write_float(out, fs.weight);
        out.push(',');
        write_float(out, fs.minweight);
        out.push(',');
        write_float(out, fs.maxweight);
        out.push_str(");\n");
    } else {
        out.push_str(" return ");
        write_float(out, fs.weight);
        out.push_str(";\n");
    }
}

fn write_indent(out: &mut String, indent: usize) {
    out.extend(std::iter::repeat_n('\t', indent));
}

/// `WriteFuzzySeperators_r`.
fn write_fuzzy_separators(out: &mut String, list: &[FuzzySeparator], indent: usize) {
    let Some(first) = list.first() else { return };
    write_indent(out, indent);
    out.push_str(&format!("switch({})\n", first.index));
    write_indent(out, indent);
    out.push_str("{\n");
    for (i, fs) in list.iter().enumerate() {
        let last = i + 1 == list.len();
        write_indent(out, indent + 1);
        if last {
            out.push_str("default:");
        } else {
            out.push_str(&format!("case {}:", fs.value));
        }
        if fs.child.is_empty() {
            write_fuzzy_weight(out, fs);
        } else {
            out.push('\n');
            write_indent(out, indent + 1);
            out.push_str("{\n");
            write_fuzzy_separators(out, &fs.child, indent + 2);
            write_indent(out, indent + 1);
            out.push_str(if last { "} //end default\n" } else { "} //end case\n" });
        }
    }
    write_indent(out, indent);
    out.push_str("} //end switch\n");
}

/// `WriteWeightConfig` as text (the C version is compiled out; kept for
/// the genetic tools).
pub fn weight_config_text(config: &WeightConfig) -> String {
    let mut out = String::new();
    for w in &config.weights {
        out.push_str(&format!("\nweight \"{}\"\n{{\n", w.name));
        match w.separators.first() {
            Some(fs) if fs.index > 0 => write_fuzzy_separators(&mut out, &w.separators, 1),
            Some(fs) => {
                write_indent(&mut out, 1);
                write_fuzzy_weight(&mut out, fs);
            }
            None => {}
        }
        out.push_str("} //end weight\n");
    }
    out
}

/// `WriteWeightConfig`: writes `config` through the engine file system.
pub fn write_weight_config(imp: &mut dyn BotImport, filename: &str, config: &WeightConfig) -> bool {
    imp.write_file(filename, weight_config_text(config).as_bytes())
}

impl Botlib {
    /// `ReadWeightConfig`: loads `botfiles/<filename>`, or returns the
    /// cached copy unless `bot_reloadcharacters` is set. Returns the slot
    /// for [`Botlib::weight_config`].
    pub fn read_weight_config(&mut self, imp: &mut dyn BotImport, filename: &str) -> Option<usize> {
        let reload = self.libvars.get_value("bot_reloadcharacters") != 0.0;
        let short: String = filename.chars().take(MAX_QPATH - 1).collect();
        if !reload {
            let found = self.weights.configs.iter().position(|s| {
                s.as_ref().is_some_and(|s| s.cached && (s.config.filename == filename || s.config.filename == short))
            });
            if let Some(i) = found {
                return Some(i);
            }
            let ncached = self.weights.configs.iter().flatten().filter(|s| s.cached).count();
            if ncached >= MAX_WEIGHT_FILES {
                bot_print!(PRT_ERROR, "weightFileList was full trying to load {}\n", filename);
                return None;
            }
        }
        crate::precomp::set_base_folder(crate::ai::weight::BOTFILESBASEFOLDER);
        let Some(mut source) = Source::load_file(imp, filename) else {
            // ioq3 fix: "couldn't" spelled right
            bot_print!(PRT_ERROR, "couldn't load {}\n", filename);
            return None;
        };
        let config = parse_weight_config(&mut source, imp, filename)?;
        bot_print!(PRT_MESSAGE, "loaded {}\n", filename);
        let slot = WeightSlot { config, cached: !reload };
        Some(match self.weights.configs.iter().position(Option::is_none) {
            Some(i) => {
                self.weights.configs[i] = Some(slot);
                i
            }
            None => {
                self.weights.configs.push(Some(slot));
                self.weights.configs.len() - 1
            }
        })
    }

    /// The configuration in slot `idx`. Panics on a freed slot.
    pub fn weight_config(&self, idx: usize) -> &WeightConfig {
        &self.weights.configs[idx].as_ref().expect("freed weight config").config
    }

    /// Mutable access to the configuration in slot `idx`.
    pub fn weight_config_mut(&mut self, idx: usize) -> &mut WeightConfig {
        &mut self.weights.configs[idx].as_mut().expect("freed weight config").config
    }

    /// `FreeWeightConfig`: only frees when `bot_reloadcharacters` is set
    /// (otherwise configs stay cached until [`Botlib::bot_shutdown_weights`]).
    pub fn free_weight_config(&mut self, idx: usize) {
        if self.libvars.get_value("bot_reloadcharacters") == 0.0 {
            return;
        }
        if let Some(s) = self.weights.configs.get_mut(idx) {
            *s = None;
        }
    }

    /// `FuzzyWeightUndecided` on slot `wc_idx`, with the shared generator.
    pub fn fuzzy_weight_undecided(&mut self, inventory: &[i32], wc_idx: usize, weightnum: i32) -> f32 {
        let ws = &mut self.weights;
        let wc = &ws.configs[wc_idx].as_ref().expect("freed weight config").config;
        fuzzy_weight_undecided_with(inventory, wc, weightnum, &mut ws.rng)
    }

    /// `EvolveWeightConfig` on slot `idx`, with the shared generator.
    pub fn evolve_weight_config(&mut self, idx: usize) {
        let ws = &mut self.weights;
        let wc = &mut ws.configs[idx].as_mut().expect("freed weight config").config;
        evolve_weight_config(wc, &mut ws.rng);
    }

    /// `random()` from the shared AI generator.
    pub fn ai_random(&mut self) -> f32 {
        self.weights.rng.random()
    }

    /// `crandom()` from the shared AI generator.
    pub fn ai_crandom(&mut self) -> f64 {
        self.weights.rng.crandom()
    }

    /// `BotShutdownWeights`: frees every configuration.
    pub fn bot_shutdown_weights(&mut self) {
        self.weights.configs.clear();
    }
}

/// `BOTFILESBASEFOLDER` (botlib.h).
pub const BOTFILESBASEFOLDER: &str = "botfiles";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precomp::testimport::MemImport;

    const CFG: &str = r#"
        #define INV_A 1
        #define INV_B 2
        weight "plain" { return 7; }
        weight "switch"
        {
            switch(INV_A)
            {
                case 1: return 0;
                case 10: return balance(10, 5, 15);
                default:
                {
                    switch(INV_B)
                    {
                        case 1: return 1;
                        default: return 100;
                    }
                }
            }
        }
        weight "nodefault" { switch(INV_B) { case 5: return 3; } }
    "#;

    fn cfg() -> WeightConfig {
        let mut imp = MemImport::default();
        parse_weight_config_text(&mut imp, CFG, "t.c").unwrap()
    }

    #[test]
    fn parses_and_evaluates() {
        let wc = cfg();
        assert_eq!(wc.weights.len(), 3);
        assert_eq!(find_fuzzy_weight(&wc, "switch"), 1);
        assert_eq!(find_fuzzy_weight(&wc, "missing"), -1);
        let s = &wc.weights[1].separators;
        assert_eq!(s.len(), 3);
        assert_eq!((s[1].kind, s[1].minweight, s[1].maxweight), (WT_BALANCE, 5.0, 15.0));
        assert_eq!(s[2].child.len(), 2);
        assert_eq!(wc.weights[2].separators.len(), 2);

        let mut inv = [0i32; 4];
        assert_eq!(fuzzy_weight(&inv, &wc, 0), 7.0);
        assert_eq!(fuzzy_weight(&inv, &wc, 1), 0.0);
        // between case 1 and case 10: interpolated from 0 to 10 (ioq3)
        inv[1] = 1;
        assert_eq!(fuzzy_weight(&inv, &wc, 1), 0.0);
        inv[1] = 4;
        assert!((fuzzy_weight(&inv, &wc, 1) - 10.0 / 3.0).abs() < 1e-5);
        // between case 10 and default: the default's weight
        inv[1] = 10;
        assert_eq!(fuzzy_weight(&inv, &wc, 1), 1.0);
        inv[2] = 5;
        assert_eq!(fuzzy_weight(&inv, &wc, 1), 100.0);
        inv[1] = 20;
        inv[2] = 0;
        assert_eq!(fuzzy_weight(&inv, &wc, 1), 1.0);
        // missing default returns 0
        inv[2] = 9;
        assert_eq!(fuzzy_weight(&inv, &wc, 2), 0.0);
        inv[2] = 2;
        assert_eq!(fuzzy_weight(&inv, &wc, 2), 3.0);
        assert_eq!(fuzzy_weight(&inv, &wc, 9), 0.0);
    }

    #[test]
    fn undecided_scale_evolve() {
        let mut wc = cfg();
        let mut rng = CRand::default();
        let inv = [0, 5, 0, 0];
        for _ in 0..20 {
            let w = fuzzy_weight_undecided_with(&[0, 9, 0, 0], &wc, 1, &mut rng);
            assert!((0.0..=100.0).contains(&w));
        }
        let _ = fuzzy_weight_undecided_with(&inv, &wc, 1, &mut rng);
        scale_weight(&mut wc, "switch", 0.25);
        assert_eq!(wc.weights[1].separators[1].weight, 5.0);
        scale_fuzzy_balance_range(&mut wc, 0.5);
        let fs = &wc.weights[1].separators[1];
        assert_eq!((fs.minweight, fs.maxweight), (7.5, 12.5));
        let before = wc.clone();
        evolve_weight_config(&mut wc, &mut rng);
        assert_eq!(wc.weights[0], before.weights[0]);
        let mut out = before.clone();
        interbreed_weight_configs(&before, &wc, &mut out);
    }

    #[test]
    fn errors_and_roundtrip() {
        let mut imp = MemImport::default();
        assert!(parse_weight_config_text(&mut imp, "weight \"a\" { return x; }", "e").is_none());
        assert!(parse_weight_config_text(&mut imp, "bogus", "e").is_none());
        assert!(
            parse_weight_config_text(&mut imp, "weight \"a\" switch(1) { default: return 1; default: return 2; }", "e")
                .is_none()
        );
        let wc = cfg();
        let text = weight_config_text(&wc);
        let back = parse_weight_config_text(&mut imp, &text, "t.c").unwrap();
        assert_eq!(back, wc);
    }

    #[test]
    fn cache() {
        let mut imp = MemImport::with(&[("botfiles/w.c", "weight \"x\" { return 1.5; }")]);
        let mut bl = Botlib::default();
        let a = bl.read_weight_config(&mut imp, "w.c").unwrap();
        let b = bl.read_weight_config(&mut imp, "w.c").unwrap();
        assert_eq!(a, b);
        bl.free_weight_config(a);
        assert_eq!(bl.weight_config(a).weights[0].separators[0].weight, 1.5);
        bl.libvars.set("bot_reloadcharacters", "1");
        let c = bl.read_weight_config(&mut imp, "w.c").unwrap();
        assert_ne!(a, c);
        bl.free_weight_config(c);
        assert!(bl.read_weight_config(&mut imp, "missing.c").is_none());
        crate::precomp::set_base_folder("");
    }
}
