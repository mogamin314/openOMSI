use super::*;

/// What a picture of `reflection_behind_a_cover` holds: which of its three layers are there.
#[derive(Clone, Copy)]
struct Layers {
    /// the near blended pane (alpha 1, reflects nothing): the van's seats
    near: bool,
    /// the far blended pane that mirrors strongly: the car's body behind the van
    far: bool,
    /// a bright red ceiling the far pane's reflection ray meets (without it the ray meets
    /// only the sky)
    ceiling: bool,
}

const SIZE: u32 = 64;

/// The middle of a picture of the layers (an 8 x 8 patch of its pixels, RGB), looking along
/// +Y from the origin at a near pane in front of a far one; the far pane is tilted 45 degrees
/// so that the ray its view ray reflects into goes straight up, past the near pane, to the
/// ceiling. None where the adapter has no ray queries (Enhanced+ is not drawn there).
fn middle_of(layers: Layers, msaa: u32, ordered: bool) -> Option<Vec<[u8; 3]>> {
    let adapter = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut renderer = pollster::block_on(Renderer::new_with(
        &adapter,
        None,
        Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        RenderOptions { msaa, ssao: true, shadow_size: 1024, fxaa: false, render_scale: 1.0, ray_tracing: true, ..Default::default() },
    ))
    .expect("test renderer");
    if renderer.rt.is_none() {
        return None;
    }
    let mut scene = renderer.new_scene();
    let image = |rgba: Vec<u8>| omsi_texture::Image { width: 1, height: 1, rgba, has_alpha: true };
    let paint = renderer.add_texture(&mut scene, &image(vec![255, 255, 255, 255]), false);
    // (a transmap that is solid everywhere: alpha 1, drawn as a blended slot as the van's is)
    let solid = renderer.add_texture(&mut scene, &image(vec![255, 255, 255, 255]), false);
    // the seats: blended through the transmap, no envmap, so they reflect nothing
    let seats = renderer.add_material_extra(&mut scene, Some(paint), AlphaMode::Blend, [0.4, 0.4, 1.0, 1.0], false, Some((solid, true)), None, None, None, [0.0; 3], MaterialExtra::default());
    // the car's body: blended through its transmap as well, with an envmap at factor 1
    let body = renderer.add_material_extra(&mut scene, Some(paint), AlphaMode::Blend, [1.0; 4], false, Some((solid, true)), None, None, Some((paint, 1.0)), [0.0; 3], MaterialExtra::default());
    let ceiling = renderer.add_material(&mut scene, None, AlphaMode::Opaque, [1.0, 0.0, 0.0, 1.0], true);
    let ground = renderer.add_material(&mut scene, None, AlphaMode::Opaque, [0.0, 1.0, 0.0, 1.0], true);
    let mesh = |r: &mut Renderer, s: &mut Scene, positions: Vec<Vec3>, normal: Vec3| {
        r.add_mesh(s, &MeshData { positions, normals: vec![normal; 4], uvs: vec![glam::Vec2::ZERO; 4], ranges: vec![(0, 6, 0)], indices: vec![0, 1, 2, 0, 2, 3], one_sided: false })
    };
    // a far wall so that the pixel never shows the sky
    let wall = mesh(&mut renderer, &mut scene, vec![Vec3::new(-60.0, 40.0, -60.0), Vec3::new(60.0, 40.0, -60.0), Vec3::new(60.0, 40.0, 60.0), Vec3::new(-60.0, 40.0, 60.0)], -Vec3::Y);
    renderer.add_instance(&mut scene, wall, DVec3::ZERO, Mat4::IDENTITY, vec![ground]);
    if layers.ceiling {
        let top = mesh(&mut renderer, &mut scene, vec![Vec3::new(-30.0, 0.0, 5.0), Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 30.0, 5.0), Vec3::new(-30.0, 30.0, 5.0)], -Vec3::Z);
        renderer.add_instance(&mut scene, top, DVec3::ZERO, Mat4::IDENTITY, vec![ceiling]);
    }
    // (drawn in this order when the model is: the far pane first, as the car's body is
    // listed before the van's seats in a sorted blended pass)
    if layers.far {
        let (n, t) = (Vec3::new(0.0, -1.0, 1.0).normalize(), Vec3::new(0.0, 1.0, 1.0).normalize());
        let c = Vec3::new(0.0, 6.0, 0.0);
        let corners = [(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)].map(|(x, s)| c + Vec3::X * x + t * s);
        let far = mesh(&mut renderer, &mut scene, corners.to_vec(), n);
        let i = renderer.add_instance(&mut scene, far, DVec3::ZERO, Mat4::IDENTITY, vec![body]);
        renderer.set_ordered(&mut scene, i, ordered);
    }
    if layers.near {
        let near = mesh(&mut renderer, &mut scene, vec![Vec3::new(-3.0, 3.0, -3.0), Vec3::new(3.0, 3.0, -3.0), Vec3::new(3.0, 3.0, 3.0), Vec3::new(-3.0, 3.0, 3.0)], -Vec3::Y);
        let i = renderer.add_instance(&mut scene, near, DVec3::ZERO, Mat4::IDENTITY, vec![seats]);
        renderer.set_ordered(&mut scene, i, ordered);
    }
    let camera = Camera { position: DVec3::ZERO, yaw: 0.0, pitch: 0.0, roll: 0.0, fov_deg: 60.0, near: 0.1, far: 100.0 };
    let lighting = Lighting { enhanced: true, shadows: true, fog_density: 0.0, ..Default::default() };
    // (a few frames: the ray tracer's lighting settles over them)
    let mut rgba = Vec::new();
    for _ in 0..6 {
        rgba = renderer.render_to_image(&mut scene, SIZE, SIZE, &camera, &lighting).unwrap();
    }
    let mut out = Vec::new();
    for y in 28..36 {
        for x in 28..36 {
            let p = &rgba[((y * SIZE + x) * 4) as usize..][..3];
            out.push([p[0], p[1], p[2]]);
        }
    }
    Some(out)
}

