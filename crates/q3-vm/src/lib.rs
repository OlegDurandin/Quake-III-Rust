//! The Quake 3 virtual machine: loader and bytecode interpreter
//! (port of `qcommon/vm.c` and `qcommon/vm_interpreted.c`).
//!
//! QVM modules (`qagame`, `cgame`, `ui`) are 32-bit stack machine programs
//! produced by `lcc` + `q3asm`. The module's data segment is a power-of-two
//! sized block; every load and store is masked into it, so the VM can never
//! touch memory outside its image. Calls with negative addresses are system
//! calls into the engine.

mod opcodes;
pub mod traps;

use q3_common::error::{ComError, Q3Result};
use q3_shared::{com_dprintf, latin1};

pub use opcodes::Op;

/// `VM_MAGIC`.
pub const VM_MAGIC: i32 = 0x1272_1444;
/// ioq3 `VM_MAGIC_VER2`: the header adds the jump table target length,
/// the table following the lit segment (OpenArena's QVMs use it).
pub const VM_MAGIC_VER2: i32 = 0x1272_1445;
/// Size of the program stack at the top of the data image.
pub const STACK_SIZE: i32 = 0x20000;
/// Depth of the operand stack.
const MAX_OPSTACK: usize = 256;
/// Number of argument slots passed to a system call handler.
pub const MAX_SYSCALL_ARGS: usize = 16;
/// Maximum number of arguments to [`Vm::call`] (`callnum` plus nine).
pub const MAX_CALL_ARGS: usize = 10;

/// Arguments of a system call: `args[0]` is the call number, the rest are
/// the integer arguments as the module pushed them. Pointers are offsets
/// into the VM's data image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyscallArgs(pub [i32; MAX_SYSCALL_ARGS]);

impl SyscallArgs {
    /// The system call number.
    pub fn num(&self) -> i32 {
        self.0[0]
    }

    /// Argument `i` (1-based like the C `args[i]`).
    pub fn int(&self, i: usize) -> i32 {
        self.0[i]
    }

    /// Argument `i` reinterpreted as a float (`VMF`).
    pub fn float(&self, i: usize) -> f32 {
        f32::from_bits(self.0[i] as u32)
    }
}

/// The engine side of a VM: handles the module's system calls.
///
/// The handler receives the VM itself so it can read and write the module's
/// memory and may call back into the module (the C engine relies on this,
/// e.g. dropping a client from inside a game syscall).
pub trait SystemCalls {
    fn syscall(&mut self, vm: &mut Vm, args: &SyscallArgs) -> Q3Result<i32>;
}

impl<F: FnMut(&mut Vm, &SyscallArgs) -> Q3Result<i32>> SystemCalls for F {
    fn syscall(&mut self, vm: &mut Vm, args: &SyscallArgs) -> Q3Result<i32> {
        self(vm, args)
    }
}

#[derive(Debug, Clone, Copy)]
struct Instr {
    op: Op,
    arg: i32,
}

/// Parsed `vmHeader_t`.
#[derive(Debug, Clone, Copy)]
struct Header {
    instruction_count: i32,
    code_offset: i32,
    code_length: i32,
    data_offset: i32,
    data_length: i32,
    lit_length: i32,
    bss_length: i32,
}

impl Header {
    fn parse(image: &[u8], name: &str) -> Q3Result<Self> {
        let bad = || ComError::fatal(format!("{name} has bad header"));
        if image.len() < 32 {
            return Err(bad());
        }
        let w = |i: usize| i32::from_le_bytes(image[i * 4..i * 4 + 4].try_into().unwrap());
        // ioq3 fix: VM_MAGIC_VER2 images load too; the jump table targets
        // only serve ioq3's JIT, so the interpreter checks and ignores them
        let jtrg_length = match w(0) {
            VM_MAGIC => 0,
            VM_MAGIC_VER2 if image.len() >= 36 => w(8),
            _ => return Err(bad()),
        };
        let h = Header {
            instruction_count: w(1),
            code_offset: w(2),
            code_length: w(3),
            data_offset: w(4),
            data_length: w(5),
            lit_length: w(6),
            bss_length: w(7),
        };
        let in_file = |off: i32, len: i32| {
            off >= 0 && len >= 0 && (off as usize).checked_add(len as usize).is_some_and(|e| e <= image.len())
        };
        if h.bss_length < 0
            || jtrg_length < 0
            || h.data_length < 0
            || h.lit_length < 0
            || h.code_length <= 0
            || h.instruction_count <= 0
            || !in_file(h.code_offset, h.code_length)
            || !in_file(h.data_offset, h.data_length.saturating_add(h.lit_length))
        {
            return Err(bad());
        }
        Ok(h)
    }
}

