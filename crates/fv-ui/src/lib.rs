//! Ferrovane's menus (GAME.md, stage 5): a native ui module behind the
//! engine's [`UiExport`] interface, in place of the original menus.
//!
//! Step 1 of stage 5: an empty module. It draws nothing and leaves the
//! console to the player; the menus come in step 3.

use q3_common::error::Q3Result;
use q3_ui::{UiExport, UiImport};

/// The ui module.
#[derive(Debug, Default)]
pub struct Ui {}

impl Ui {
    /// A ui module, made at every `CL_InitUI`.
    pub fn new() -> Ui {
        Ui::default()
    }
}

impl UiExport for Ui {
    fn init(&mut self, _imp: &mut dyn UiImport, _in_game_load: bool) -> Q3Result<()> {
        Ok(())
    }

    fn shutdown(&mut self, _imp: &mut dyn UiImport) -> Q3Result<()> {
        Ok(())
    }

    fn key_event(&mut self, _imp: &mut dyn UiImport, _key: i32, _down: bool) -> Q3Result<()> {
        Ok(())
    }

    fn mouse_event(&mut self, _imp: &mut dyn UiImport, _dx: i32, _dy: i32) -> Q3Result<()> {
        Ok(())
    }

    fn refresh(&mut self, _imp: &mut dyn UiImport, _realtime: i32) -> Q3Result<()> {
        Ok(())
    }

    fn is_fullscreen(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(false)
    }

    fn set_active_menu(&mut self, _imp: &mut dyn UiImport, _menu: i32) -> Q3Result<()> {
        Ok(())
    }

    fn console_command(&mut self, _imp: &mut dyn UiImport, _realtime: i32) -> Q3Result<bool> {
        Ok(false)
    }

    fn draw_connect_screen(&mut self, _imp: &mut dyn UiImport, _overlay: bool) -> Q3Result<()> {
        Ok(())
    }

    fn has_unique_cdkey(&mut self, _imp: &mut dyn UiImport) -> Q3Result<bool> {
        Ok(true)
    }
}
