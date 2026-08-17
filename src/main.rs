//! Repro (bevy 0.19.1): replacing a `Mesh` **asset** under the same `AssetId`
//! leaves a stale `first_vertex_index` in the entity's `MeshInputUniform`, so
//! the entity permanently draws some other mesh's vertices.
//!
//! # The chain
//!
//! * `MeshInputUniform::first_vertex_index` / `first_index_index` are snapshots
//!   of the mesh's slab range. They are written by
//!   `RenderMeshInstanceGpuBuilder::prepare`, which only runs for entities that
//!   `extract_meshes_for_gpu_building` queued — and that query is filtered on
//!   `Changed<...>` of **components** (`Mesh3d`, `GlobalTransform`,
//!   `ViewVisibility`, `Aabb`, ...). It never looks at `AssetEvent<Mesh>`.
//!   (`bevy_pbr-0.19.1/src/render/mesh.rs:1901`)
//! * `MeshAllocator::free_meshes` frees the slab range of every mesh in
//!   `removed | modified | added`, and `allocate_meshes` re-allocates it — from
//!   a `HashSet` drain, so the order (and hence the offsets handed out) changes
//!   from frame to frame. (`bevy_render-0.19.1/src/mesh/allocator.rs:500`,
//!   `render_asset.rs:333`)
//!
//! Two systems normally paper over this, and the repro has to step around both:
//!
//! 1. `mark_3d_meshes_as_changed_if_their_assets_changed`
//!    (`bevy_mesh-0.19.1/src/components.rs:131`) calls `set_changed()` on every
//!    `Mesh3d` whose asset raised **`AssetEvent::Modified`**. So the usual
//!    `Assets::get_mut` mutation is safe. Replacing the asset with
//!    `remove(id)` + `insert(id, new)` raises **`Removed` then `Added`**
//!    instead (`assets.rs:383`), which that system ignores.
//! 2. `calculate_bounds` (`bevy_camera-0.19.1/src/visibility/mod.rs:557`)
//!    unconditionally rewrites `Aabb` for `Or<(AssetChanged<Mesh3d>,
//!    Changed<Mesh3d>)>` — and `AssetChanged` does fire on `Added`. That write
//!    marks `Aabb` changed, which re-extracts the entity. But the query carries
//!    `Without<NoFrustumCulling>`, so an entity with `NoFrustumCulling` (a sky
//!    quad, a fullscreen backdrop — how we hit this for real) is not covered.
//!
//! With both bridges out of the way nothing refreshes the uniform, the GPU
//! builds the indirect draw args from the stale offset
//! (`bevy_pbr/src/render/build_indirect_params.wgsl`), and the entity renders
//! garbage until one of its components happens to change.
//!
//! # Modes
//!
//! | flag | what changes | expected |
//! | --- | --- | --- |
//! | *(none)* | `remove` + `insert` under the same id, `NoFrustumCulling` | **CORRUPTED** |
//! | `--modified` | `insert` only, so the event is `Modified` | clean (bridge 1 covers it) |
//! | `--culled` | same as *(none)* but no `NoFrustumCulling` | clean (bridge 2 covers it) |
//! | `--workaround` | same as *(none)* plus `Mesh3d::set_changed()` | clean |
//! | `--dedicated` | same as *(none)* plus `large_threshold: 0` | clean (offset is always 0) |
//!
//! Screenshots land in `screenshots/<mode>/frame_NNNN.png`; every capture prints
//! a verdict line and the run exits by itself after ~11 s with a `SUMMARY:` line.
//!
//! # Building
//!
//! This file is the whole program. `Cargo.toml`:
//!
//! ```toml
//! [package]
//! name = "bevy-mesh-stale-offset-repro"
//! version = "0.1.0"
//! edition = "2021"
//!
//! [dependencies]
//! bevy = "=0.19.1"
//!
//! # Bevy itself is unusably slow without optimizations; our ~250 lines are not.
//! [profile.dev.package."*"]
//! opt-level = 2
//! ```
//!
//! Verified on Windows 11 (RTX 2060), Vulkan and DX12 (`WGPU_BACKEND=dx12`).
//! DX12 caveat: pipeline compilation took ~400 frames on our machine, during
//! which nothing renders in any mode — only the verdicts after that are
//! meaningful there.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocatorSettings;
use bevy::render::slab_allocator::SlabAllocatorSettings;
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use bevy::render::RenderApp;
use bevy::window::WindowResolution;

/// Meshes created and destroyed every frame. They share the target's vertex
/// stride (same slab) and vertex count (they fit exactly in the range the
/// target just freed).
const CHURN_COUNT: usize = 64;

const FIRST_CAPTURE: u32 = 60;
const CAPTURE_EVERY: u32 = 60;
const LAST_CAPTURE: u32 = 600;
const EXIT_FRAME: u32 = 620;
const HARD_EXIT_FRAME: u32 = 900;