/// A loaded virtual machine.
pub struct Vm {
    name: String,
    /// Decoded instructions, indexed by instruction number. Shared so the
    /// interpreter can keep a reference while handing `&mut self` to
    /// system calls.
    code: std::rc::Rc<[Instr]>,
    /// The data image. Its length is `data_mask + 1` plus 4 bytes of zero
    /// padding so a 4-byte load at the last masked address stays in bounds.
    data: Vec<u8>,
    data_mask: u32,
    /// Initialised data (data + lit segments) for [`Vm::restart`].
    initial_data: Vec<u8>,
    /// The VM may be recursively entered; this is the stack top for the next
    /// entry.
    program_stack: i32,
    stack_bottom: i32,
    /// Nesting depth of [`Vm::call`].
    call_depth: u32,
}

impl std::fmt::Debug for Vm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vm")
            .field("name", &self.name)
            .field("instructions", &self.code.len())
            .field("data_size", &(self.data_mask as usize + 1))
            .finish()
    }
}

fn vm_error(msg: impl Into<String>) -> ComError {
    ComError::drop(msg)
}

impl Vm {
    /// `VM_Create` for a bytecode image (the contents of `vm/<name>.qvm`).
    pub fn load(name: &str, image: &[u8]) -> Q3Result<Self> {
        let h = Header::parse(image, name)?;

        // round up to next power of 2 so all data operations can be mask
        // protected
        let total = h.data_length as u64 + h.lit_length as u64 + h.bss_length as u64;
        let data_len = total.max(1).next_power_of_two();
        if data_len > 1 << 30 {
            return Err(ComError::fatal(format!("{name}: data segment too large")));
        }
        let data_len = data_len as usize;
        let start = h.data_offset as usize;
        let initial_data = image[start..start + (h.data_length + h.lit_length) as usize].to_vec();

        let code = Self::decode(&h, image, name)?;

        let mut vm = Vm {
            name: name.to_owned(),
            code: code.into(),
            data: vec![0; data_len + 4],
            data_mask: (data_len - 1) as u32,
            initial_data,
            program_stack: data_len as i32,
            stack_bottom: data_len as i32 - STACK_SIZE,
            call_depth: 0,
        };
        vm.reset_data();
        com_dprintf!("{} loaded: {} instructions, {} bytes of data\n", name, vm.code.len(), data_len);
        Ok(vm)
    }

    /// `VM_PrepareInterpreter`: splits the byte stream into instructions and
    /// validates opcodes and branch targets.
    fn decode(h: &Header, image: &[u8], name: &str) -> Q3Result<Vec<Instr>> {
        let code = &image[h.code_offset as usize..(h.code_offset + h.code_length) as usize];
        let count = h.instruction_count as usize;
        let mut out = Vec::with_capacity(count);
        let mut pc = 0usize;
        while out.len() < count {
            let byte = *code
                .get(pc)
                .ok_or_else(|| ComError::fatal(format!("{name}: pc > header->codeLength")))?;
            let op = Op::from_u8(byte).ok_or_else(|| ComError::fatal(format!("{name}: bad opcode {byte}")))?;
            pc += 1;
            let arg = match op.operand_size() {
                4 => {
                    let b = code
                        .get(pc..pc + 4)
                        .ok_or_else(|| ComError::fatal(format!("{name}: truncated instruction")))?;
                    pc += 4;
                    i32::from_le_bytes(b.try_into().unwrap())
                }
                1 => {
                    let b = *code
                        .get(pc)
                        .ok_or_else(|| ComError::fatal(format!("{name}: truncated instruction")))?;
                    pc += 1;
                    i32::from(b)
                }
                _ => 0,
            };
            out.push(Instr { op, arg });
        }
        // conditional branches carry instruction numbers: validate them once
        for (i, ins) in out.iter().enumerate() {
            if ins.op.is_branch() && (ins.arg < 0 || ins.arg as usize >= count) {
                return Err(ComError::fatal(format!("{name}: bad branch target at instruction {i}")));
            }
        }
        // Preserve the second instruction as an independent jump target. A
        // fall-through local/constant word load needs only one dispatch.
        for i in 1..out.len() {
            if out[i].op == Op::Load4 {
                out[i - 1].op = match out[i - 1].op {
                    Op::Local => Op::LocalLoad4,
                    Op::Const => Op::ConstLoad4,
                    other => other,
                };
            }
        }
        Ok(out)
    }

