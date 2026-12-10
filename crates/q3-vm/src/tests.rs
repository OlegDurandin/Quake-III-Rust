use super::*;

/// Builds a QVM image from instructions (operands are instruction numbers
/// for branches and calls, as `q3asm` emits them).
fn assemble(code: &[(Op, i32)], data: &[i32], bss: i32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(op, arg) in code {
        bytes.push(op as u8);
        match op.operand_size() {
            4 => bytes.extend_from_slice(&arg.to_le_bytes()),
            1 => bytes.push(arg as u8),
            _ => {}
        }
    }
    let data_bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
    let code_offset = 32;
    let data_offset = code_offset + bytes.len() as i32;
    let header = [
        VM_MAGIC,
        code.len() as i32,
        code_offset,
        bytes.len() as i32,
        data_offset,
        data_bytes.len() as i32,
        0,
        bss,
    ];
    let mut image: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
    image.extend(bytes);
    image.extend(data_bytes);
    image
}

fn no_syscalls(_: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
    panic!("unexpected syscall {}", a.num());
}

const BSS: i32 = 0x30000;

#[test]
fn arithmetic_and_args() {
    // vmMain(cmd, a, b) = (a + b) * cmd
    let code = [
        (Op::Enter, 8),
        (Op::Local, 20), // a: callnum is at frame size + 8
        (Op::Load4, 0),
        (Op::Local, 24),
        (Op::Load4, 0),
        (Op::Add, 0),
        (Op::Local, 16), // callnum
        (Op::Load4, 0),
        (Op::Muli, 0),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[], BSS)).unwrap();
    assert_eq!(vm.call(&mut no_syscalls, &[3, 4, 5]).unwrap(), 27);
    // reentrant state is restored
    assert_eq!(vm.call(&mut no_syscalls, &[2, 1, 1]).unwrap(), 4);
}

#[test]
fn jump_into_predecoded_word_load() {
    // The jump lands on LOAD4 with address 4 already on the stack.
    let code = [
        (Op::Enter, 8),
        (Op::Const, 4),
        (Op::Const, 5),
        (Op::Jump, 0),
        (Op::Const, 0),
        (Op::Load4, 0),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[13, 27], BSS)).unwrap();
    assert_eq!(vm.call(&mut no_syscalls, &[]).unwrap(), 27);
}

#[test]
fn branches_and_floats() {
    // returns 1 if float arg a > 2.5 else 0
    let code = [
        (Op::Enter, 8),
        (Op::Local, 20),
        (Op::Load4, 0),
        (Op::Const, 2.5f32.to_bits() as i32),
        (Op::Gtf, 7),
        (Op::Const, 0),
        (Op::Leave, 8),
        (Op::Const, 1),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[], BSS)).unwrap();
    assert_eq!(vm.call(&mut no_syscalls, &[0, 3.0f32.to_bits() as i32]).unwrap(), 1);
    assert_eq!(vm.call(&mut no_syscalls, &[0, 1.0f32.to_bits() as i32]).unwrap(), 0);
}

#[test]
fn syscalls_and_memory() {
    // calls syscall -1 (number 0) with the address of a data string, then
    // returns its result + 1
    let code = [
        (Op::Enter, 16),
        (Op::Const, 0), // address of the string in data
        (Op::Arg, 8),
        (Op::Const, -1),
        (Op::Call, 0),
        (Op::Const, 1),
        (Op::Add, 0),
        (Op::Leave, 16),
    ];
    let hello = i32::from_le_bytes(*b"hi!\0");
    let mut vm = Vm::load("t", &assemble(&code, &[hello], BSS)).unwrap();
    let mut seen = String::new();
    let mut handler = |vm: &mut Vm, a: &SyscallArgs| -> Q3Result<i32> {
        assert_eq!(a.num(), 0);
        seen = vm.read_cstr(a.int(1))?;
        Ok(41)
    };
    assert_eq!(vm.call(&mut handler, &[0]).unwrap(), 42);
    assert_eq!(seen, "hi!");
}

#[test]
fn recursive_entry_from_syscall() {
    // vmMain(n): if n == 0 return 100; else return syscall(n - 1) + 1
    // the syscall re-enters vmMain(n - 1)
    let code = [
        (Op::Enter, 16),
        (Op::Local, 24), // callnum (n)
        (Op::Load4, 0),
        (Op::Const, 0),
        (Op::Ne, 7),
        (Op::Const, 100),
        (Op::Leave, 16),
        (Op::Local, 24), // 7
        (Op::Load4, 0),
        (Op::Const, 1),
        (Op::Sub, 0),
        (Op::Arg, 8),
        (Op::Const, -1),
        (Op::Call, 0),
        (Op::Const, 1),
        (Op::Add, 0),
        (Op::Leave, 16),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[], BSS)).unwrap();
    struct Reenter;
    impl SystemCalls for Reenter {
        fn syscall(&mut self, vm: &mut Vm, a: &SyscallArgs) -> Q3Result<i32> {
            vm.call(self, &[a.int(1)])
        }
    }
    assert_eq!(vm.call(&mut Reenter, &[5]).unwrap(), 105);
    // the stack is fully unwound
    assert_eq!(vm.program_stack, vm.data_size() as i32);
}

