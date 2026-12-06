//! Adaptive Huffman coding (`huffman.c`).
//!
//! The network protocol depends on the exact tree shape this algorithm
//! produces, so the original is followed step by step. Nodes live in an
//! arena and are referred to by index; the C `node_t **head` pointers become
//! indexes into a slot table that doubles as a free list.

const HMAX: usize = 256;
/// Not Yet Transmitted.
pub const NYT: usize = HMAX;
const INTERNAL_NODE: usize = HMAX + 1;
const MAX_NODES: usize = 768;
const NONE: usize = usize::MAX;

#[derive(Debug, Clone, Copy)]
struct Node {
    left: usize,
    right: usize,
    parent: usize,
    /// Doubly-linked list in weight order.
    next: usize,
    prev: usize,
    /// Slot holding the highest-ranked node of this weight.
    head: usize,
    weight: i32,
    symbol: usize,
}

impl Default for Node {
    fn default() -> Self {
        Node { left: NONE, right: NONE, parent: NONE, next: NONE, prev: NONE, head: NONE, weight: 0, symbol: 0 }
    }
}

/// One adaptive Huffman tree (`huff_t`).
#[derive(Clone)]
pub struct Huff {
    tree: usize,
    lhead: usize,
    loc: [usize; HMAX + 1],
    /// Head of the free slot chain (`freelist`).
    freelist: usize,
    nodes: Vec<Node>,
    /// `nodePtrs`: each slot holds a node index, or the next free slot.
    slots: Vec<usize>,
}

impl Default for Huff {
    fn default() -> Self {
        Self::new()
    }
}

/// Bit cursor over a byte buffer. Reads past the end yield zero bits and
/// writes past the end are dropped, so corrupt input cannot panic.
pub struct BitCursor {
    pub bit: usize,
}

#[inline]
pub fn put_bit(buf: &mut [u8], bit: usize, value: u8) {
    let byte = bit >> 3;
    if let Some(b) = buf.get_mut(byte) {
        if bit & 7 == 0 {
            *b = 0;
        }
        *b |= (value & 1) << (bit & 7);
    }
}

#[inline]
pub fn get_bit(buf: &[u8], bit: usize) -> u8 {
    buf.get(bit >> 3).map_or(0, |b| (b >> (bit & 7)) & 1)
}

impl Huff {
    /// A tree containing only the NYT node.
    pub fn new() -> Self {
        let mut h = Huff {
            tree: 0,
            lhead: 0,
            loc: [NONE; HMAX + 1],
            freelist: NONE,
            nodes: Vec::with_capacity(MAX_NODES),
            slots: Vec::with_capacity(MAX_NODES),
        };
        h.nodes.push(Node { symbol: NYT, ..Default::default() });
        h.loc[NYT] = 0;
        h
    }

    fn get_ppnode(&mut self) -> usize {
        if self.freelist == NONE {
            self.slots.push(NONE);
            self.slots.len() - 1
        } else {
            let s = self.freelist;
            self.freelist = self.slots[s];
            s
        }
    }

    fn free_ppnode(&mut self, slot: usize) {
        self.slots[slot] = self.freelist;
        self.freelist = slot;
    }

    /// Swaps the location of two nodes in the tree.
    fn swap(&mut self, n1: usize, n2: usize) {
        let par1 = self.nodes[n1].parent;
        let par2 = self.nodes[n2].parent;
        if par1 != NONE {
            if self.nodes[par1].left == n1 {
                self.nodes[par1].left = n2;
            } else {
                self.nodes[par1].right = n2;
            }
        } else {
            self.tree = n2;
        }
        if par2 != NONE {
            if self.nodes[par2].left == n2 {
                self.nodes[par2].left = n1;
            } else {
                self.nodes[par2].right = n1;
            }
        } else {
            self.tree = n1;
        }
        self.nodes[n1].parent = par2;
        self.nodes[n2].parent = par1;
    }

    /// Swaps two nodes in the linked list (updates ranks).
    fn swaplist(&mut self, n1: usize, n2: usize) {
        let t = self.nodes[n1].next;
        self.nodes[n1].next = self.nodes[n2].next;
        self.nodes[n2].next = t;
        let t = self.nodes[n1].prev;
        self.nodes[n1].prev = self.nodes[n2].prev;
        self.nodes[n2].prev = t;

        if self.nodes[n1].next == n1 {
            self.nodes[n1].next = n2;
        }
        if self.nodes[n2].next == n2 {
            self.nodes[n2].next = n1;
        }
        for n in [n1, n2] {
            let next = self.nodes[n].next;
            if next != NONE {
                self.nodes[next].prev = n;
            }
        }
        for n in [n1, n2] {
            let prev = self.nodes[n].prev;
            if prev != NONE {
                self.nodes[prev].next = n;
            }
        }
    }

