//! Ferrovane, the original game of stage 5 (GAME.md): the engine set up
//! with its own name, data directory, rules and menus.

use q3_common::product::Product;

/// The game's name, shown to the player (window title, version).
pub const GAME_NAME: &str = "Ferrovane";

/// The data directory, in place of `baseq3`.
pub const BASE_GAME: &str = "ferrovane";

/// The product: no master servers, its own config file and home directory.
pub const PRODUCT: Product = Product {
    window_title: GAME_NAME,
    version: concat!("Ferrovane ", env!("CARGO_PKG_VERSION")),
    console_version: concat!("Ferrovane ", env!("CARGO_PKG_VERSION")),
    master_servers: false,
    config_file: "ferrovane.cfg",
    home_dir: GAME_NAME,
    default_model: "drone",
};

/// The engine set up as Ferrovane.
pub fn setup() -> quake3::Setup {
    quake3::Setup {
        product: PRODUCT,
        base_game: BASE_GAME,
        cgame: || Box::new(q3_cgame::Cg::new()),
        ui: || Box::new(fv_ui::Ui::new()),
        prepare: || q3_bg::profile::set(q3_bg::profile::Profile::Ferrovane),
    }
}