/// Screenshot captures still waiting for their observer to fire.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Lowest captured frame whose verdict was CORRUPTED (`u32::MAX` if none).
static FIRST_BAD: AtomicU32 = AtomicU32::new(u32::MAX);
static BAD_COUNT: AtomicU32 = AtomicU32::new(0);
static GOOD_COUNT: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `remove` + `insert` (Removed/Added) on an entity with `NoFrustumCulling`.
    Bug,
    /// `insert` only, so the event is `Modified`.
    Modified,
    /// Like `Bug`, minus `NoFrustumCulling`.
    Culled,
    /// Like `Bug`, plus an explicit `set_changed()` on `Mesh3d`.
    Workaround,
    /// Like `Bug`, plus `large_threshold: 0`.
    Dedicated,
}

#[derive(Resource)]
struct Run {
    mode: Mode,
    tag: &'static str,
}

/// The entity under test. Its components are never written after spawn.
#[derive(Component)]
struct Target;

#[derive(Resource)]
struct TargetMesh(Handle<Mesh>);

#[derive(Resource)]
struct SharedMaterial(Handle<StandardMaterial>);

#[derive(Resource, Default)]
struct ChurnEntities(Vec<Entity>);

#[derive(Resource, Default)]
struct FrameNo(u32);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let (mode, tag) = if flag("--modified") {
        (Mode::Modified, "modified")
    } else if flag("--culled") {
        (Mode::Culled, "culled")
    } else if flag("--workaround") {
        (Mode::Workaround, "workaround")
    } else if flag("--dedicated") {
        (Mode::Dedicated, "dedicated")
    } else {
        (Mode::Bug, "bug")
    };
    let _ = std::fs::create_dir_all(format!("screenshots/{tag}"));
    println!("run: {tag} (churn={CHURN_COUNT})");

    let mut app = App::new();
    app.insert_resource(ClearColor(Color::srgb(0.04, 0.04, 0.09)))
        .insert_resource(Run { mode, tag })
        .init_resource::<FrameNo>()
        .init_resource::<ChurnEntities>()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("mesh stale offset repro [{tag}]"),
                resolution: WindowResolution::new(800, 600),
                ..default()
            }),
            ..default()
        }))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            (tick, replace_target_mesh, churn_meshes, capture, maybe_exit).chain(),
        );

    if mode == Mode::Dedicated {
        // `MeshAllocatorSettings` is initialized inside the render sub-app by
        // `MeshAllocatorPlugin::build`, so override it after `add_plugins`.
        app.sub_app_mut(RenderApp)
            .insert_resource(MeshAllocatorSettings {
                slab_allocator_settings: SlabAllocatorSettings {
                    large_threshold: 0,
                    ..default()
                },
                ..default()
            });
    }

    app.run();
}

/// A quad in the XY plane. Every mesh here uses POSITION + COLOR, hence the same
/// vertex stride, hence the same slab (slabs are keyed on class + stride only).
fn quad(corners: [[f32; 3]; 4], color: [f32; 4]) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec());
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![color; 4]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    mesh
}

/// The target's quad: 2x2 world units at the origin, ~48% of the viewport height.
fn target_quad(brightness: f32) -> Mesh {
    quad(
        [
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ],
        [0.0, brightness, 0.0, 1.0],
    )
}

/// A churn quad: same stride and vertex count as the target, but several times
/// out of scale, non-planar, and magenta — so vertices borrowed from one of
/// these show up as giant stretched triangles instead of the small green quad.
fn churn_quad(i: usize) -> Mesh {
    let j = (i % 8) as f32 * 0.5;
    quad(
        [
            [-6.0 - j, -5.0, -15.0],
            [7.0 + j, -4.0, 2.0],
            [5.0, 6.0 + j, -15.0],
            [-6.0, 7.0, 2.0 - j],
        ],
        [1.0, 0.0, 1.0, 1.0],
    )
}

fn setup(
    mut commands: Commands,
    run: Res<Run>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        // Keep framebuffer colours literal so the pixel verdict below is exact.
        Tonemapping::None,
        DebandDither::Disabled,
    ));

    // Unlit + white base colour, so what you see is the vertex colour stored in
    // the slab at whatever offset the draw ends up reading.
    let material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        // Borrowed geometry can end up wound the other way; don't let back-face
        // culling hide the corruption.
        cull_mode: None,
        ..default()
    });
    commands.insert_resource(SharedMaterial(material.clone()));

    let mesh = meshes.add(target_quad(1.0));
    commands.insert_resource(TargetMesh(mesh.clone()));

    // Spawned once, never written again. Nothing in this repro touches any of
    // its components after this frame.
    let mut target = commands.spawn((
        Target,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::IDENTITY,
    ));
    if run.mode != Mode::Culled {
        // Opts the entity out of `calculate_bounds`, which would otherwise
        // rewrite its `Aabb` on every asset change and re-extract it by accident.
        target.insert(NoFrustumCulling);
    }
}

fn tick(mut frame: ResMut<FrameNo>) {
    frame.0 += 1;
}

