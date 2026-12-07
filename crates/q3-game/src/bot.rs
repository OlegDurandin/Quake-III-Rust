//! Arena and bot definitions, console commands and delayed bot entry.
use crate::game::Game;
use crate::{GameImport, Q3Result};
use q3_common::fs::FsMode;
use q3_shared::info::{set_value_for_key, value_for_key};
use q3_shared::parse::Parser;

#[derive(Debug, Default)]
pub struct State {
    bots: Vec<String>,
    arenas: Vec<String>,
    queue: Vec<(usize, i32)>,
    next_population_check: i32,
}

fn definitions(imp: &mut dyn GameImport, default_file: &str, extension: &str, cvar: &str, max: usize) -> Vec<String> {
    let custom = imp.cvar_variable_string(cvar);
    let primary = if custom.is_empty() { default_file.into() } else { custom };
    let mut files = vec![primary];
    files.extend(
        imp.fs_get_file_list("scripts", extension, 4096)
            .into_iter()
            .map(|name| format!("scripts/{name}")),
    );
    let mut entries = Vec::new();
    for file in files {
        let (handle, len) = imp.fs_fopen_file(&file, FsMode::Read);
        if handle == 0 {
            continue;
        }
        if !(1..=131072).contains(&len) {
            imp.fs_fclose_file(handle);
            continue;
        }
        let mut bytes = vec![0; len as usize];
        let count = imp.fs_read(&mut bytes, handle);
        imp.fs_fclose_file(handle);
        let text = String::from_utf8_lossy(&bytes[..count]);
        let mut p = Parser::new(&file, &text);
        while entries.len() < max && p.parse() == "{" {
            let mut info = String::new();
            loop {
                let key = p.parse().to_owned();
                if key == "}" {
                    entries.push(info);
                    break;
                }
                if key.is_empty() {
                    break;
                }
                let value = p.parse_ext(false);
                let _ = set_value_for_key(&mut info, &key, if value.is_empty() { "<NULL>" } else { value });
            }
        }
    }
    entries
}

pub fn g_get_arena_info_by_map(g: &Game, map: &str) -> Option<String> {
    g.bot
        .arenas
        .iter()
        .find(|i| value_for_key(i, "map").eq_ignore_ascii_case(map))
        .cloned()
}

pub fn g_get_bot_info_by_name(g: &Game, name: &str) -> Option<String> {
    g.bot
        .bots
        .iter()
        .find(|i| value_for_key(i, "name").eq_ignore_ascii_case(name))
        .cloned()
}

pub fn g_check_bot_spawn(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    check_population(g, imp)?;
    while let Some(i) = g.bot.queue.iter().position(|&(_, at)| at <= g.level.time) {
        let (client, _) = g.bot.queue.remove(i);
        crate::client::client_begin(g, imp, client)?;
    }
    Ok(())
}

fn check_population(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    use q3_bg::*;
    if g.level.intermissiontime != 0 || g.level.time < g.bot.next_population_check {
        return Ok(());
    }
    g.bot.next_population_check = g.level.time + 10000;
    let requested = imp.cvar_variable_integer_value("bot_minplayers");
    if requested <= 0 {
        return Ok(());
    }
    let mode = g.cv.g_gametype.integer;
    let (teams, slots): (&[i32], usize) = match mode {
        GT_TEAM | GT_CTF => (&[TEAM_RED, TEAM_BLUE], g.level.maxclients / 2),
        GT_FFA | GT_TOURNAMENT => (&[TEAM_FREE], g.level.maxclients),
        _ => return Ok(()),
    };
    let min = (requested as usize).min(slots.saturating_sub(1));
    for &team in teams {
        let roster: Vec<_> = (0..g.level.maxclients)
            .filter(|&i| {
                g.clients[i].pers.connected != crate::local::ClientConnected::Disconnected
                    && (mode == GT_TOURNAMENT || g.clients[i].sess.session_team == team)
            })
            .collect();
        if roster.len() < min {
            let candidates: Vec<_> = g
                .bot
                .bots
                .iter()
                .enumerate()
                .filter(|(_, info)| {
                    !roster.iter().any(|&i| {
                        g.clients[i]
                            .pers
                            .netname
                            .eq_ignore_ascii_case(value_for_key(info, "name"))
                    })
                })
                .map(|(i, _)| i)
                .collect();
            if !candidates.is_empty() {
                let i = candidates[g.rand() as usize % candidates.len()];
                let info = g.bot.bots[i].clone();
                let skill = imp.cvar_variable_integer_value("g_spSkill").clamp(1, 5) as f32;
                add_bot(g, imp, &info, skill, crate::team::team_name(team), "", 0)?;
            }
        } else if roster.len() > min {
            let bot = roster
                .into_iter()
                .filter(|&i| imp.gentity(i).r.sv_flags & q3_shared::game::SVF_BOT != 0)
                .min_by_key(|&i| g.clients[i].sess.session_team != TEAM_SPECTATOR);
            if let Some(i) = bot {
                imp.drop_client(i, "removed to maintain bot_minplayers");
            }
        }
    }
    Ok(())
}

