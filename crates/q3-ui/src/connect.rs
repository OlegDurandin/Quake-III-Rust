//! Port of `code/q3_ui/ui_connect.c`: the connection screen (also overlaid
//! on the cgame's loading screen) with the download progress.

use q3_common::error::Q3Result;
use q3_shared::info;
use q3_shared::modules::ConnState;
use q3_shared::CS_SERVERINFO;
use q3_shared::ExecWhen;

use crate::atoms::{ui_proportional_size_scale, ui_proportional_string_width};
use crate::local::keys::K_ESCAPE;
use crate::local::*;
use crate::{qmenu, UiImport};

/// The globals of ui_connect.c.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// `lastConnState`.
    pub last_conn_state: ConnState,
    /// `lastLoadingText` (cleared when the state goes back; never shown).
    pub last_loading_text: String,
}

/// `UI_ReadableSize`.
fn ui_readable_size(value: i32) -> String {
    const GB: i32 = 1024 * 1024 * 1024;
    const MB: i32 = 1024 * 1024;
    if value > GB {
        let frac = ((value % GB) as i64 * 100 / GB as i64) as i32;
        format!("{}.{frac:02} GB", value / GB)
    } else if value > MB {
        // the C code computes this in 32 bits
        let frac = (value % MB).wrapping_mul(100) / MB;
        format!("{}.{frac:02} MB", value / MB)
    } else if value > 1024 {
        format!("{} KB", value / 1024)
    } else {
        format!("{value} bytes")
    }
}

/// `UI_PrintTime`: `time` is in msec.
fn ui_print_time(time: i32) -> String {
    let time = time / 1000; // change to seconds
    if time > 3600 {
        format!("{} hr {} min", time / 3600, (time % 3600) / 60)
    } else if time > 60 {
        format!("{} min {} sec", time / 60, time % 60)
    } else {
        format!("{time} sec")
    }
}

/// `UI_DisplayDownloadInfo`.
/// ioq3 fix: calculate percentages without overflowing a signed byte count.
fn ui_display_download_info(ui: &Ui, imp: &mut dyn UiImport, download_name: &str) {
    const DL_TEXT: &str = "Downloading:";
    const ETA_TEXT: &str = "Estimated time left:";
    const XFER_TEXT: &str = "Transfer rate:";

    let style = UI_LEFT | UI_SMALLFONT | UI_DROPSHADOW;
    let uis = &ui.uis;

    let download_size = imp.cvar_variable_value("cl_downloadSize") as i32;
    let download_count = imp.cvar_variable_value("cl_downloadCount") as i32;
    let download_time = imp.cvar_variable_value("cl_downloadTime") as i32;

    let scale = ui_proportional_size_scale(style);
    let width = |s: &str| (ui_proportional_string_width(s) as f32 * scale) as i32;
    let left_width = width(DL_TEXT).max(width(ETA_TEXT)).max(width(XFER_TEXT)) + 16;

    uis.draw_proportional_string(imp, 8, 128, DL_TEXT, style, COLOR_WHITE);
    uis.draw_proportional_string(imp, 8, 160, ETA_TEXT, style, COLOR_WHITE);
    uis.draw_proportional_string(imp, 8, 224, XFER_TEXT, style, COLOR_WHITE);

    let s = if download_size > 0 {
        format!("{download_name} ({}%)", (download_count as f32 * 100.0 / download_size as f32) as i32)
    } else {
        download_name.to_owned()
    };

    uis.draw_proportional_string(imp, left_width, 128, &s, style, COLOR_WHITE);

    let dl_size = ui_readable_size(download_count);
    let total_size = ui_readable_size(download_size);

    if download_count < 4096 || download_time == 0 {
        uis.draw_proportional_string(imp, left_width, 160, "estimating", style, COLOR_WHITE);
        uis.draw_proportional_string(imp, left_width, 192, &format!("({dl_size} of {total_size} copied)"), style, COLOR_WHITE);
    } else {
        let elapsed = (uis.realtime - download_time) / 1000;
        let xfer_rate = if elapsed != 0 { download_count / elapsed } else { 0 };

        let xfer_rate_buf = ui_readable_size(xfer_rate);

        // extrapolate estimated completion time
        if download_size != 0 && xfer_rate != 0 {
            let n = download_size / xfer_rate; // estimated time for entire d/l in secs

            // we do it in K (/1024) because we'd overflow around 4MB
            let kb_total = download_size / 1024;
            let done = if kb_total != 0 { ((download_count / 1024) * n) / kb_total } else { 0 };
            let n = (n - done) * 1000;

            uis.draw_proportional_string(imp, left_width, 160, &ui_print_time(n), style, COLOR_WHITE);
            uis.draw_proportional_string(imp, left_width, 192, &format!("({dl_size} of {total_size} copied)"), style, COLOR_WHITE);
        } else {
            uis.draw_proportional_string(imp, left_width, 160, "estimating", style, COLOR_WHITE);
            let s = if download_size != 0 {
                format!("({dl_size} of {total_size} copied)")
            } else {
                format!("({dl_size} copied)")
            };
            uis.draw_proportional_string(imp, left_width, 192, &s, style, COLOR_WHITE);
        }

        if xfer_rate != 0 {
            uis.draw_proportional_string(imp, left_width, 224, &format!("{xfer_rate_buf}/Sec"), style, COLOR_WHITE);
        }
    }
}

