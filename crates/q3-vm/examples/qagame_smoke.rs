//! Runs the real `qagame.qvm` through `GAME_INIT` with a minimal set of
//! system calls, to exercise the interpreter on actual game code.
//!
//! usage: cargo run -p q3-vm --example qagame_smoke -- <basepath>

use std::time::Instant;

use q3_common::cmd::CmdArgs;
use q3_common::cvar::Cvars;
use q3_common::error::{ComError, Q3Result};
use q3_common::fs::{FileSystem, FsConfig, FsMode};
use q3_shared::parse::Parser;
use q3_shared::{MAX_CVAR_VALUE_STRING, com_printf};
use q3_vm::{SyscallArgs, SystemCalls, Vm};

struct Game {
    cvars: Cvars,
    fs: FileSystem,
    args: CmdArgs,
    start: Instant,
    entities: String,
    entity_pos: usize,
    counts: std::collections::BTreeMap<i32, usize>,
}

impl Game {
    /// `Cvar_Update` into a `vmCvar_t` at `addr`.
    fn update_vmcvar(&self, vm: &mut Vm, addr: i32) -> Q3Result<()> {
        let handle = vm.read_i32(addr)?;
        let cv = self.cvars.by_handle(handle)?;
        if vm.read_i32(addr + 4)? == cv.modification_count() {
            return Ok(());
        }
        vm.write_i32(addr + 4, cv.modification_count())?;
        vm.write_f32(addr + 8, cv.value())?;
        vm.write_i32(addr + 12, cv.integer())?;
        vm.write_cstr(addr + 16, &cv.string(), MAX_CVAR_VALUE_STRING)
    }
}

impl SystemCalls for Game {
    fn syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
        *self.counts.entry(a.num()).or_default() += 1;
        Ok(match a.num() {
            0 => {
                com_printf!("{}", vm.read_cstr(a.int(1))?);
                0
            }
            1 => return Err(ComError::drop(vm.read_cstr(a.int(1))?)),
            2 => self.start.elapsed().as_millis() as i32,
            3 => {
                let name = vm.read_cstr(a.int(2))?;
                let value = vm.read_cstr(a.int(3))?;
                let cv = self.cvars.get(&name, &value, a.int(4) as u32);
                if a.int(1) != 0 {
                    let h = self.cvars.handle_of(&cv) as i32;
                    vm.write_i32(a.int(1), h)?;
                    vm.write_i32(a.int(1) + 4, -1)?;
                    self.update_vmcvar(vm, a.int(1))?;
                }
                0
            }
            4 => {
                self.update_vmcvar(vm, a.int(1))?;
                0
            }
            5 => {
                let (n, v) = (vm.read_cstr(a.int(1))?, vm.read_cstr(a.int(2))?);
                self.cvars.set(&n, &v);
                0
            }
            6 => self.cvars.variable_integer(&vm.read_cstr(a.int(1))?),
            7 => {
                let s = self.cvars.variable_string(&vm.read_cstr(a.int(1))?);
                vm.write_cstr(a.int(2), &s, a.int(3) as usize)?;
                0
            }
            8 => self.args.argc() as i32,
            9 => {
                let s = self.args.argv(a.int(1) as usize).to_owned();
                vm.write_cstr(a.int(2), &s, a.int(3) as usize)?;
                0
            }
            10 => {
                let name = vm.read_cstr(a.int(1))?;
                let mode = FsMode::from_i32(a.int(3)).ok_or_else(|| ComError::drop("bad mode"))?;
                let (h, len) = self.fs.fopen_by_mode(&name, mode)?;
                if a.int(2) != 0 {
                    vm.write_i32(a.int(2), h)?;
                }
                len
            }
            11 => {
                let len = a.int(2) as usize;
                let mut buf = vec![0u8; len];
                let n = self.fs.read(&mut buf, a.int(3))?;
                vm.write_bytes(a.int(1), &buf[..n])?;
                0
            }
            13 => {
                self.fs.fclose(a.int(1));
                0
            }
            37 => {
                // G_GET_ENTITY_TOKEN
                let mut p = Parser::new("entities", &self.entities[self.entity_pos..]);
                let tok = p.parse().to_owned();
                self.entity_pos += p.position().unwrap_or(self.entities.len() - self.entity_pos);
                vm.write_cstr(a.int(1), &tok, a.int(2) as usize)?;
                i32::from(!p.at_end() || !tok.is_empty())
            }
            100 => {
                let (dst, c, n) = (a.int(1), a.int(2) as u8, a.int(3) as usize);
                vm.slice_mut(dst, n)?.fill(c);
                dst
            }
            101 => {
                let n = a.int(3) as usize;
                let src = vm.slice(a.int(2), n)?.to_vec();
                vm.write_bytes(a.int(1), &src)?;
                a.int(1)
            }
            102 => {
                // strncpy
                let n = a.int(3) as usize;
                let mut src = vm.slice(a.int(2), n.min(vm.data_size() - (a.int(2) as usize)))?.to_vec();
                if let Some(z) = src.iter().position(|&b| b == 0) {
                    src[z..].fill(0);
                }
                src.resize(n, 0);
                vm.write_bytes(a.int(1), &src)?;
                a.int(1)
            }
            103 => a.float(1).sin().to_bits() as i32,
            104 => a.float(1).cos().to_bits() as i32,
            105 => a.float(1).atan2(a.float(2)).to_bits() as i32,
            106 => a.float(1).sqrt().to_bits() as i32,
            110 => a.float(1).floor().to_bits() as i32,
            111 => a.float(1).ceil().to_bits() as i32,
            _ => 0,
        })
    }
}

fn main() {
    let base = std::env::args().nth(1).expect("usage: qagame_smoke <basepath>");
    let mut cvars = Cvars::new();
    let cfg = FsConfig { base_path: base.clone(), home_path: base };
    let mut fs = FileSystem::new(&mut cvars, &cfg).unwrap_or_else(|e| panic!("{e}"));
    let image = fs.read_file("vm/qagame.qvm").expect("vm/qagame.qvm not found");
    let mut vm = Vm::load("qagame", &image).unwrap_or_else(|e| panic!("{e}"));
    println!("{vm:?}");

    let mut game = Game {
        cvars,
        fs,
        args: CmdArgs::default(),
        start: Instant::now(),
        entities: "{\n\"classname\" \"worldspawn\"\n\"message\" \"Rust test arena\"\n}\n".into(),
        entity_pos: 0,
        counts: Default::default(),
    };
    let t = Instant::now();
    // GAME_INIT( levelTime, randomSeed, restart )
    let r = vm.call(&mut game, &[0, 0, 12345, 0]);
    println!("\nGAME_INIT -> {r:?} in {:?}", t.elapsed());
    println!("syscalls used: {:?}", game.counts);
}