/// The only thing that touches the target: its mesh **asset**.
fn replace_target_mesh(
    frame: Res<FrameNo>,
    run: Res<Run>,
    target: Res<TargetMesh>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut target_mesh3d: Query<&mut Mesh3d, With<Target>>,
) {
    let brightness = 0.6 + 0.4 * ((frame.0 % 60) as f32 / 60.0);
    let id = target.0.id();
    let fresh = target_quad(brightness);

    if run.mode == Mode::Modified {
        // The entry is live, so this replaces it: `AssetEvent::Modified`.
        meshes.insert(id, fresh).unwrap();
    } else {
        // The entity still holds a strong handle, so the id stays alive and its
        // generation is not recycled: `Removed` then `Added`, never `Modified`.
        meshes.remove(id);
        meshes.insert(id, fresh).unwrap();
    }

    if run.mode == Mode::Workaround {
        // Workaround (a): re-extract the entity so `prepare` re-reads the slab.
        for mut mesh3d in &mut target_mesh3d {
            mesh3d.set_changed();
        }
    }
}

/// Free last frame's batch and allocate a fresh one, so the slab's free list
/// keeps reshuffling and the target's range does not come back at the same offset.
fn churn_meshes(
    mut commands: Commands,
    mut churn: ResMut<ChurnEntities>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<SharedMaterial>,
) {
    // Despawning drops the last strong handle, so the mesh assets are freed.
    for entity in churn.0.drain(..) {
        commands.entity(entity).despawn();
    }
    for i in 0..CHURN_COUNT {
        let mesh = meshes.add(churn_quad(i));
        let entity = commands
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material.0.clone()),
                // Far behind the camera: the churn geometry must never be
                // legitimately visible.
                Transform::from_xyz(0.0, 0.0, 5000.0),
            ))
            .id();
        churn.0.push(entity);
    }
}

/// Queues a screenshot of the primary window every `CAPTURE_EVERY` frames; each
/// capture gets two observers — the pixel verdict below and `save_to_disk`.
fn capture(mut commands: Commands, frame: Res<FrameNo>, run: Res<Run>) {
    let f = frame.0;
    if f < FIRST_CAPTURE || f > LAST_CAPTURE || f % CAPTURE_EVERY != 0 {
        return;
    }
    let path = PathBuf::from(format!("screenshots/{}/frame_{f:04}.png", run.tag));
    PENDING.fetch_add(1, Ordering::SeqCst);
    commands
        .spawn(Screenshot::primary_window())
        .observe(verdict(f))
        .observe(save_to_disk(path));
}

/// Counts the target's green in the middle of the screen and magenta anywhere.
fn verdict(frame: u32) -> impl FnMut(On<ScreenshotCaptured>) {
    move |captured: On<ScreenshotCaptured>| {
        let img = &captured.image;
        let (w, h) = (
            img.texture_descriptor.size.width,
            img.texture_descriptor.size.height,
        );

        // The quad covers the central ~48% of the height and ~36% of the width,
        // so the central 20% x 20% box sits well inside it.
        let (x0, x1) = ((w * 2) / 5, (w * 3) / 5);
        let (y0, y1) = ((h * 2) / 5, (h * 3) / 5);

        let mut center_total = 0u32;
        let mut center_green = 0u32;
        let mut magenta = 0u32;
        for y in 0..h {
            for x in 0..w {
                let Ok(c) = img.get_color_at(x, y) else {
                    continue;
                };
                let c = c.to_srgba();
                let is_green = c.green > 0.45 && c.red < 0.30 && c.blue < 0.30;
                let is_magenta = c.red > 0.45 && c.blue > 0.45 && c.green < 0.35;
                if is_magenta {
                    magenta += 1;
                }
                if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                    center_total += 1;
                    if is_green {
                        center_green += 1;
                    }
                }
            }
        }

        let pct = 100.0 * center_green as f32 / center_total.max(1) as f32;
        let ok = pct >= 90.0 && magenta == 0;
        if ok {
            GOOD_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            BAD_COUNT.fetch_add(1, Ordering::SeqCst);
            let _ = FIRST_BAD.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
                (frame < cur).then_some(frame)
            });
        }
        println!(
            "frame {frame}: center_green={pct:.1}% magenta_px={magenta} -> {}",
            if ok { "OK" } else { "CORRUPTED" }
        );
        PENDING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Exits once every pending screenshot observer has fired (screenshot readback
/// is async), or at the hard cap if one never lands; prints the summary first.
fn maybe_exit(frame: Res<FrameNo>, mut exit: MessageWriter<AppExit>, mut done: Local<bool>) {
    if *done {
        return;
    }
    let waited_out = frame.0 >= EXIT_FRAME && PENDING.load(Ordering::SeqCst) == 0;
    if !waited_out && frame.0 < HARD_EXIT_FRAME {
        return;
    }
    *done = true;
    let first_bad = FIRST_BAD.load(Ordering::SeqCst);
    println!(
        "SUMMARY: ok={} corrupted={} first_corrupted_capture={}",
        GOOD_COUNT.load(Ordering::SeqCst),
        BAD_COUNT.load(Ordering::SeqCst),
        if first_bad == u32::MAX {
            "none".to_string()
        } else {
            first_bad.to_string()
        }
    );
    exit.write(AppExit::Success);
}
