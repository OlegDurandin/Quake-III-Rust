//! The product the engine runs as: its window title and version string.
//!
//! The `quake3` binary keeps the defaults of the original (`WINDOW_CLASS_NAME`
//! and `Q3_VERSION` in q_shared.h). A standalone game built on the engine
//! (ioq3's `PRODUCT_NAME`, `CLIENT_WINDOW_TITLE`) sets its own once at
//! start-up with [`set`], before the window and the console exist.

use std::sync::OnceLock;

/// What the engine shows the player as its own name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Product {
    /// The window title (`CLIENT_WINDOW_TITLE`).
    pub window_title: &'static str,
    /// The version string kept in the `version` cvar and printed at
    /// start-up.
    pub version: &'static str,
    /// The version drawn in the corner of the console (`Q3_VERSION` of the
    /// client).
    pub console_version: &'static str,
    /// Whether the server reports to master servers by default
    /// (`sv_master1` and `sv_master2`). A standalone game has none of its
    /// own, and must not show up in the original game's server lists.
    pub master_servers: bool,
    /// The file the archived cvars and bindings are written to and read
    /// from (`Q3CONFIG_CFG`).
    pub config_file: &'static str,
    /// The directory under the user's home that holds the home path
    /// (`Sys_DefaultHomePath`): under `Library/Application Support` on
    /// macOS, a dot directory elsewhere.
    pub home_dir: &'static str,
    /// The player model the `model` and `headmodel` cvars start with
    /// (`DEFAULT_MODEL`).
    pub default_model: &'static str,
}

/// The original game's values.
pub const ORIGINAL: Product = Product {
    window_title: "Quake 3: Arena",
    version: "Q3 1.32 (Rust)",
    console_version: "Q3 1.32b",
    master_servers: true,
    config_file: "q3config.cfg",
    home_dir: "Quake3",
    default_model: "sarge",
};

static PRODUCT: OnceLock<Product> = OnceLock::new();

/// Sets the product for this process. Call it once, at start-up; later
/// calls are ignored. Returns whether it took effect.
pub fn set(product: Product) -> bool {
    PRODUCT.set(product).is_ok()
}

/// The product: [`ORIGINAL`] unless [`set`] chose another.
pub fn get() -> Product {
    PRODUCT.get().copied().unwrap_or(ORIGINAL)
}
