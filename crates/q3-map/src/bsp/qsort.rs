//! The macOS libc `qsort`, reproduced exactly.
//!
//! tjunction.c sorts its edges with `EdgeCompare`, which never returns a
//! positive value (`if (d2 > d1) return 1` repeats the first test), so the
//! result is not a sorted array but whatever the C library's algorithm does
//! with such a comparator. To get the reference binary's order this module
//! implements the algorithm of the macOS libc (Libc `stdlib/FreeBSD/qsort.c`
//! as Apple ships it):
//!
//! - Bentley & McIlroy's "Engineering a Sort Function" quicksort: insertion
//!   sort for `n <= 7` elements, median of three (pseudo-median of nine
//!   above 40) as pivot, swapped to the front, split into `< = >` with the
//!   equal elements gathered at both ends and swapped to the middle;
//! - the `swap_cnt` heuristic: when a partition pass swapped nothing, the
//!   range (after the equal runs were swapped home) is insertion sorted,
//!   abandoned (back to quicksort with the partition already computed) once
//!   more than `1 + n/4` swaps were needed;
//! - recursion on the smaller part, iteration on the larger one;
//! - Apple's depth limit `2 * (fls(n) - 1)`, decremented per recursion and
//!   checked after the `n <= 7` test: past it the range is sorted with BSD
//!   `heapsort` (also reproduced here). Decrementing per loop pass instead
//!   gave the same results on every test input, so the placement is taken
//!   from the source, not settled by measurement.
//!
//! Verified against the macOS 26 libc on arm64 with a C harness (random,
//! sorted, reversed, constant, few-distinct and alternating keys, 25 sizes
//! from 0 to 50000): identical element order in all 300 cases, with the
//! broken comparator and with a correct one.

/// `qsort( base, n, sizeof, cmp )` with the exact element order the macOS
/// libc produces (also for inconsistent comparators).
pub fn qsort<T>(v: &mut [T], mut cmp: impl FnMut(&T, &T) -> i32) {
    let n = v.len();
    let depth = depth_limit(n);
    qsort_r(v, 0, n, &mut cmp, depth);
}

/// `fls(x)`: index of the most significant set bit, 1-based (0 for 0).
fn fls(x: i32) -> i32 {
    if x == 0 { 0 } else { 32 - (x as u32).leading_zeros() as i32 }
}

/// `DEPTH(n)`.
fn depth_limit(n: usize) -> i32 {
    2 * (fls(n as i32) - 1)
}

/// `med3`.
fn med3<T>(v: &[T], a: usize, b: usize, c: usize, cmp: &mut impl FnMut(&T, &T) -> i32) -> usize {
    if cmp(&v[a], &v[b]) < 0 {
        if cmp(&v[b], &v[c]) < 0 {
            b
        } else if cmp(&v[a], &v[c]) < 0 {
            c
        } else {
            a
        }
    } else if cmp(&v[b], &v[c]) > 0 {
        b
    } else if cmp(&v[a], &v[c]) < 0 {
        a
    } else {
        c
    }
}

/// `vecswap(a, b, n)`: swaps `n` elements at `a` and `b`.
fn vecswap<T>(v: &mut [T], a: usize, b: usize, n: usize) {
    for i in 0..n {
        v.swap(a + i, b + i);
    }
}

