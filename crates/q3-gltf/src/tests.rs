use super::*;
use crate::write::{from_q3, glb};

fn quad() -> Primitive {
    // a 64 x 64 square on the floor facing up (+Z in Quake)
    Primitive {
        material: Some(0),
        positions: vec![[0.0, 0.0, 0.0], [64.0, 0.0, 0.0], [64.0, 64.0, 0.0], [0.0, 64.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

#[test]
fn axes_round_trip() {
    for v in [[1.0, 2.0, 3.0], [0.0, 0.0, 1.0], [-5.0, 0.5, 0.25]] {
        assert_eq!(to_q3(from_q3(v)), v);
    }
    // glTF up is Quake up, glTF front (+Z) is the way a Quake model faces
    assert_eq!(to_q3([0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
    assert_eq!(to_q3([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]);
}

#[test]
fn glb_round_trip() {
    let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
    let mat = Material { name: "crate \"wood\"".into(), base_color_texture: Some(0), metallic: 0.0, roughness: 0.7, normal_texture: Some(0), ..Default::default() };
    let image = Image { name: "albedo".into(), bytes: png.clone(), mime_type: None };
    let file = glb("t", &[quad()], std::slice::from_ref(&mat), std::slice::from_ref(&image));
    let m = load(&file, &mut |_| None, 1.0).unwrap();
    assert_eq!(m.primitives.len(), 1);
    let p = &m.primitives[0];
    for (a, b) in p.positions.iter().zip(&quad().positions) {
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 1e-4, "{a:?} {b:?}");
        }
    }
    assert_eq!(p.normals[0], [0.0, 0.0, 1.0]);
    assert_eq!(p.indices, quad().indices);
    assert_eq!(p.uvs, quad().uvs);
    assert_eq!(m.materials[0].name, mat.name);
    assert_eq!(m.materials[0].roughness, 0.7);
    assert_eq!(m.materials[0].normal_texture, Some(0));
    assert_eq!(m.images[0].bytes, png);
    assert!(m.images[0].is_png());
}

#[test]
fn scale_multiplies_units() {
    let file = glb("t", &[Primitive { material: None, ..quad() }], &[], &[]);
    let m = load(&file, &mut |_| None, 2.0).unwrap();
    assert!((m.primitives[0].positions[2][0] - 128.0).abs() < 1e-3);
}

#[test]
fn split_keeps_every_triangle() {
    // a strip of 300 quads: 600 triangles over 602 vertexes
    let mut p = Primitive::default();
    for i in 0..=300 {
        for z in [0.0, 8.0] {
            p.positions.push([i as f32, 0.0, z]);
            p.normals.push([0.0, -1.0, 0.0]);
            p.uvs.push([i as f32, z]);
        }
    }
    for i in 0..300u32 {
        let a = i * 2;
        p.indices.extend_from_slice(&[a, a + 2, a + 3, a, a + 3, a + 1]);
    }
    let parts = split(&p, 100, 64);
    assert!(parts.len() > 1);
    let mut tris = Vec::new();
    for q in &parts {
        assert!(q.positions.len() <= 100 && q.indices.len() / 3 <= 64);
        for t in q.indices.chunks_exact(3) {
            tris.push(t.iter().map(|&i| q.positions[i as usize]).collect::<Vec<_>>());
        }
    }
    let want: Vec<_> = p.indices.chunks_exact(3).map(|t| t.iter().map(|&i| p.positions[i as usize]).collect::<Vec<_>>()).collect();
    assert_eq!(tris, want);
}

#[test]
fn bad_files_are_errors() {
    assert!(load(b"glTF junk", &mut |_| None, 1.0).is_err());
    assert!(load(b"{}", &mut |_| None, 1.0).is_err());
    // a missing external buffer
    let json = br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"x.bin","byteLength":4}]}"#;
    assert!(load(json, &mut |_| None, 1.0).is_err());
    // paths may not climb out of the model's directory
    let json = br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../x.bin","byteLength":4}]}"#;
    assert!(load(json, &mut |_| Some(vec![0; 4]), 1.0).is_err());
}

#[test]
fn missing_normals_are_made_from_the_faces() {
    let json = br#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,0,1]}],
        "bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"uri":"b.bin","byteLength":36}]}"#;
    // a triangle in glTF's x-z plane (the floor), counter-clockwise seen
    // from above (+Y): (0,0,0), (0,0,1), (1,0,0)
    let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0].iter().flat_map(|c| c.to_le_bytes()).collect();
    let m = load(json, &mut |u| (u == "b.bin").then(|| tri.clone()), 1.0).unwrap();
    // glTF up is Quake +Z
    let n = m.primitives[0].normals[0];
    assert!((n[2] - 1.0).abs() < 1e-6, "{n:?}");
}

#[test]
fn node_transforms_apply() {
    // the quad under a node translated 1 m along glTF +Z (Quake +X) and
    // mirrored in glTF x: the winding flips back
    let file = glb("t", &[Primitive { material: None, ..quad() }], &[], &[]);
    let gltf::Gltf { document, .. } = gltf::Gltf::from_slice(&file).unwrap();
    let json = document.into_json();
    let mut root: gltf::json::Root = json;
    root.nodes[0].translation = Some([0.0, 0.0, 1.0]);
    root.nodes[0].scale = Some([-1.0, 1.0, 1.0]);
    let text = gltf::json::serialize::to_vec(&root).unwrap();
    // rebuild a .glb around the new JSON with the old binary chunk
    let jlen = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
    let bin = &file[20 + jlen..];
    let mut j = text;
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let mut out = b"glTF".to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((12 + 8 + j.len() + bin.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    out.extend_from_slice(bin);
    let m = load(&out, &mut |_| None, 1.0).unwrap();
    let p = &m.primitives[0];
    // Quake x moved by 32; Quake y (glTF x) mirrored
    assert!((p.positions[1][0] - 96.0).abs() < 1e-3, "{:?}", p.positions[1]);
    assert!((p.positions[2][1] + 64.0).abs() < 1e-3, "{:?}", p.positions[2]);
    assert_eq!(p.indices, vec![0, 2, 1, 0, 3, 2]);
    // the normal still faces up
    assert!((p.normals[0][2] - 1.0).abs() < 1e-6);
}

#[test]
fn primitives_keep_the_file_order() {
    let a = Primitive { material: None, ..quad() };
    let mut b = a.clone();
    b.positions.iter_mut().for_each(|p| p[2] = 32.0);
    let file = glb("t", &[a, b], &[], &[]);
    let m = load(&file, &mut |_| None, 1.0).unwrap();
    assert!(m.primitives[0].positions[0][2].abs() < 1e-4);
    assert!((m.primitives[1].positions[0][2] - 32.0).abs() < 1e-3);
}