    /// Clears the image and copies the initialised data back in.
    fn reset_data(&mut self) {
        self.data.fill(0);
        self.data[..self.initial_data.len()].copy_from_slice(&self.initial_data);
    }

    /// `VM_Restart`: reloads the data, keeping the code and allocation. This
    /// lets a server do a `map_restart` without changing memory allocation.
    pub fn restart(&mut self) {
        self.reset_data();
        self.program_stack = self.data_mask as i32 + 1;
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Size of the data image in bytes.
    pub fn data_size(&self) -> usize {
        self.data_mask as usize + 1
    }

    pub fn data_mask(&self) -> u32 {
        self.data_mask
    }

    pub fn instruction_count(&self) -> usize {
        self.code.len()
    }

    // ---------------------------------------------------------------------
    // memory access for system call handlers

    #[inline]
    fn range(&self, addr: i32, len: usize) -> Q3Result<std::ops::Range<usize>> {
        let base = (addr as u32 & self.data_mask) as usize;
        match base.checked_add(len) {
            Some(end) if end <= self.data_size() => Ok(base..end),
            _ => Err(vm_error(format!(
                "{}: memory access out of range ({addr:#x}, {len} bytes)",
                self.name
            ))),
        }
    }

    /// The byte range of `len` bytes at `addr` in [`Vm::memory`], checked.
    pub fn range_of(&self, addr: i32, len: usize) -> Q3Result<std::ops::Range<usize>> {
        self.range(addr, len)
    }

    /// The whole data image.
    pub fn memory(&self) -> &[u8] {
        &self.data[..self.data_size()]
    }

    pub fn memory_mut(&mut self) -> &mut [u8] {
        let n = self.data_size();
        &mut self.data[..n]
    }

    /// `len` bytes at VM address `addr` (`VM_ArgPtr`), bounds checked.
    #[inline]
    pub fn slice(&self, addr: i32, len: usize) -> Q3Result<&[u8]> {
        let r = self.range(addr, len)?;
        Ok(&self.data[r])
    }

    pub fn slice_mut(&mut self, addr: i32, len: usize) -> Q3Result<&mut [u8]> {
        let r = self.range(addr, len)?;
        Ok(&mut self.data[r])
    }

    pub fn read_i32(&self, addr: i32) -> Q3Result<i32> {
        Ok(i32::from_le_bytes(self.slice(addr, 4)?.try_into().unwrap()))
    }

    pub fn write_i32(&mut self, addr: i32, v: i32) -> Q3Result<()> {
        self.slice_mut(addr, 4)?.copy_from_slice(&v.to_le_bytes());
        Ok(())
    }

    pub fn read_f32(&self, addr: i32) -> Q3Result<f32> {
        self.read_i32(addr).map(|v| f32::from_bits(v as u32))
    }

    pub fn write_f32(&mut self, addr: i32, v: f32) -> Q3Result<()> {
        self.write_i32(addr, v.to_bits() as i32)
    }

    /// Reads a NUL-terminated string (Latin-1).
    pub fn read_cstr(&self, addr: i32) -> Q3Result<String> {
        let base = self.range(addr, 0)?.start;
        let mem = self.memory();
        let end = mem[base..]
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| vm_error(format!("{}: unterminated string at {addr:#x}", self.name)))?;
        Ok(latin1::decode(&mem[base..base + end]))
    }

    /// Writes `s` into a buffer of `size` bytes, truncating and
    /// NUL-terminating like `Q_strncpyz`.
    pub fn write_cstr(&mut self, addr: i32, s: &str, size: usize) -> Q3Result<()> {
        if size == 0 {
            return Ok(());
        }
        let buf = self.slice_mut(addr, size)?;
        latin1::encode_into(s, buf);
        Ok(())
    }