/// `_qsort` on `v[a..a+n]` (indices are element positions in `v`).
fn qsort_r<T>(v: &mut [T], mut a: usize, mut n: usize, cmp: &mut impl FnMut(&T, &T) -> i32, depth: i32) {
    loop {
        if n <= 7 {
            for pm in a + 1..a + n {
                let mut pl = pm;
                while pl > a && cmp(&v[pl - 1], &v[pl]) > 0 {
                    v.swap(pl, pl - 1);
                    pl -= 1;
                }
            }
            return;
        }
        if depth <= 0 {
            heapsort(&mut v[a..a + n], cmp);
            return;
        }
        let mut swap_cnt = 0usize;
        let mut pm = a + n / 2;
        if n > 7 {
            let mut pl = a;
            let mut pn = a + n - 1;
            if n > 40 {
                let d = n / 8;
                pl = med3(v, pl, pl + d, pl + 2 * d, cmp);
                pm = med3(v, pm - d, pm, pm + d, cmp);
                pn = med3(v, pn - 2 * d, pn - d, pn, cmp);
            }
            pm = med3(v, pl, pm, pn, cmp);
        }
        v.swap(a, pm);
        let mut pa = a + 1;
        let mut pb = a + 1;
        // pc/pd may go one below `a + 1`; keep them as signed offsets
        let mut pc = (a + n - 1) as isize;
        let mut pd = (a + n - 1) as isize;
        loop {
            while pb as isize <= pc {
                let r = cmp(&v[pb], &v[a]);
                if r > 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = 1;
                    v.swap(pa, pb);
                    pa += 1;
                }
                pb += 1;
            }
            while pb as isize <= pc {
                let r = cmp(&v[pc as usize], &v[a]);
                if r < 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = 1;
                    v.swap(pc as usize, pd as usize);
                    pd -= 1;
                }
                pc -= 1;
            }
            if pb as isize > pc {
                break;
            }
            v.swap(pb, pc as usize);
            swap_cnt = 1;
            pb += 1;
            pc -= 1;
        }
        let pn = a + n;
        let r = (pa - a).min(pb - pa);
        vecswap(v, a, pb - r, r);
        let r = ((pd - pc) as usize).min(pn - pd as usize - 1);
        vecswap(v, pb, pn - r, r);
        if swap_cnt == 0 {
            // switch to insertion sort (the pivot run is already swapped
            // home); abandoned after `1 + n/4` swaps ("nevermind"), then
            // the partition sizes computed above are used as they are
            let r = 1 + n / 4;
            let mut gave_up = false;
            'ins: for pm in a + 1..a + n {
                let mut pl = pm;
                while pl > a && cmp(&v[pl - 1], &v[pl]) > 0 {
                    v.swap(pl, pl - 1);
                    pl -= 1;
                    swap_cnt += 1;
                    if swap_cnt > r {
                        gave_up = true;
                        break 'ins;
                    }
                }
            }
            if !gave_up {
                return;
            }
        }
        let d1 = pb - pa;
        let d2 = (pd - pc) as usize;
        let rd = depth - 1;
        if d1 <= d2 {
            // recurse on left partition, then iterate on right partition
            if d1 > 1 {
                qsort_r(v, a, d1, cmp, rd);
            }
            if d2 > 1 {
                a = pn - d2;
                n = d2;
                continue;
            }
        } else {
            // recurse on right partition, then iterate on left partition
            if d2 > 1 {
                qsort_r(v, pn - d2, d2, cmp, rd);
            }
            if d1 > 1 {
                n = d1;
                continue;
            }
        }
        return;
    }
}