    fn increment(&mut self, node: usize) {
        if node == NONE {
            return;
        }
        let next = self.nodes[node].next;
        if next != NONE && self.nodes[next].weight == self.nodes[node].weight {
            let lnode = self.slots[self.nodes[node].head];
            if lnode != self.nodes[node].parent {
                self.swap(lnode, node);
            }
            self.swaplist(lnode, node);
        }
        let prev = self.nodes[node].prev;
        let head = self.nodes[node].head;
        if prev != NONE && self.nodes[prev].weight == self.nodes[node].weight {
            self.slots[head] = prev;
        } else {
            self.slots[head] = NONE;
            self.free_ppnode(head);
        }
        self.nodes[node].weight += 1;
        let next = self.nodes[node].next;
        if next != NONE && self.nodes[next].weight == self.nodes[node].weight {
            self.nodes[node].head = self.nodes[next].head;
        } else {
            let s = self.get_ppnode();
            self.nodes[node].head = s;
            self.slots[s] = node;
        }
        let parent = self.nodes[node].parent;
        if parent != NONE {
            self.increment(parent);
            if self.nodes[node].prev == parent {
                self.swaplist(node, parent);
                let h = self.nodes[node].head;
                if self.slots[h] == node {
                    self.slots[h] = parent;
                }
            }
        }
    }

    /// `Huff_addRef`: counts one occurrence of `ch`, growing the tree on
    /// the first transmission of a symbol.
    pub fn add_ref(&mut self, ch: u8) {
        let ch = ch as usize;
        if self.loc[ch] != NONE {
            self.increment(self.loc[ch]);
            return;
        }
        let lhead = self.lhead;
        let tnode = self.nodes.len();
        let tnode2 = tnode + 1;
        self.nodes.push(Node::default());
        self.nodes.push(Node::default());

        self.nodes[tnode2].symbol = INTERNAL_NODE;
        self.nodes[tnode2].weight = 1;
        let ln = self.nodes[lhead].next;
        self.nodes[tnode2].next = ln;
        if ln != NONE {
            self.nodes[ln].prev = tnode2;
            if self.nodes[ln].weight == 1 {
                self.nodes[tnode2].head = self.nodes[ln].head;
            } else {
                let s = self.get_ppnode();
                self.nodes[tnode2].head = s;
                self.slots[s] = tnode2;
            }
        } else {
            let s = self.get_ppnode();
            self.nodes[tnode2].head = s;
            self.slots[s] = tnode2;
        }
        self.nodes[lhead].next = tnode2;
        self.nodes[tnode2].prev = lhead;

        self.nodes[tnode].symbol = ch;
        self.nodes[tnode].weight = 1;
        let ln = self.nodes[lhead].next;
        self.nodes[tnode].next = ln;
        if ln != NONE {
            self.nodes[ln].prev = tnode;
            if self.nodes[ln].weight == 1 {
                self.nodes[tnode].head = self.nodes[ln].head;
            } else {
                // this should never happen
                let s = self.get_ppnode();
                self.nodes[tnode].head = s;
                self.slots[s] = tnode2;
            }
        } else {
            // this should never happen
            let s = self.get_ppnode();
            self.nodes[tnode].head = s;
            self.slots[s] = tnode;
        }
        self.nodes[lhead].next = tnode;
        self.nodes[tnode].prev = lhead;
        self.nodes[tnode].left = NONE;
        self.nodes[tnode].right = NONE;

        let lp = self.nodes[lhead].parent;
        if lp != NONE {
            // lhead is guaranteed to be the NYT
            if self.nodes[lp].left == lhead {
                self.nodes[lp].left = tnode2;
            } else {
                self.nodes[lp].right = tnode2;
            }
        } else {
            self.tree = tnode2;
        }
        self.nodes[tnode2].right = tnode;
        self.nodes[tnode2].left = lhead;
        self.nodes[tnode2].parent = lp;
        self.nodes[lhead].parent = tnode2;
        self.nodes[tnode].parent = tnode2;
        self.loc[ch] = tnode;
        self.increment(self.nodes[tnode2].parent);
    }

    /// `Huff_offsetReceive`: decodes one symbol starting at bit `*bit`.
    /// Returns `NYT` for the escape code; 0 for a broken tree.
    pub fn receive(&self, buf: &[u8], bit: &mut usize) -> usize {
        let mut node = self.tree;
        let mut b = *bit;
        while node != NONE && self.nodes[node].symbol == INTERNAL_NODE {
            node = if get_bit(buf, b) != 0 { self.nodes[node].right } else { self.nodes[node].left };
            b += 1;
        }
        if node == NONE {
            return 0;
        }
        *bit = b;
        self.nodes[node].symbol
    }

