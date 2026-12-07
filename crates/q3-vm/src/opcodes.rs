//! QVM opcodes (`opcode_t` in `vm_local.h`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    Undef,
    Ignore,
    Break,
    Enter,
    Leave,
    Call,
    Push,
    Pop,
    Const,
    Local,
    Jump,
    Eq,
    Ne,
    Lti,
    Lei,
    Gti,
    Gei,
    Ltu,
    Leu,
    Gtu,
    Geu,
    Eqf,
    Nef,
    Ltf,
    Lef,
    Gtf,
    Gef,
    Load1,
    Load2,
    Load4,
    Store1,
    Store2,
    Store4,
    Arg,
    BlockCopy,
    Sex8,
    Sex16,
    Negi,
    Add,
    Sub,
    Divi,
    Divu,
    Modi,
    Modu,
    Muli,
    Mulu,
    Band,
    Bor,
    Bxor,
    Bcom,
    Lsh,
    Rshi,
    Rshu,
    Negf,
    Addf,
    Subf,
    Divf,
    Mulf,
    Cvif,
    Cvfi,
    // Interpreter-only, never decoded from an opcode byte.
    LocalLoad4,
    ConstLoad4,
}

const ALL: [Op; 60] = [
    Op::Undef,
    Op::Ignore,
    Op::Break,
    Op::Enter,
    Op::Leave,
    Op::Call,
    Op::Push,
    Op::Pop,
    Op::Const,
    Op::Local,
    Op::Jump,
    Op::Eq,
    Op::Ne,
    Op::Lti,
    Op::Lei,
    Op::Gti,
    Op::Gei,
    Op::Ltu,
    Op::Leu,
    Op::Gtu,
    Op::Geu,
    Op::Eqf,
    Op::Nef,
    Op::Ltf,
    Op::Lef,
    Op::Gtf,
    Op::Gef,
    Op::Load1,
    Op::Load2,
    Op::Load4,
    Op::Store1,
    Op::Store2,
    Op::Store4,
    Op::Arg,
    Op::BlockCopy,
    Op::Sex8,
    Op::Sex16,
    Op::Negi,
    Op::Add,
    Op::Sub,
    Op::Divi,
    Op::Divu,
    Op::Modi,
    Op::Modu,
    Op::Muli,
    Op::Mulu,
    Op::Band,
    Op::Bor,
    Op::Bxor,
    Op::Bcom,
    Op::Lsh,
    Op::Rshi,
    Op::Rshu,
    Op::Negf,
    Op::Addf,
    Op::Subf,
    Op::Divf,
    Op::Mulf,
    Op::Cvif,
    Op::Cvfi,
];

impl Op {
    pub fn from_u8(b: u8) -> Option<Op> {
        ALL.get(b as usize).copied()
    }

    /// Bytes of immediate operand following the opcode byte.
    pub fn operand_size(self) -> usize {
        match self {
            Op::Enter | Op::Leave | Op::Const | Op::Local | Op::BlockCopy => 4,
            op if op.is_branch() => 4,
            Op::Arg => 1,
            _ => 0,
        }
    }

    /// Conditional branches, whose operand is an instruction number.
    pub fn is_branch(self) -> bool {
        (Op::Eq as u8..=Op::Gef as u8).contains(&(self as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_discriminants() {
        for (i, op) in ALL.iter().enumerate() {
            assert_eq!(*op as u8 as usize, i);
        }
        assert_eq!(Op::from_u8(59), Some(Op::Cvfi));
        assert_eq!(Op::from_u8(60), None);
    }
}