/// BSD `heapsort` (Floyd's variant: sift down to a leaf, then up).
fn heapsort<T>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> i32) {
    let mut nmemb = v.len();
    if nmemb <= 1 {
        return;
    }
    // items are numbered from 1 to nmemb
    // CREATE
    let mut l = nmemb / 2 + 1;
    loop {
        l -= 1;
        if l == 0 {
            break;
        }
        let mut par_i = l;
        loop {
            let mut child_i = par_i * 2;
            if child_i > nmemb {
                break;
            }
            if child_i < nmemb && cmp(&v[child_i - 1], &v[child_i]) < 0 {
                child_i += 1;
            }
            if cmp(&v[child_i - 1], &v[par_i - 1]) <= 0 {
                break;
            }
            v.swap(par_i - 1, child_i - 1);
            par_i = child_i;
        }
    }
    // for each element of the heap, save the largest element into its
    // final slot, save the displaced element (k), then recreate the heap
    while nmemb > 1 {
        // k = base[nmemb]; base[nmemb] = base[1]: a swap leaves k at 1
        v.swap(nmemb - 1, 0);
        nmemb -= 1;
        // SELECT with k held aside (it sits in the hole at par_i)
        let mut par_i = 1;
        loop {
            let mut child_i = par_i * 2;
            if child_i > nmemb {
                break;
            }
            if child_i < nmemb && cmp(&v[child_i - 1], &v[child_i]) < 0 {
                child_i += 1;
            }
            // COPY(par, child): the hole moves down to child
            v.swap(par_i - 1, child_i - 1);
            par_i = child_i;
        }
        // k is now at par_i; move it up while it is larger than its parent
        loop {
            let child_i = par_i;
            let p = child_i / 2;
            if child_i == 1 || cmp(&v[child_i - 1], &v[p - 1]) < 0 {
                break;
            }
            v.swap(child_i - 1, p - 1);
            par_i = p;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broken(a: &(f32, usize), b: &(f32, usize)) -> i32 {
        if a.0 < b.0 { -1 } else { 0 }
    }

    fn good(a: &(f32, usize), b: &(f32, usize)) -> i32 {
        if a.0 < b.0 {
            -1
        } else if a.0 > b.0 {
            1
        } else {
            0
        }
    }

    /// Checks against the dump of the C harness (scratch tool, not in the
    /// repo): `Q3MAP_QSORT_CASES=cases.txt cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn against_libc_dump() {
        let Ok(path) = std::env::var("Q3MAP_QSORT_CASES") else { return };
        let text = std::fs::read_to_string(path).unwrap();
        let mut lines = text.lines();
        let mut cases = 0;
        while let Some(head) = lines.next() {
            let mut h = head.split_whitespace().skip(1);
            let c: i32 = h.next().unwrap().parse().unwrap();
            let keys: Vec<f32> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|k| f32::from_bits(u32::from_str_radix(k, 16).unwrap()))
                .collect();
            let want: Vec<usize> = lines.next().unwrap().split_whitespace().map(|k| k.parse().unwrap()).collect();
            let mut v: Vec<(f32, usize)> = keys.iter().copied().zip(0..).collect();
            if c == 0 {
                qsort(&mut v, broken);
            } else {
                qsort(&mut v, good);
            }
            let got: Vec<usize> = v.iter().map(|e| e.1).collect();
            assert_eq!(got, want, "{head} (#{cases})");
            cases += 1;
        }
        assert!(cases > 0);
    }

    #[test]
    #[ignore]
    fn trace_dump() {
        let Ok(path) = std::env::var("Q3MAP_QSORT_TRACE") else { return };
        let text = std::fs::read_to_string(path).unwrap();
        let mut it = text.split_whitespace();
        let n: usize = it.next().unwrap().parse().unwrap();
        let mut v: Vec<(f32, usize)> =
            (0..n).map(|i| (f32::from_bits(u32::from_str_radix(it.next().unwrap(), 16).unwrap()), i)).collect();
        let mut out = String::new();
        qsort(&mut v, |a, b| {
            out.push_str(&format!("{} {}\n", a.1, b.1));
            good(a, b)
        });
        out.push_str("END\n");
        for e in &v {
            out.push_str(&format!("{} ", e.1));
        }
        out.push('\n');
        std::fs::write(std::env::var("Q3MAP_QSORT_TRACE_OUT").unwrap(), out).unwrap();
    }

    fn run(keys: &str, good_cmp: bool) -> Vec<usize> {
        let mut v: Vec<(f32, usize)> = keys
            .split_whitespace()
            .map(|k| f32::from_bits(u32::from_str_radix(k, 16).unwrap()))
            .zip(0..)
            .collect();
        if good_cmp {
            qsort(&mut v, good);
        } else {
            qsort(&mut v, broken);
        }
        v.iter().map(|e| e.1).collect()
    }

    /// Element orders produced by the macOS libc `qsort` (captured with the
    /// C harness).
    #[test]
    fn matches_macos_libc() {
        assert_eq!(
            run(
                "3f800000 3f800000 40c00000 40c00000 41100000 40000000 40e00000 41000000 3f800000 3f800000 \
                 40800000 3f800000 41100000 40e00000 3f800000 40c00000 40e00000 3f800000 40400000 41000000",
                false
            ),
            [0, 1, 5, 14, 8, 9, 17, 18, 11, 16, 19, 10, 2, 3, 4, 6, 7, 12, 13, 15]
        );
        assert_eq!(
            run(
                "45e58000 48032949 47472fb7 47a55892 47f54f37 47c67425 47ada149 478f1e5b 4792a800 47b917c9 \
                 47a220ee 46073249 468c8a49 47b8ceee 4724ab00 47b6f9c9 47f277ee 4797ee12 46fb45b7 47e6b837 \
                 47310cb7 47f0966e 4789ee6e 47d73737 4801a51b 4744d7b7 462c0125 474d1a6e 477d5e6e 46e78d6e \
                 47c52cc9 47ac6b12 47a76e6e 46780492 47b80f12 46e92e92 47a51f00 47258949 46ffb0db 469cedb7 \
                 4796c800 471885b7",
                false
            ),
            [
                0, 33, 18, 35, 29, 12, 38, 39, 26, 11, 10, 13, 14, 15, 16, 17, 19, 20, 21, 22, 23, 24, 25, 27, 28,
                30, 31, 32, 34, 36, 37, 40, 41, 1, 2, 3, 4, 5, 6, 7, 8, 9
            ]
        );
        assert_eq!(
            run(
                "40a00000 41000000 3f800000 00000000 40800000 3f800000 41000000 40800000 00000000 40a00000 \
                 40800000 41100000 40400000 41000000 41100000 3f800000 40a00000 40800000 40a00000 40a00000 \
                 40e00000 40000000 40a00000 40c00000 00000000 40000000 40000000 3f800000 40e00000 00000000 \
                 40a00000 41000000 3f800000 41000000 40000000 40e00000 40e00000 40c00000 00000000 00000000 \
                 40c00000",
                true
            ),
            [
                38, 24, 8, 29, 39, 3, 15, 5, 2, 32, 27, 21, 25, 34, 26, 12, 10, 4, 7, 17, 0, 30, 22, 19, 18, 16, 9,
                40, 23, 37, 28, 35, 36, 20, 6, 1, 31, 13, 33, 14, 11
            ]
        );
        // sorted input: the no-swap partition switches to insertion sort
        assert_eq!(run("00000000 3f800000 40000000 40400000 40800000 40a00000 40c00000 40e00000", true), [
            0, 1, 2, 3, 4, 5, 6, 7
        ]);
    }

    #[test]
    fn heapsort_sorts() {
        let mut v: Vec<(f32, usize)> = (0..1000).map(|i| (((i * 7919) % 1000) as f32, i)).collect();
        heapsort(&mut v, &mut good);
        assert!(v.windows(2).all(|w| w[0].0 <= w[1].0));
    }
}