/// `UI_DrawConnectScreen`: also overlaid on the cgame info screen during
/// loading to prevent it from blinking away too rapidly on local or lan
/// games.
pub fn ui_draw_connect_screen(ui: &mut Ui, imp: &mut dyn UiImport, overlay: bool) -> Q3Result<()> {
    qmenu::menu_cache(ui, imp)?;

    if !overlay {
        // draw the dialog background
        imp.r_set_color(Some(COLOR_WHITE));
        ui.uis.draw_handle_pic(imp, 0.0, 0.0, SCREEN_WIDTH as f32, SCREEN_HEIGHT as f32, ui.uis.menu_back_shader);
    }

    // see what information we should display
    let cstate = imp.get_client_state();

    let uis = &ui.uis;
    if let Some(info) = imp.get_config_string(CS_SERVERINFO as i32) {
        let s = format!("Loading {}", info::value_for_key(&info, "mapname"));
        uis.draw_proportional_string(imp, 320, 16, &s, UI_BIGFONT | UI_CENTER | UI_DROPSHADOW, COLOR_WHITE);
    }

    let small = UI_CENTER | UI_SMALLFONT | UI_DROPSHADOW;
    uis.draw_proportional_string(imp, 320, 64, &format!("Connecting to {}", cstate.servername), small, MENU_TEXT_COLOR);

    // display global MOTD at bottom
    let motd = info::value_for_key(&cstate.update_info_string, "motd");
    uis.draw_proportional_string(imp, SCREEN_WIDTH / 2, SCREEN_HEIGHT - 32, motd, small, MENU_TEXT_COLOR);

    // print any server info (server full, bad version, etc)
    if cstate.conn_state < ConnState::Connected {
        uis.draw_proportional_string_auto_wrapped(imp, 320, 192, 630, 20, &cstate.message_string, small, MENU_TEXT_COLOR);
    }

    if ui.connect.last_conn_state > cstate.conn_state {
        ui.connect.last_loading_text.clear();
    }
    ui.connect.last_conn_state = cstate.conn_state;

    let s = match cstate.conn_state {
        ConnState::Connecting => format!("Awaiting challenge...{}", cstate.connect_packet_count),
        ConnState::Challenging => format!("Awaiting connection...{}", cstate.connect_packet_count),
        ConnState::Connected => {
            let download_name = imp.cvar_variable_string("cl_downloadName");
            if !download_name.is_empty() {
                ui_display_download_info(ui, imp, &download_name);
                return Ok(());
            }
            "Awaiting gamestate...".to_owned()
        }
        _ => return Ok(()),
    };

    ui.uis.draw_proportional_string(imp, 320, 128, &s, small, COLOR_WHITE);

    // password required / connection rejected information goes here
    Ok(())
}

/// `UI_KeyConnect` (not called by the engine in 1.32).
pub fn ui_key_connect(imp: &mut dyn UiImport, key: i32) {
    if key == K_ESCAPE {
        imp.cmd_execute_text(ExecWhen::Append, "disconnect\n");
    }
}