pub fn g_remove_queued_bot_begin(g: &mut Game, client: usize) {
    g.bot.queue.retain(|&(i, _)| i != client);
}

pub fn svcmd_add_bot_f(g: &mut Game, imp: &mut dyn GameImport) -> Q3Result<()> {
    let name = imp.argv(1);
    let Some(bot) = g_get_bot_info_by_name(g, &name) else {
        imp.print(&format!("Unknown bot '{name}'\n"));
        return Ok(());
    };
    let skill = imp
        .argv(2)
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .unwrap_or(4.)
        .clamp(1., 5.);
    let team = imp.argv(3);
    let delay = imp.argv(4).parse::<i32>().unwrap_or(0);
    let altname = imp.argv(5);
    add_bot(g, imp, &bot, skill, &team, &altname, delay)
}

fn add_bot(
    g: &mut Game,
    imp: &mut dyn GameImport,
    bot: &str,
    skill: f32,
    team: &str,
    altname: &str,
    delay: i32,
) -> Q3Result<()> {
    let mut info = String::new();
    for (key, value) in [
        (
            "name",
            if altname.is_empty() {
                value_for_key(&bot, "name")
            } else {
                &altname
            },
        ),
        ("skill", &skill.to_string()),
        ("model", value_for_key(&bot, "model")),
        ("characterfile", value_for_key(&bot, "aifile")),
        ("team", &team),
        ("rate", "25000"),
        ("snaps", "20"),
    ] {
        if set_value_for_key(&mut info, key, value).is_err() {
            return Ok(());
        }
    }
    let Some(client) = imp.bot_allocate_client() else {
        imp.print("Unable to add bot: all slots are in use.\n");
        return Ok(());
    };
    imp.set_userinfo(client, &info);
    if let Some(reason) = crate::client::client_connect(g, imp, client, true, true)? {
        imp.print(&reason);
        imp.bot_free_client(client);
    } else if delay > 0 {
        g.bot.queue.push((client, g.level.time.saturating_add(delay)));
    } else {
        crate::client::client_begin(g, imp, client)?;
    }
    Ok(())
}

pub fn svcmd_bot_list_f(g: &Game, imp: &mut dyn GameImport) {
    for info in &g.bot.bots {
        imp.print(&format!(
            "{} {}\n",
            value_for_key(info, "name"),
            value_for_key(info, "aifile")
        ));
    }
}

pub fn g_init_bots(g: &mut Game, imp: &mut dyn GameImport, _restart: bool) -> Q3Result<()> {
    g.bot.bots = definitions(imp, "scripts/bots.txt", ".bot", "g_botsFile", q3_bg::MAX_BOTS);
    g.bot.arenas = definitions(imp, "scripts/arenas.txt", ".arena", "g_arenasFile", q3_bg::MAX_ARENAS);
    imp.cvar_register(None, "bot_minplayers", "0", q3_common::cvar::flags::SERVERINFO);
    g.bot.next_population_check = g.level.time + 10000;
    g.bot.queue.clear();
    Ok(())
}