#[test]
fn errors_instead_of_crashes() {
    let code = [(Op::Enter, 8), (Op::Const, 1), (Op::Const, 0), (Op::Divi, 0), (Op::Leave, 8)];
    let mut vm = Vm::load("t", &assemble(&code, &[], BSS)).unwrap();
    assert!(vm.call(&mut no_syscalls, &[0]).is_err());

    let code = [(Op::Enter, 8), (Op::Const, 99999), (Op::Jump, 0), (Op::Leave, 8)];
    let mut vm = Vm::load("t", &assemble(&code, &[], BSS)).unwrap();
    assert!(vm.call(&mut no_syscalls, &[0]).is_err());

    // bad branch target is rejected at load time
    let code = [(Op::Const, 1), (Op::Const, 1), (Op::Eq, 50)];
    assert!(Vm::load("t", &assemble(&code, &[], BSS)).is_err());
}

#[test]
fn block_copy() {
    // copies data words 0..2 to bss and returns the second copied word
    let code = [
        (Op::Enter, 8),
        (Op::Const, 0x100), // dest
        (Op::Const, 0),     // src
        (Op::BlockCopy, 8),
        (Op::Const, 0x104),
        (Op::Load4, 0),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[7, 9], BSS)).unwrap();
    assert_eq!(vm.call(&mut no_syscalls, &[0]).unwrap(), 9);
}

/// ioq3 fix: an unaligned block copy copies bytes instead of failing; a
/// range past the data mask is still an error.
#[test]
fn block_copy_unaligned() {
    // copies 5 bytes from data offset 1 to 0x101 and returns the word at
    // 0x100 (data bytes 7,0,0,0, 9,0,0,0: bytes 1..6 are 0,0,0,9,0)
    let code = [
        (Op::Enter, 8),
        (Op::Const, 0x101), // dest
        (Op::Const, 1),     // src
        (Op::BlockCopy, 5),
        (Op::Const, 0x104),
        (Op::Load4, 0),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[7, 9], BSS)).unwrap();
    // 0x101..0x106 = 0,0,0,9,0 so the word at 0x104 has 9 in its low byte
    assert_eq!(vm.call(&mut no_syscalls, &[0]).unwrap(), 9);

    let code = [
        (Op::Enter, 8),
        (Op::Const, -3), // dest wraps the mask
        (Op::Const, 1),
        (Op::BlockCopy, 5),
        (Op::Leave, 8),
    ];
    let mut vm = Vm::load("t", &assemble(&code, &[7, 9], BSS)).unwrap();
    assert!(vm.call(&mut no_syscalls, &[0]).is_err());
}

/// Loads the real game modules if a built copy is available next to the
/// original source tree.
#[test]
fn load_real_modules() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3/vm");
    for name in ["qagame", "cgame", "ui"] {
        let Ok(image) = std::fs::read(dir.join(format!("{name}.qvm"))) else { return };
        let vm = Vm::load(name, &image).unwrap();
        assert!(vm.instruction_count() > 10000, "{name}");
        assert!(vm.data_size().is_power_of_two());
    }
}

/// ioq3 `VM_MAGIC_VER2`: OpenArena's QVMs load (skips without the
/// OpenArena data next to the repository); a negative jump table length
/// is a bad header.
#[test]
fn magic_ver2_images_load() {
    let mut image = assemble(&[(Op::Enter, 8), (Op::Const, 7), (Op::Leave, 8)], &[], 0);
    image[0..4].copy_from_slice(&VM_MAGIC_VER2.to_le_bytes());
    // the 1.32 header is 32 bytes; make room for jtrgLength = 0
    let mut v2 = image[..32].to_vec();
    v2.extend_from_slice(&0i32.to_le_bytes());
    v2.extend_from_slice(&image[32..]);
    let code_offset = i32::from_le_bytes(v2[8..12].try_into().unwrap()) + 4;
    let data_offset = i32::from_le_bytes(v2[16..20].try_into().unwrap()) + 4;
    v2[8..12].copy_from_slice(&code_offset.to_le_bytes());
    v2[16..20].copy_from_slice(&data_offset.to_le_bytes());
    assert!(Vm::load("v2", &v2).is_ok());
    v2[32..36].copy_from_slice(&(-4i32).to_le_bytes());
    assert!(Vm::load("v2", &v2).is_err());

    let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../OpenArena/baseoa/pak6-patch088.pk3");
    let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else { return };
    for name in ["vm/ui.qvm", "vm/cgame.qvm", "vm/qagame.qvm"] {
        let image = zip.read(zip.find(name).unwrap()).unwrap();
        assert_eq!(i32::from_le_bytes(image[0..4].try_into().unwrap()), VM_MAGIC_VER2);
        Vm::load(name, &image).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}