    /// Sends the prefix code for `node` (`send`), root first.
    fn send(&self, node: usize, buf: &mut [u8], bit: &mut usize) {
        let mut path = [0u8; MAX_NODES];
        let mut len = 0;
        let mut n = node;
        while self.nodes[n].parent != NONE {
            let p = self.nodes[n].parent;
            path[len] = u8::from(self.nodes[p].right == n);
            len += 1;
            n = p;
        }
        for &b in path[..len].iter().rev() {
            put_bit(buf, *bit, b);
            *bit += 1;
        }
    }

    /// `Huff_offsetTransmit`: writes the code for a symbol already in the
    /// tree.
    pub fn transmit_known(&self, ch: u8, buf: &mut [u8], bit: &mut usize) {
        let n = self.loc[ch as usize];
        if n != NONE {
            self.send(n, buf, bit);
        }
    }

    /// `Huff_transmit`: writes the code for `ch`, or NYT plus the raw byte
    /// if the symbol hasn't been seen yet.
    pub fn transmit(&self, ch: usize, buf: &mut [u8], bit: &mut usize) {
        if self.loc[ch] == NONE {
            self.transmit(NYT, buf, bit);
            for i in (0..8).rev() {
                put_bit(buf, *bit, ((ch >> i) & 1) as u8);
                *bit += 1;
            }
        } else {
            self.send(self.loc[ch], buf, bit);
        }
    }
}

/// `Huff_Compress`: adaptively compresses `data[offset..]` in place.
pub fn compress(data: &mut Vec<u8>, offset: usize) {
    if data.len() <= offset {
        return;
    }
    let input = data[offset..].to_vec();
    let size = input.len();
    let mut huff = Huff::new();
    let mut seq = vec![0u8; 65536];
    seq[0] = (size >> 8) as u8;
    seq[1] = size as u8;
    let mut bit = 16;
    for &ch in &input {
        huff.transmit(ch as usize, &mut seq, &mut bit);
        huff.add_ref(ch);
    }
    bit += 8; // next byte
    data.truncate(offset);
    data.extend_from_slice(&seq[..(bit >> 3).min(seq.len())]);
}

/// `Huff_Decompress`: inverse of [`compress`]; `max_size` bounds the
/// output length (the message buffer size).
pub fn decompress(data: &mut Vec<u8>, offset: usize, max_size: usize) {
    if data.len() <= offset + 1 {
        return;
    }
    let input = data[offset..].to_vec();
    let size = input.len();
    let mut cch = input[0] as usize * 256 + input[1] as usize;
    cch = cch.min(max_size.saturating_sub(offset));
    let mut huff = Huff::new();
    let mut seq = Vec::with_capacity(cch);
    let mut bit = 16;
    for _ in 0..cch {
        if (bit >> 3) > size {
            seq.push(0);
            break;
        }
        let mut ch = huff.receive(&input, &mut bit);
        if ch == NYT {
            ch = 0;
            for _ in 0..8 {
                ch = (ch << 1) + get_bit(&input, bit) as usize;
                bit += 1;
            }
        }
        seq.push(ch as u8);
        huff.add_ref(ch as u8);
    }
    seq.resize(cch, 0);
    data.truncate(offset);
    data.extend_from_slice(&seq);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_round_trip() {
        let original: Vec<u8> = b"\x01\x02hello hello hello, quake arena \xff\x00\x00\x00 rust"
            .iter()
            .copied()
            .cycle()
            .take(3000)
            .collect();
        let mut buf = original.clone();
        compress(&mut buf, 4);
        assert!(buf.len() < original.len());
        decompress(&mut buf, 4, 65536);
        assert_eq!(buf, original);
    }

    #[test]
    fn static_tree_codes() {
        let mut h = Huff::new();
        for (i, n) in [5usize, 1, 3].iter().enumerate() {
            for _ in 0..*n {
                h.add_ref(i as u8);
            }
        }
        let mut buf = [0u8; 16];
        let mut bit = 0;
        for ch in [0u8, 1, 2, 0, 0] {
            h.transmit_known(ch, &mut buf, &mut bit);
        }
        let mut rbit = 0;
        let got: Vec<usize> = (0..5).map(|_| h.receive(&buf, &mut rbit)).collect();
        assert_eq!(got, vec![0, 1, 2, 0, 0]);
        assert_eq!(rbit, bit);
    }
}
