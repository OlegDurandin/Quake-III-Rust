//! System call helpers shared by every module host (game, cgame, ui): typed
//! access to VM memory, `vmCvar_t` handling and the `TRAP_*` math/memory
//! calls. The modules number these calls differently, so the mapping from
//! syscall number to helper stays with each host.

use q3_common::cvar::Cvars;
use q3_common::error::Q3Result;
use q3_shared::MAX_CVAR_VALUE_STRING;
use q3_shared::math::{Vec3, angle_vectors, matrix_multiply, perpendicular_vector};
use q3_shared::state::Pod;

use crate::Vm;

impl Vm {
    /// Reads a `#[repr(C)]` value from VM memory.
    #[inline]
    pub fn read_pod<T: Pod>(&self, addr: i32) -> Q3Result<T> {
        Ok(T::read_from(self.slice(addr, size_of::<T>())?).expect("length checked"))
    }

    /// Writes a `#[repr(C)]` value into VM memory.
    pub fn write_pod<T: Pod>(&mut self, addr: i32, v: &T) -> Q3Result<()> {
        v.write_to(self.slice_mut(addr, size_of::<T>())?);
        Ok(())
    }

    pub fn read_vec3(&self, addr: i32) -> Q3Result<Vec3> {
        self.read_pod(addr)
    }

    pub fn write_vec3(&mut self, addr: i32, v: Vec3) -> Q3Result<()> {
        self.write_pod(addr, &v)
    }
}

/// `Cvar_Update`: refreshes the `vmCvar_t` at `addr` if the cvar changed.
pub fn cvar_update(vm: &mut Vm, cvars: &Cvars, addr: i32) -> Q3Result<()> {
    let handle = vm.read_i32(addr)?;
    let cv = cvars.by_handle(handle)?;
    if vm.read_i32(addr + 4)? == cv.modification_count() {
        return Ok(()); // variable might have been cleared by a cvar_restart
    }
    if cv.string().len() + 1 > MAX_CVAR_VALUE_STRING {
        q3_shared::com_dprintf!(
            "Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING\n",
            cv.string(),
            cv.string().len()
        );
    }
    vm.write_i32(addr + 4, cv.modification_count())?;
    vm.write_f32(addr + 8, cv.value())?;
    vm.write_i32(addr + 12, cv.integer())?;
    vm.write_cstr(addr + 16, &cv.string(), MAX_CVAR_VALUE_STRING)
}

/// `Cvar_Register`: creates the cvar and, if `addr` is non-zero, binds the
/// `vmCvar_t` there to it.
pub fn cvar_register(vm: &mut Vm, cvars: &mut Cvars, addr: i32, name: i32, default: i32, flags: i32) -> Q3Result<()> {
    let name = vm.read_cstr(name)?;
    let default = vm.read_cstr(default)?;
    let cv = cvars.get(&name, &default, flags as u32);
    if addr == 0 {
        return Ok(());
    }
    let handle = cvars.handle_of(&cv) as i32;
    vm.write_i32(addr, handle)?;
    vm.write_i32(addr + 4, -1)?;
    cvar_update(vm, cvars, addr)
}

/// `Cvar_VariableStringBuffer` into VM memory.
pub fn cvar_string_buffer(vm: &mut Vm, cvars: &Cvars, name: i32, buf: i32, size: i32) -> Q3Result<()> {
    let s = cvars.variable_string(&vm.read_cstr(name)?);
    vm.write_cstr(buf, &s, size.max(0) as usize)
}

/// `TRAP_MEMSET`.
pub fn memset(vm: &mut Vm, dst: i32, c: i32, n: i32) -> Q3Result<()> {
    vm.slice_mut(dst, n.max(0) as usize)?.fill(c as u8);
    Ok(())
}

/// `TRAP_MEMCPY` (overlap is handled like `memmove`).
pub fn memcpy(vm: &mut Vm, dst: i32, src: i32, n: i32) -> Q3Result<()> {
    let n = n.max(0) as usize;
    let s = vm.range_of(src, n)?;
    let d = vm.range_of(dst, n)?;
    vm.memory_mut().copy_within(s, d.start);
    Ok(())
}

/// `TRAP_STRNCPY`: C `strncpy`, padding with zeros.
pub fn strncpy(vm: &mut Vm, dst: i32, src: i32, n: i32) -> Q3Result<i32> {
    let n = n.max(0) as usize;
    let s = vm.range_of(src, 0)?.start;
    let mem = vm.memory();
    let avail = &mem[s..mem.len().min(s + n)];
    let len = avail.iter().position(|&b| b == 0).unwrap_or(avail.len());
    let mut out = avail[..len].to_vec();
    out.resize(n, 0);
    vm.write_bytes(dst, &out)?;
    Ok(dst)
}

/// A float result as the int a system call returns.
#[inline]
pub fn float_as_int(f: f32) -> i32 {
    f.to_bits() as i32
}

/// The float math traps; C computes them in `double`.
pub fn sin(x: f32) -> i32 {
    float_as_int((x as f64).sin() as f32)
}

pub fn cos(x: f32) -> i32 {
    float_as_int((x as f64).cos() as f32)
}

pub fn atan2(y: f32, x: f32) -> i32 {
    float_as_int((y as f64).atan2(x as f64) as f32)
}

pub fn sqrt(x: f32) -> i32 {
    float_as_int((x as f64).sqrt() as f32)
}

pub fn floor(x: f32) -> i32 {
    float_as_int(x.floor())
}

pub fn ceil(x: f32) -> i32 {
    float_as_int(x.ceil())
}

/// `TRAP_MATRIXMULTIPLY( in1, in2, out )` on `float[3][3]`.
pub fn matrix_multiply_trap(vm: &mut Vm, a: i32, b: i32, out: i32) -> Q3Result<()> {
    let m1: [[f32; 3]; 3] = [vm.read_vec3(a)?.0, vm.read_vec3(a + 12)?.0, vm.read_vec3(a + 24)?.0];
    let m2: [[f32; 3]; 3] = [vm.read_vec3(b)?.0, vm.read_vec3(b + 12)?.0, vm.read_vec3(b + 24)?.0];
    let r = matrix_multiply(&m1, &m2);
    for (i, row) in r.iter().enumerate() {
        vm.write_vec3(out + 12 * i as i32, Vec3(*row))?;
    }
    Ok(())
}

/// `TRAP_ANGLEVECTORS( angles, forward, right, up )`; null outputs are
/// skipped.
pub fn angle_vectors_trap(vm: &mut Vm, angles: i32, f: i32, r: i32, u: i32) -> Q3Result<()> {
    let (fw, rt, up) = angle_vectors(vm.read_vec3(angles)?);
    for (addr, v) in [(f, fw), (r, rt), (u, up)] {
        if addr != 0 {
            vm.write_vec3(addr, v)?;
        }
    }
    Ok(())
}

/// `TRAP_PERPENDICULARVECTOR( dst, src )`.
pub fn perpendicular_vector_trap(vm: &mut Vm, dst: i32, src: i32) -> Q3Result<()> {
    let v = perpendicular_vector(vm.read_vec3(src)?);
    vm.write_vec3(dst, v)
}
