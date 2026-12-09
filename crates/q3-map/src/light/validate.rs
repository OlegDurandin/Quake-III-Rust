//! Cross-lump references used by the lighting traversal. BspFile checks
//! the disk layout; these checks keep invalid indices out of worker threads.
use super::*;

fn span(first: i32, count: i32, len: usize) -> Result<std::ops::Range<usize>> {
    if first < 0 || count < 0 || first as usize + count as usize > len {
        return Err(Error("invalid BSP record range".into()));
    }
    Ok(range(first, count))
}
fn index(i: i32, len: usize) -> Result<()> {
    if i < 0 || i as usize >= len {
        Err(Error(format!("BSP index {i} outside 0..{len}")))
    } else {
        Ok(())
    }
}
pub(super) fn check(b: &BspFile) -> Result<()> {
    if b.nodes.is_empty() || b.models.is_empty() {
        return Err(Error("missing BSP world".into()));
    }
    for n in &b.nodes {
        index(n.plane_num, b.planes.len())?;
        for &c in &n.children {
            if c >= 0 {
                index(c, b.nodes.len())?
            } else {
                index(!c, b.leafs.len())?
            }
        }
    }
    // Traversal revisits shared children, but must never revisit an ancestor.
    let mut state = vec![0u8; b.nodes.len()];
    let mut stack = vec![(0, false, 0usize)];
    while let Some((i, exit, depth)) = stack.pop() {
        if exit {
            state[i] = 2;
            continue;
        }
        match state[i] {
            1 => return Err(Error("cycle in BSP nodes".into())),
            2 => continue,
            _ => {}
        }
        if depth > 1024 {
            return Err(Error("BSP tree too deep for light traces".into()));
        }
        state[i] = 1;
        stack.push((i, true, depth));
        for &c in &b.nodes[i].children {
            if c >= 0 {
                stack.push((c as usize, false, depth + 1))
            }
        }
    }
    for l in &b.leafs {
        span(
            l.first_leaf_surface,
            l.num_leaf_surfaces,
            b.leaf_surfaces.len(),
        )?;
    }
    for &s in &b.leaf_surfaces {
        index(s, b.surfaces.len())?
    }
    for bsh in &b.brushes {
        span(bsh.first_side, bsh.num_sides, b.brush_sides.len())?;
    }
    for side in &b.brush_sides {
        index(side.plane_num, b.planes.len())?;
        index(side.shader_num, b.shaders.len())?
    }
    for m in &b.models {
        span(m.first_surface, m.num_surfaces, b.surfaces.len())?;
    }
    for s in &b.surfaces {
        index(s.shader_num, b.shaders.len())?;
        span(s.first_vert, s.num_verts, b.draw_verts.len())?;
        let inds = span(s.first_index, s.num_indexes, b.draw_indexes.len())?;
        for &i in &b.draw_indexes[inds] {
            index(i, s.num_verts as usize)?
        }
        if s.surface_type == MST_PATCH
            && (!(3..=crate::bsp::MAX_PATCH_SIZE as i32).contains(&s.patch_width)
                || !(3..=crate::bsp::MAX_PATCH_SIZE as i32).contains(&s.patch_height)
                || s.patch_width % 2 == 0
                || s.patch_height % 2 == 0
                || s.patch_width * s.patch_height != s.num_verts)
        {
            return Err(Error("invalid BSP patch grid".into()));
        }
    }
    Ok(())
}