fn largest_difference(a: &[[u8; 3]], b: &[[u8; 3]]) -> u8 {
    a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |i| p[i].abs_diff(q[i]))).max().unwrap_or(0)
}

/// Enhanced+ writes the reflection surfaces' normals and distances into two extra targets
/// of the main pass (`GBUF_FORMAT`, `AUX_FORMAT`) for the ray tracer's composite, which lays
/// each pixel's traced reflection over the finished picture. A blended slot that reflects
/// nothing - a van's seats, alpha 1 through their `[matl_transmap]` - must cover those
/// targets as it covers the colour: its alpha was the reflection weight, 0, so the car's
/// body behind the seats kept its entry and its mirrored street was laid over the seats.
#[test]
#[ignore = "requires a graphics adapter with ray queries; run with --ignored on a GPU host"]
fn a_reflective_car_behind_a_vans_seats_is_not_mirrored_over_them() {
    for (msaa, ordered) in [(1, false), (4, false), (1, true), (4, true)] {
        let case = format!("MSAA {msaa}, ordered {ordered}");
        let near = Layers { near: true, far: false, ceiling: true };
        let both = Layers { near: true, far: true, ceiling: true };
        let (Some(seats_alone), Some(seats_before_car)) = (middle_of(near, msaa, ordered), middle_of(both, msaa, ordered)) else {
            eprintln!("no ray queries on this adapter: Enhanced+ is not drawn, nothing to check");
            return;
        };
        let d = largest_difference(&seats_alone, &seats_before_car);
        assert!(d <= 3, "the car behind the seats showed through them (largest channel difference {d}); {case}");
    }
    // The check means something only if the car's reflection is traced at all: seen on its
    // own, the pane mirrors the ceiling (traced: the sky probe knows no ceiling), and so the
    // picture changes with it.
    let with = middle_of(Layers { near: false, far: true, ceiling: true }, 1, false).unwrap();
    let without = middle_of(Layers { near: false, far: true, ceiling: false }, 1, false).unwrap();
    let d = largest_difference(&with, &without);
    assert!(d >= 10, "the car's pane did not mirror the ceiling (largest channel difference {d}): the reflection is not traced");
}