    /// Copies raw bytes into VM memory.
    pub fn write_bytes(&mut self, addr: i32, bytes: &[u8]) -> Q3Result<()> {
        self.slice_mut(addr, bytes.len())?.copy_from_slice(bytes);
        Ok(())
    }

    // ---------------------------------------------------------------------
    // interpreter

    #[inline]
    fn load4(&self, addr: i32) -> i32 {
        let a = (addr as u32 & self.data_mask) as usize;
        i32::from_le_bytes(self.data[a..a + 4].try_into().unwrap())
    }

    #[inline]
    fn store4(&mut self, addr: i32, v: i32) {
        let a = (addr as u32 & (self.data_mask & !3)) as usize;
        self.data[a..a + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// `VM_Call`: runs the module's `vmMain(callnum, args...)`.
    ///
    /// `args[0]` is the command number; at most [`MAX_CALL_ARGS`] values are
    /// passed, missing ones are zero.
    pub fn call(&mut self, handler: &mut dyn SystemCalls, args: &[i32]) -> Q3Result<i32> {
        let mut a = [0i32; MAX_CALL_ARGS];
        let n = args.len().min(MAX_CALL_ARGS);
        a[..n].copy_from_slice(&args[..n]);

        let stack_on_entry = self.program_stack;
        self.call_depth += 1;
        let r = self.interpret(handler, &a);
        self.call_depth -= 1;
        self.program_stack = stack_on_entry;
        r
    }

    fn interpret(&mut self, handler: &mut dyn SystemCalls, args: &[i32; MAX_CALL_ARGS]) -> Q3Result<i32> {
        let code = self.code.clone();
        let mut stack = [0i32; MAX_OPSTACK + 2];
        // stack[0] is a free slot so that a valid sp always has sp-1 valid
        let mut sp: usize = 0;
        let mut pc: usize = 0;
        let mut ps: i32 = self.program_stack;

        // set up the stack frame: callnum + 9 args, return stack, and the
        // -1 return address that terminates the loop
        ps -= 48;
        for (i, &v) in args.iter().enumerate() {
            self.store4(ps + 8 + 4 * i as i32, v);
        }
        self.store4(ps + 4, 0);
        self.store4(ps, -1);

        macro_rules! fail {
            ($($arg:tt)*) => {
                return Err(vm_error(format!("{}: {}", self.name, format!($($arg)*))))
            };
        }
        macro_rules! push {
            ($v:expr) => {{
                let v = $v;
                sp += 1;
                if sp > MAX_OPSTACK {
                    fail!("VM opStack overflow");
                }
                stack[sp] = v;
            }};
        }
        macro_rules! pop {
            () => {{
                if sp == 0 {
                    fail!("VM opStack underflow");
                }
                let v = stack[sp];
                sp -= 1;
                v
            }};
        }
        macro_rules! top {
            () => {{
                if sp == 0 {
                    fail!("VM opStack underflow");
                }
                &mut stack[sp]
            }};
        }
        macro_rules! binop {
            ($f:expr) => {{
                let r0 = pop!();
                let t = top!();
                *t = $f(*t, r0);
            }};
        }
        macro_rules! binopf {
            ($f:expr) => {{
                let r0 = f32::from_bits(pop!() as u32);
                let t = top!();
                *t = $f(f32::from_bits(*t as u32), r0).to_bits() as i32;
            }};
        }
        macro_rules! branch {
            ($arg:expr, $cond:expr) => {{
                let r0 = pop!();
                let r1 = pop!();
                if $cond(r1, r0) {
                    pc = $arg as usize;
                }
            }};
        }
        macro_rules! branchf {
            ($arg:expr, $cond:expr) => {{
                let r0 = f32::from_bits(pop!() as u32);
                let r1 = f32::from_bits(pop!() as u32);
                if $cond(r1, r0) {
                    pc = $arg as usize;
                }
            }};
        }

        loop {
            let Some(&Instr { op, arg }) = code.get(pc) else {
                fail!("VM pc out of range");
            };
            pc += 1;
            if ps <= self.stack_bottom {
                fail!("VM stack overflow");
            }
            if ps & 3 != 0 {
                fail!("VM program stack misaligned");
            }

            match op {
                Op::Undef | Op::Ignore => {}
                Op::Break => {}
                Op::Enter => {
                    ps -= arg;
                    // save old stack frame for debugging traces
                    self.store4(ps + 4, ps + arg);
                }
                Op::Leave => {
                    ps += arg;
                    let ret = self.load4(ps);
                    if ret == -1 {
                        break;
                    }
                    pc = ret as usize;
                }
                Op::Call => {
                    let target = pop!();
                    // save current program counter
                    self.store4(ps, pc as i32);
                    if target < 0 {
                        // system call: the arguments start at ps + 4, where
                        // the call number is written over the frame slot
                        self.program_stack = ps - 4;
                        let stomped = self.load4(ps + 4);
                        self.store4(ps + 4, -1 - target);
                        let mut sargs = [0i32; MAX_SYSCALL_ARGS];
                        for (i, a) in sargs.iter_mut().enumerate() {
                            *a = self.load4(ps + 4 + 4 * i as i32);
                        }
                        let r = handler.syscall(self, &SyscallArgs(sargs))?;
                        self.store4(ps + 4, stomped);
                        push!(r);
                        pc = self.load4(ps) as usize;
                    } else {
                        if target as usize >= code.len() {
                            fail!("VM call to invalid address {target}");
                        }
                        pc = target as usize;
                    }
                }
                Op::Push => push!(0),
                Op::Pop => {
                    pop!();
                }
                Op::Const => push!(arg),
                Op::Local => push!(arg.wrapping_add(ps)),
                Op::LocalLoad4 => {
                    push!(self.load4(arg.wrapping_add(ps)));
                    pc += 1;
                }
                Op::ConstLoad4 => {
                    push!(self.load4(arg));
                    pc += 1;
                }
                Op::Jump => {
                    let target = pop!();
                    if target < 0 || target as usize >= code.len() {
                        fail!("VM jump to invalid address {target}");
                    }
                    pc = target as usize;
                }

                Op::Eq => branch!(arg, |a, b| a == b),
                Op::Ne => branch!(arg, |a, b| a != b),
                Op::Lti => branch!(arg, |a: i32, b: i32| a < b),
                Op::Lei => branch!(arg, |a: i32, b: i32| a <= b),
                Op::Gti => branch!(arg, |a: i32, b: i32| a > b),
                Op::Gei => branch!(arg, |a: i32, b: i32| a >= b),
                Op::Ltu => branch!(arg, |a: i32, b: i32| (a as u32) < (b as u32)),
                Op::Leu => branch!(arg, |a: i32, b: i32| (a as u32) <= (b as u32)),
                Op::Gtu => branch!(arg, |a: i32, b: i32| (a as u32) > (b as u32)),
                Op::Geu => branch!(arg, |a: i32, b: i32| (a as u32) >= (b as u32)),
                Op::Eqf => branchf!(arg, |a, b| a == b),
                Op::Nef => branchf!(arg, |a, b| a != b),
                Op::Ltf => branchf!(arg, |a, b| a < b),
                Op::Lef => branchf!(arg, |a, b| a <= b),
                Op::Gtf => branchf!(arg, |a, b| a > b),
                Op::Gef => branchf!(arg, |a, b| a >= b),

                Op::Load1 => {
                    let t = top!();
                    *t = i32::from(self.data[(*t as u32 & self.data_mask) as usize]);
                }
                Op::Load2 => {
                    let t = top!();
                    let a = (*t as u32 & self.data_mask) as usize;
                    *t = i32::from(u16::from_le_bytes([self.data[a], self.data[a + 1]]));
                }
                Op::Load4 => {
                    let t = top!();
                    *t = self.load4(*t);
                }
                Op::Store1 => {
                    let v = pop!();
                    let addr = pop!();
                    self.data[(addr as u32 & self.data_mask) as usize] = v as u8;
                }
                Op::Store2 => {
                    let v = pop!();
                    let addr = pop!();
                    let a = (addr as u32 & (self.data_mask & !1)) as usize;
                    self.data[a..a + 2].copy_from_slice(&(v as u16).to_le_bytes());
                }
                Op::Store4 => {
                    let v = pop!();
                    let addr = pop!();
                    self.store4(addr, v);
                }
                Op::Arg => {
                    let v = pop!();
                    self.store4(arg + ps, v);
                }
                Op::BlockCopy => {
                    let src = pop!();
                    let dst = pop!();
                    let mask = self.data_mask as i32;
                    let srci = src & mask;
                    let desti = dst & mask;
                    let mut count = arg;
                    // copy range check
                    count = ((srci + count) & mask) - srci;
                    count = ((desti + count) & mask) - desti;
                    if (srci | desti | count) & 3 != 0 {
                        // ioq3 fix (VM_BlockCopy): any alignment is copied
                        // byte by byte; a range that wraps the data mask is
                        // an error. Newer compilers (OpenArena's QVMs) emit
                        // unaligned block copies that 1.32 rejected.
                        let (dest, src, n) = (dst as u32, src as u32, arg as u32);
                        let m = self.data_mask;
                        let in_range = |a: u32| a & m == a && a.checked_add(n).is_some_and(|e| e & m == e);
                        if !in_range(dest) || !in_range(src) {
                            fail!("OP_BLOCK_COPY out of range!");
                        }
                        self.data.copy_within(src as usize..(src + n) as usize, dest as usize);
                    } else {
                        // the original copies words from the end downwards
                        let mut i = count / 4 - 1;
                        while i >= 0 {
                            let w = self.load4(srci + i * 4);
                            self.store4(desti + i * 4, w);
                            i -= 1;
                        }
                    }
                }

                Op::Sex8 => {
                    let t = top!();
                    *t = i32::from(*t as i8);
                }
                Op::Sex16 => {
                    let t = top!();
                    *t = i32::from(*t as i16);
                }
                Op::Negi => {
                    let t = top!();
                    *t = t.wrapping_neg();
                }
                Op::Add => binop!(|a: i32, b: i32| a.wrapping_add(b)),
                Op::Sub => binop!(|a: i32, b: i32| a.wrapping_sub(b)),
                Op::Divi => {
                    if stack[sp] == 0 {
                        fail!("VM integer division by zero");
                    }
                    binop!(|a: i32, b: i32| a.wrapping_div(b))
                }
                Op::Divu => {
                    if stack[sp] == 0 {
                        fail!("VM integer division by zero");
                    }
                    binop!(|a: i32, b: i32| ((a as u32) / (b as u32)) as i32)
                }
                Op::Modi => {
                    if stack[sp] == 0 {
                        fail!("VM integer division by zero");
                    }
                    binop!(|a: i32, b: i32| a.wrapping_rem(b))
                }
                Op::Modu => {
                    if stack[sp] == 0 {
                        fail!("VM integer division by zero");
                    }
                    binop!(|a: i32, b: i32| ((a as u32) % (b as u32)) as i32)
                }
                Op::Muli => binop!(|a: i32, b: i32| a.wrapping_mul(b)),
                Op::Mulu => binop!(|a: i32, b: i32| (a as u32).wrapping_mul(b as u32) as i32),
                Op::Band => binop!(|a: i32, b: i32| a & b),
                Op::Bor => binop!(|a: i32, b: i32| a | b),
                Op::Bxor => binop!(|a: i32, b: i32| a ^ b),
                Op::Bcom => {
                    // the original interpreter wrote to the wrong slot here
                    let t = top!();
                    *t = !*t;
                }
                Op::Lsh => binop!(|a: i32, b: i32| a.wrapping_shl(b as u32)),
                Op::Rshi => binop!(|a: i32, b: i32| a.wrapping_shr(b as u32)),
                Op::Rshu => binop!(|a: i32, b: i32| (a as u32).wrapping_shr(b as u32) as i32),

                Op::Negf => {
                    let t = top!();
                    *t = (-f32::from_bits(*t as u32)).to_bits() as i32;
                }
                Op::Addf => binopf!(|a: f32, b: f32| a + b),
                Op::Subf => binopf!(|a: f32, b: f32| a - b),
                Op::Divf => binopf!(|a: f32, b: f32| a / b),
                Op::Mulf => binopf!(|a: f32, b: f32| a * b),
                Op::Cvif => {
                    let t = top!();
                    *t = (*t as f32).to_bits() as i32;
                }
                Op::Cvfi => {
                    let t = top!();
                    *t = f32::from_bits(*t as u32) as i32;
                }
            }
        }

        if sp != 1 {
            fail!("Interpreter error: opStack = {sp}");
        }
        Ok(stack[1])
    }
}

#[cfg(test)]
mod tests;
