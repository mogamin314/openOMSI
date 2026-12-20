use super::*;

const W: u32 = 480;
const H: u32 = 270;

/// The brightness of a W x H picture of a kerb 12 cm high, 15 to 25 m away as a driver sees
/// it, the sun behind it: its side is in the shade and its shadow lies on the road. None where
/// the adapter has no ray queries.
fn shaded_kerb(rt_gi: bool) -> Option<Vec<f32>> {
    let adapter = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = pollster::block_on(Renderer::new_with(
        &adapter,
        None,
        Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        RenderOptions { msaa: 4, ssao: true, shadow_size: 4096, fxaa: false, render_scale: 1.0, ray_tracing: true, rt_gi, ..Default::default() },
    ))
    .expect("test renderer");
    renderer.rt.as_ref()?;
    let mut scene = renderer.new_scene();
    let [road, stone, pavement] = [0.35, 0.6, 0.5].map(|v| renderer.add_material(&mut scene, None, AlphaMode::Opaque, [v, v, v, 1.0], false));
    let (a, b) = (Vec3::new(1.2, 2.0, 0.0), Vec3::new(9.0, 60.0, 0.0));
    let away = Vec3::new(b.y - a.y, a.x - b.x, 0.0).normalize();
    let up = Vec3::Z * 0.12;
    let mut quad = |p: [Vec3; 4], n: Vec3, m| {
        let mesh = renderer.add_mesh(&mut scene, &MeshData { positions: p.to_vec(), normals: vec![n; 4], uvs: vec![glam::Vec2::ZERO; 4], ranges: vec![(0, 6, 0)], indices: vec![0, 1, 2, 0, 2, 3], one_sided: false });
        renderer.add_instance(&mut scene, mesh, DVec3::ZERO, Mat4::IDENTITY, vec![m]);
    };
    let (top, back, far) = (up + away * 0.15, up + away * 30.0, away * -30.0);
    quad([a + far, a, b, b + far], Vec3::Z, road);
    quad([a, a + up, b + up, b], -away, stone);
    quad([a + up, a + top, b + top, b + up], Vec3::Z, stone);
    quad([a + top, a + back, b + back, b + top], Vec3::Z, pavement);
    let camera = Camera { position: DVec3::new(0.0, 0.0, 2.3), yaw: 10.5, pitch: -6.5, roll: 0.0, fov_deg: 8.4, near: 0.1, far: 800.0 };
    let lighting = Lighting { enhanced: true, shadows: true, fog_density: 0.0, sun_dir: Vec3::new(0.7, 0.3, 0.5).normalize(), ..Default::default() };
    // (the global illumination gathers its rays over the frames)
    let mut rgba = Vec::new();
    for _ in 0..40 {
        rgba = renderer.render_to_image(&mut scene, W, H, &camera, &lighting).unwrap();
    }
    Some(rgba.chunks_exact(4).map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0).collect())
}

/// Per picture row the 16 pixels left of the kerb's bright top: the road, the shadow on it,
/// the kerb's side.
fn beside_the_top(picture: &[f32]) -> Vec<&[f32]> {
    (120..250)
        .map(|y| {
            let row = &picture[(y * W) as usize..][..W as usize];
            let dark = (100..380).min_by(|&i, &j| row[i].total_cmp(&row[j])).unwrap();
            let top = (dark..W as usize).find(|&x| row[x] > 165.0).expect("the kerb's sunlit top");
            &row[top - 16..top]
        })
        .collect()
}

/// The kerb's side, the road before it and the pavement behind it lie at one depth. The traced
/// global illumination has a ray per 4 x 4 pixels, and brought up to the picture by depth alone
/// it lit the side now with the road's light, now with its own: the side broke into steps.
#[test]
#[ignore = "requires a graphics adapter with ray queries; run with --ignored on a GPU host"]
fn the_global_illumination_lights_a_kerbs_side_evenly() {
    let Some(picture) = shaded_kerb(true) else {
        eprintln!("no ray queries on this adapter: nothing to check");
        return;
    };
    let side: Vec<f32> = beside_the_top(&picture).iter().map(|r| r[13]).collect();
    let mean = side.iter().sum::<f32>() / side.len() as f32;
    let spread = (side.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / side.len() as f32).sqrt();
    assert!(spread < 4.0, "the kerb's side is uneven: standard deviation {spread:.1} round {mean:.1}");
}

/// The kerb's side is turned away from the sun; its shadow ray started half a metre on, above
/// the kerb, and found the sun. The filter spread that over the shadow at the kerb's foot.
#[test]
#[ignore = "requires a graphics adapter with ray queries; run with --ignored on a GPU host"]
fn no_sunlit_seam_lies_between_a_kerb_and_its_shadow() {
    let Some(picture) = shaded_kerb(false) else {
        eprintln!("no ray queries on this adapter: nothing to check");
        return;
    };
    let rows = beside_the_top(&picture);
    // how far it brightens again between the shadow's darkest pixel and the kerb's top
    let rise = |r: &&[f32]| {
        let r = &r[..14];
        let dark = (0..14).min_by(|&i, &j| r[i].total_cmp(&r[j])).unwrap();
        r[dark..].iter().fold(0.0f32, |m, &v| m.max(v - r[dark]))
    };
    let seam = rows.iter().map(rise).sum::<f32>() / rows.len() as f32;
    assert!(seam < 24.0, "a bright seam between the kerb and its shadow: {seam:.1} brighter");
}
