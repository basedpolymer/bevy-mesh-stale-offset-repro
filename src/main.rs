//! Repro (bevy 0.19.1): two ways an entity ends up drawing with a **stale
//! index**, and a probe that catches the second one from outside the engine.
//!
//! # Bug A — stale `first_vertex_index` in the `MeshInputUniform`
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
//! # Bug B — stale `InputUniformIndex` cached inside the retained bin
//!
//! Binned phases are **retained** in 0.19: `RenderBin` stores
//! `IndexMap<MainEntity, InputUniformIndex>`
//! (`bevy_render-0.19.1/src/render_phase/mod.rs:176`) and the batcher builds
//! `PreprocessWorkItem { input_index }` from **that cached copy**, not from the
//! live `RenderMeshInstances`
//! (`bevy_render-0.19.1/src/batching/gpu_preprocessing.rs:1938`). An entity is
//! only re-`add`ed to the bin when `DirtySpecializations` says so — i.e. when
//! its `Mesh3d`/`MeshMaterial3d` (or their assets) changed, or when it entered
//! the view's `VisibleEntities` this frame
//! (`bevy_render-0.19.1/src/camera.rs:975`).
//!
//! Meanwhile `extract_meshes_for_gpu_building` drops the entity's
//! `RenderMeshInstances` entry — returning its `MeshInputUniform` slot to the
//! free list — as soon as `ViewVisibility` reads false
//! (`bevy_pbr-0.19.1/src/render/mesh.rs:2112`), and hands out a *different*
//! slot when the entity comes back (`mesh.rs:1569`, LIFO free list in
//! `gpu_preprocessing.rs:332`).
//!
//! So: flip `ViewVisibility` to false **after** `VisibilitySystems::CheckVisibility`
//! and the view's `VisibleEntities` still contains the entity → nothing dequeues
//! it from the bin → the bin keeps the old index while the entity gets a new
//! one. That is what `--bin-stale` forces, mechanically and deterministically.
//!
//! ## The probe
//!
//! `probe_bins` runs in the render app at `RenderSystems::PhaseSort` (after all
//! of `Queue`, before `Prepare` does the batching) and compares, for every
//! entity in every **batchable** `Opaque3d` bin, the cached `InputUniformIndex`
//! against `RenderMeshInstances::render_mesh_queue_data(..).current_uniform_index`.
//! Mismatch → `BIN-STALE frame=… entity=… cached=… live=… cached_slot_owner=…`.
//!
//! Two blind spots, both structural, neither patchable from outside bevy:
//!
//! * `multidrawable_meshes` (the default path when the GPU supports
//!   `GpuPreprocessingMode::Culling`) keeps its cached indices in
//!   `RenderMultidrawableBatchSet::gpu_buffers`, which is `pub(crate)`; the
//!   `bins: Vec<Option<RenderMultidrawableBin>>` field is private too. Pass
//!   `--no-indirect` to put `NoIndirectDrawing` on the camera, which demotes
//!   multidrawable bins to batchable ones (`render_phase/mod.rs:963`) and makes
//!   the cached index readable. The `PROBE` line prints the container census so
//!   you can see which path a run took.
//! * `unbatchable_meshes` stores no cached index at all — the batcher looks it
//!   up fresh (`gpu_preprocessing.rs:1884`), which is exactly why
//!   `--bin-stale --unbatchable` is the control that must stay clean.
//!
//! # Modes
//!
//! | flag | what changes | expected |
//! | --- | --- | --- |
//! | *(none)* | `remove` + `insert` under the same id, `NoFrustumCulling` | **CORRUPTED** (bug A) |
//! | `--modified` | `insert` only, so the event is `Modified` | clean (bridge 1 covers it) |
//! | `--culled` | same as *(none)* but no `NoFrustumCulling` | clean (bridge 2 covers it) |
//! | `--workaround` | same as *(none)* plus `Mesh3d::set_changed()` | clean |
//! | `--dedicated` | same as *(none)* plus `large_threshold: 0` | clean (offset is always 0) |
//! | `--bin-stale` | static mesh, one forced `ViewVisibility::HIDDEN` window | **CORRUPTED** (bug B) |
//! | `--bin-stale --unbatchable` | ditto plus `NoAutomaticBatching` | clean (fresh index lookup) |
//! | `--bin-stale --mutate-target` | ditto but the mesh asset is `Modified` every frame | clean (re-queued every frame) |
//! | `--rebind` | material-allocator churn, mesh `Modified` every frame | clean, measured |
//! | `--rebind --static-target` | ditto with the target's mesh left alone | clean, measured |
//!
//! Measured on 2026-08-18, Windows 11 / RTX 2060 / Vulkan, debug build:
//! `--bin-stale` is corrupted from the first capture after the window (180) to
//! the last (600), with and without `--no-indirect`; the probe counts 496
//! consecutive stale frames and names the culprit
//! (`cached=0 live=1 cached_slot_owner=decoy`). Every control stayed clean, and
//! so did all four `--rebind` variants (0 stale over 618-1113 checked bin
//! entries).
//!
//! Orthogonal flags: `--no-indirect` (readable bins), `--unbatchable`,
//! `--static-target`, `--mutate-target`, `--mutmat` (touch the target's own
//! material every frame).
//!
//! Screenshots land in `screenshots/<mode>/frame_NNNN.png`; every capture prints
//! a verdict line and the run exits by itself after ~11 s with a `SUMMARY:` line.
//! In `--bin-stale` the corruption shows up as the green quad **vanishing** (it
//! is drawn with the decoy's uniform, whose geometry sits off-screen), so the
//! existing "90 % green in the middle" verdict flags it as CORRUPTED.
//!
//! Verified on Windows 11 (RTX 2060), Vulkan and DX12 (`WGPU_BACKEND=dx12`).
//! DX12 caveat: pipeline compilation took ~400 frames on our machine, during
//! which nothing renders in any mode — only the verdicts after that are
//! meaningful there.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, VisibilitySystems};
use bevy::core_pipeline::core_3d::Opaque3d;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::RenderMeshInstances;
use bevy::prelude::*;
use bevy::render::batching::NoAutomaticBatching;
use bevy::render::mesh::allocator::MeshAllocatorSettings;
use bevy::render::render_phase::ViewBinnedRenderPhases;
use bevy::render::slab_allocator::SlabAllocatorSettings;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use bevy::render::view::NoIndirectDrawing;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::window::WindowResolution;

/// Meshes created and destroyed every frame. They share the target's vertex
/// stride (same slab) and vertex count (they fit exactly in the range the
/// target just freed).
const CHURN_COUNT: usize = 64;
/// Fresh `StandardMaterial`s minted per frame in `--rebind`, to shake the
/// `MaterialBindGroupAllocator`.
const MATERIAL_CHURN_COUNT: usize = 32;

const FIRST_CAPTURE: u32 = 60;
const CAPTURE_EVERY: u32 = 60;
const LAST_CAPTURE: u32 = 600;
const EXIT_FRAME: u32 = 620;
const HARD_EXIT_FRAME: u32 = 900;

/// The two frames on which `--bin-stale` forces `ViewVisibility::HIDDEN` on the
/// target, after `CheckVisibility` has already put it in `VisibleEntities`.
/// Two frames, not one: the slot must already be on the free list *before* the
/// decoy is extracted, otherwise intra-frame ordering could hand the decoy a
/// brand new slot and the target would get its own slot straight back.
/// Deliberately not a multiple of `CAPTURE_EVERY`, so no capture lands inside
/// the window and every verdict describes the steady state.
const HIDE_FIRST_FRAME: u32 = 121;
const HIDE_LAST_FRAME: u32 = 122;
/// The frame the decoy is spawned on: it is extracted at the end of this frame
/// and pops the target's slot off the free list.
const DECOY_FRAME: u32 = 122;
/// How far to the left the decoy sits. At 5 units from a default 45° camera the
/// visible half-width is ~2.8 units, so -6 is comfortably outside the frustum.
const DECOY_OFFSET_X: f32 = -6.0;

/// Screenshot captures still waiting for their observer to fire.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Lowest captured frame whose verdict was CORRUPTED (`u32::MAX` if none).
static FIRST_BAD: AtomicU32 = AtomicU32::new(u32::MAX);
static BAD_COUNT: AtomicU32 = AtomicU32::new(0);
static GOOD_COUNT: AtomicU32 = AtomicU32::new(0);

/// Main-world frame number, readable from the render app (which runs on its own
/// thread under `PipelinedRenderingPlugin`) without any extraction plumbing.
static MAIN_FRAME: AtomicU32 = AtomicU32::new(0);
/// `Entity::to_bits` of the target and of the decoy, same reason.
static TARGET_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
static DECOY_BITS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Probe tallies.
static STALE_HITS: AtomicU32 = AtomicU32::new(0);
static STALE_FRAMES: AtomicU32 = AtomicU32::new(0);
static PROBE_MISSING: AtomicU32 = AtomicU32::new(0);
static PROBE_SEEN: AtomicU32 = AtomicU32::new(0);
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);
/// Peak container census, so the summary can say which path the run took.
static MAX_MULTIDRAW_SETS: AtomicU32 = AtomicU32::new(0);
static MAX_BATCHABLE_ENTITIES: AtomicU32 = AtomicU32::new(0);
static MAX_UNBATCHABLE_BINS: AtomicU32 = AtomicU32::new(0);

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
    /// Bug B: force one `ViewVisibility` desync window (see module docs).
    BinStale,
    /// Bug B, exploratory: shake the material bind group allocator instead.
    Rebind,
}

/// How the target's mesh **asset** is touched each frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mutation {
    /// Left completely alone — nothing marks `Mesh3d` changed, so the entity is
    /// never re-queued and stays retained in its bin.
    None,
    /// `Assets::insert` over a live entry → `AssetEvent::Modified`.
    Modified,
    /// `remove` then `insert` → `Removed` + `Added`, which no bridge covers.
    RemoveInsert,
}

#[derive(Resource)]
struct Run {
    mode: Mode,
    tag: String,
    mutation: Mutation,
    /// `NoAutomaticBatching` on the target: pushes it into `unbatchable_meshes`,
    /// where the batcher re-reads the live index instead of the cached one.
    unbatchable: bool,
    /// `NoIndirectDrawing` on the camera: demotes multidrawable bins to
    /// batchable ones so the probe can actually read the cached index.
    no_indirect: bool,
    /// Touch the target's own `StandardMaterial` every frame.
    mutmat: bool,
}

/// The entity under test. Its components are never written after spawn — except
/// in `--bin-stale`, where `force_hide_target` writes `ViewVisibility` on
/// exactly two frames.
#[derive(Component)]
struct Target;

#[derive(Resource)]
struct TargetMesh(Handle<Mesh>);

#[derive(Resource)]
struct SharedMaterial(Handle<StandardMaterial>);

/// Keeps the decoy's mesh alive.
#[derive(Resource)]
struct DecoyMesh(#[allow(dead_code)] Handle<Mesh>);

#[derive(Resource, Default)]
struct ChurnEntities(Vec<Entity>);

#[derive(Resource, Default)]
struct FrameNo(u32);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().any(|a| a == name);

    // `--bin-stale-unbatchable` is accepted as an alias for the pair.
    let bin_stale_unbatchable = flag("--bin-stale-unbatchable");
    let bin_stale_mutate = flag("--bin-stale-mutate");

    let (mode, base) = if flag("--modified") {
        (Mode::Modified, "modified")
    } else if flag("--culled") {
        (Mode::Culled, "culled")
    } else if flag("--workaround") {
        (Mode::Workaround, "workaround")
    } else if flag("--dedicated") {
        (Mode::Dedicated, "dedicated")
    } else if flag("--bin-stale") || bin_stale_unbatchable || bin_stale_mutate {
        (Mode::BinStale, "bin-stale")
    } else if flag("--rebind") {
        (Mode::Rebind, "rebind")
    } else {
        (Mode::Bug, "bug")
    };

    let unbatchable = flag("--unbatchable") || bin_stale_unbatchable;
    let no_indirect = flag("--no-indirect");
    let mutmat = flag("--mutmat");

    // Defaults per mode, overridable both ways.
    let default_mutation = match mode {
        Mode::Modified => Mutation::Modified,
        // The point of `--bin-stale` is a *retained* bin entry: any per-frame
        // asset mutation puts the entity back in `DirtySpecializations`, which
        // re-`add`s it to the bin with a fresh index and closes the window.
        Mode::BinStale => Mutation::None,
        Mode::Rebind => Mutation::Modified,
        _ => Mutation::RemoveInsert,
    };
    let mutation = if flag("--static-target") {
        Mutation::None
    } else if flag("--mutate-target") || bin_stale_mutate {
        Mutation::Modified
    } else {
        default_mutation
    };

    let mut tag = base.to_string();
    if unbatchable {
        tag.push_str("-unbatchable");
    }
    if no_indirect {
        tag.push_str("-noindirect");
    }
    if mutmat {
        tag.push_str("-mutmat");
    }
    if mutation != default_mutation {
        tag.push_str(match mutation {
            Mutation::None => "-static",
            Mutation::Modified => "-mutate",
            Mutation::RemoveInsert => "-removeinsert",
        });
    }

    let _ = std::fs::create_dir_all(format!("screenshots/{tag}"));
    println!(
        "run: {tag} (churn={CHURN_COUNT}, mutation={}, unbatchable={unbatchable}, \
         no_indirect={no_indirect}, mutmat={mutmat})",
        match mutation {
            Mutation::None => "none",
            Mutation::Modified => "modified",
            Mutation::RemoveInsert => "remove+insert",
        }
    );

    let mut app = App::new();
    app.insert_resource(ClearColor(Color::srgb(0.04, 0.04, 0.09)))
        .insert_resource(Run {
            mode,
            tag: tag.clone(),
            mutation,
            unbatchable,
            no_indirect,
            mutmat,
        })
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
            (
                tick,
                replace_target_mesh,
                touch_target_material,
                churn_meshes,
                spawn_decoy,
                capture,
                maybe_exit,
            )
                .chain(),
        )
        // Must land after `CheckVisibility` *and* after
        // `MarkNewlyHiddenEntitiesInvisible`, so nothing overwrites the forced
        // `HIDDEN` and the view's `VisibleEntities` still lists the target.
        .add_systems(
            PostUpdate,
            force_hide_target.after(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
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

    // The probe is passive and runs in every mode.
    app.sub_app_mut(RenderApp)
        .add_systems(Render, probe_bins.in_set(RenderSystems::PhaseSort));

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

/// The decoy's quad: same size as the target's, parked 40 units to the right so
/// it never touches a pixel. The decoy exists only to claim the
/// `MeshInputUniform` slot the target just gave back, which is what makes the
/// bin's cached index point at *someone else's* uniform.
fn decoy_quad() -> Mesh {
    quad(
        [
            [39.0, -1.0, 0.0],
            [41.0, -1.0, 0.0],
            [41.0, 1.0, 0.0],
            [39.0, 1.0, 0.0],
        ],
        [0.0, 0.2, 1.0, 1.0],
    )
}

fn setup(
    mut commands: Commands,
    run: Res<Run>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mut camera = commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        // Keep framebuffer colours literal so the pixel verdict below is exact.
        Tonemapping::None,
        DebandDither::Disabled,
    ));
    if run.no_indirect {
        // Forces `GpuPreprocessingMode::PreprocessingOnly` for this view, which
        // makes `BinnedRenderPhase::add` demote multidrawable meshes into
        // `batchable_meshes` — the only bin container whose cached
        // `InputUniformIndex` is publicly readable.
        camera.insert(NoIndirectDrawing);
    }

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

    let mut target = commands.spawn((
        Target,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::IDENTITY,
    ));
    // Bug A needs `NoFrustumCulling` to dodge `calculate_bounds`. Bug B needs
    // the entity to stay a normal, CPU-culled, frustum-culled citizen: it must
    // sit in the view's `VisibleEntities` list so nothing dequeues it from the
    // bin while we lie about its `ViewVisibility`.
    if !matches!(run.mode, Mode::Culled | Mode::BinStale | Mode::Rebind) {
        target.insert(NoFrustumCulling);
    }
    if run.unbatchable {
        target.insert(NoAutomaticBatching);
    }
    TARGET_BITS.store(target.id().to_bits(), Ordering::SeqCst);
}

fn tick(mut frame: ResMut<FrameNo>) {
    frame.0 += 1;
    MAIN_FRAME.store(frame.0, Ordering::Relaxed);
}

/// The only thing that touches the target: its mesh **asset**.
fn replace_target_mesh(
    frame: Res<FrameNo>,
    run: Res<Run>,
    target: Res<TargetMesh>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut target_mesh3d: Query<&mut Mesh3d, With<Target>>,
) {
    if run.mutation == Mutation::None {
        return;
    }
    let brightness = 0.6 + 0.4 * ((frame.0 % 60) as f32 / 60.0);
    let id = target.0.id();
    let fresh = target_quad(brightness);

    if run.mutation == Mutation::Modified {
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

/// `--mutmat`: raise `AssetEvent::Modified` on the target's own material every
/// frame, which re-prepares it and can move its bind group slot.
fn touch_target_material(
    run: Res<Run>,
    shared: Res<SharedMaterial>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if !run.mutmat {
        return;
    }
    let _ = materials.get_mut(&shared.0);
}

/// Free last frame's batch and allocate a fresh one, so the slab's free list
/// keeps reshuffling and the target's range does not come back at the same offset.
///
/// In `--rebind` the entities also carry brand new materials every frame, so the
/// `MaterialBindGroupAllocator` churns alongside the mesh allocator.
fn churn_meshes(
    mut commands: Commands,
    run: Res<Run>,
    mut churn: ResMut<ChurnEntities>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    material: Res<SharedMaterial>,
    frame: Res<FrameNo>,
) {
    // Despawning drops the last strong handle, so the mesh assets are freed.
    for entity in churn.0.drain(..) {
        commands.entity(entity).despawn();
    }

    // Fresh materials, dropped again next frame along with their entities.
    let churn_materials: Vec<Handle<StandardMaterial>> = if run.mode == Mode::Rebind {
        (0..MATERIAL_CHURN_COUNT)
            .map(|i| {
                let t = ((frame.0 as usize + i) % 64) as f32 / 64.0;
                materials.add(StandardMaterial {
                    base_color: Color::srgb(1.0, t, 1.0 - t),
                    unlit: true,
                    cull_mode: None,
                    ..default()
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    for i in 0..CHURN_COUNT {
        let mesh = meshes.add(churn_quad(i));
        let mat = if churn_materials.is_empty() {
            material.0.clone()
        } else {
            churn_materials[i % churn_materials.len()].clone()
        };
        let entity = commands
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(mat),
                // Far behind the camera: the churn geometry must never be
                // legitimately visible.
                Transform::from_xyz(0.0, 0.0, 5000.0),
            ))
            .id();
        churn.0.push(entity);
    }
}

/// `--bin-stale`: spawn the entity that will claim the target's freed
/// `MeshInputUniform` slot. `NoFrustumCulling` guarantees it is extracted even
/// though its geometry sits far off-screen, so it never paints a pixel of its
/// own — anything it "draws" on screen can only be the target reading its
/// uniform through a stale bin entry.
fn spawn_decoy(
    mut commands: Commands,
    run: Res<Run>,
    frame: Res<FrameNo>,
    mut meshes: ResMut<Assets<Mesh>>,
    material: Res<SharedMaterial>,
    mut done: Local<bool>,
) {
    if run.mode != Mode::BinStale || *done || frame.0 != DECOY_FRAME {
        return;
    }
    *done = true;
    let mesh = meshes.add(decoy_quad());
    let decoy = commands
        .spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.0.clone()),
            // The transform matters as much as the geometry: with
            // `NoIndirectDrawing` the draw call's vertex range still comes from
            // the CPU side (`DrawMesh` reads the bin's own mesh), so only the
            // `MeshUniform` — i.e. the transform — travels through the stale
            // index. Park the decoy well outside the frustum in *both*
            // channels, so a target drawing from its uniform lands off-screen
            // whichever path the run took.
            Transform::from_xyz(DECOY_OFFSET_X, 0.0, 0.0),
            NoFrustumCulling,
        ))
        .id();
    commands.insert_resource(DecoyMesh(mesh));
    DECOY_BITS.store(decoy.to_bits(), Ordering::SeqCst);
    println!("frame {}: spawned decoy {decoy}", frame.0);
}

/// `--bin-stale`: lie about the target's visibility for exactly two frames.
///
/// This runs after `CheckVisibility`/`MarkNewlyHiddenEntitiesInvisible`, so the
/// view's `VisibleEntities` (and therefore `RenderVisibleEntities`, and
/// therefore `DirtySpecializations::iter_to_dequeue`) never learns the target
/// went away — only `extract_meshes_for_gpu_building` does, and it drops the
/// `RenderMeshInstances` entry and frees the uniform slot.
fn force_hide_target(
    run: Res<Run>,
    frame: Res<FrameNo>,
    mut targets: Query<&mut ViewVisibility, With<Target>>,
) {
    if run.mode != Mode::BinStale
        || frame.0 < HIDE_FIRST_FRAME
        || frame.0 > HIDE_LAST_FRAME
    {
        return;
    }
    for mut view_visibility in &mut targets {
        *view_visibility = ViewVisibility::HIDDEN;
    }
    println!("frame {}: forced ViewVisibility::HIDDEN on the target", frame.0);
}

/// Compares the `InputUniformIndex` cached in every batchable `Opaque3d` bin
/// with the live one in `RenderMeshInstances`. Passive; runs in every mode.
fn probe_bins(
    phases: Res<ViewBinnedRenderPhases<Opaque3d>>,
    instances: Res<RenderMeshInstances>,
    mut last_census: Local<u32>,
) {
    let frame = MAIN_FRAME.load(Ordering::Relaxed);

    let mut multidraw_sets = 0u32;
    let mut batchable_bins = 0u32;
    let mut batchable_entities = 0u32;
    let mut unbatchable_bins = 0u32;
    let mut stale_here = 0u32;

    for phase in phases.values() {
        multidraw_sets += phase.multidrawable_meshes.len() as u32;
        unbatchable_bins += phase.unbatchable_meshes.len() as u32;

        for bin in phase.batchable_meshes.values() {
            batchable_bins += 1;
            for (main_entity, cached) in bin.entities() {
                batchable_entities += 1;
                match instances.render_mesh_queue_data(*main_entity) {
                    Some(data) => {
                        let live = data.current_uniform_index.0;
                        if live != cached.0 {
                            stale_here += 1;
                            let hits = STALE_HITS.fetch_add(1, Ordering::SeqCst) + 1;
                            if should_log(hits, frame) {
                                let owner = owner_of_slot(&instances, cached.0);
                                eprintln!(
                                    "BIN-STALE frame={frame} entity={} cached={} live={} \
                                     cached_slot_owner={} ({})",
                                    describe(*main_entity),
                                    cached.0,
                                    live,
                                    owner
                                        .map(describe)
                                        .unwrap_or_else(|| "<none>".to_string()),
                                    if hits == 1 { "first" } else { "sampled" },
                                );
                            }
                        }
                    }
                    None => {
                        // The bin still lists an entity the render world no
                        // longer has any mesh instance for at all.
                        let missing = PROBE_MISSING.fetch_add(1, Ordering::SeqCst) + 1;
                        if should_log(missing, frame) {
                            eprintln!(
                                "BIN-ORPHAN frame={frame} entity={} cached={} live=<absent>",
                                describe(*main_entity),
                                cached.0,
                            );
                        }
                    }
                }
            }
        }
    }

    if stale_here > 0 {
        STALE_FRAMES.fetch_add(1, Ordering::SeqCst);
    }
    PROBE_SEEN.fetch_add(batchable_entities, Ordering::SeqCst);
    max_store(&MAX_MULTIDRAW_SETS, multidraw_sets);
    max_store(&MAX_BATCHABLE_ENTITIES, batchable_entities);
    max_store(&MAX_UNBATCHABLE_BINS, unbatchable_bins);

    if frame >= *last_census + 120 {
        *last_census = frame;
        eprintln!(
            "PROBE frame={frame} views={} multidraw_batch_sets={multidraw_sets} \
             batchable_bins={batchable_bins} batchable_entities={batchable_entities} \
             unbatchable_bins={unbatchable_bins} stale_now={stale_here}",
            phases.len()
        );
    }
}

/// First ten of a kind, then one every 120 frames — enough to prove persistence
/// without drowning the log.
fn should_log(count: u32, frame: u32) -> bool {
    let yes = count <= 10 || frame % 120 == 0;
    if yes {
        PROBE_LINES.fetch_add(1, Ordering::SeqCst);
    }
    yes
}

fn max_store(cell: &AtomicU32, value: u32) {
    let _ = cell.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
        (value > cur).then_some(value)
    });
}

/// Names an entity as `target` / `decoy` / raw id, so a `BIN-STALE` line reads
/// as an accusation rather than as a pair of numbers.
fn describe(entity: MainEntity) -> String {
    let bits = entity.id().to_bits();
    if bits == TARGET_BITS.load(Ordering::Relaxed) {
        format!("{}=target", entity.id())
    } else if bits == DECOY_BITS.load(Ordering::Relaxed) {
        format!("{}=decoy", entity.id())
    } else {
        format!("{}", entity.id())
    }
}

/// Which entity currently owns the `MeshInputUniform` slot a stale bin entry
/// points at.
fn owner_of_slot(instances: &RenderMeshInstances, slot: u32) -> Option<MainEntity> {
    let RenderMeshInstances::GpuBuilding(gpu) = instances else {
        return None;
    };
    gpu.keys().copied().find(|entity| {
        instances
            .render_mesh_queue_data(*entity)
            .is_some_and(|data| data.current_uniform_index.0 == slot)
    })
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
///
/// Both failure shapes count as corruption: borrowed churn geometry (magenta
/// everywhere, bug A) and a target that has simply stopped appearing because it
/// is being drawn from someone else's uniform (no green in the middle, bug B).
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
    println!(
        "PROBE-SUMMARY: bin_stale_hits={} bin_stale_frames={} bin_orphans={} \
         bin_entries_checked={} max_multidraw_batch_sets={} max_batchable_entities={} \
         max_unbatchable_bins={} lines_printed={}",
        STALE_HITS.load(Ordering::SeqCst),
        STALE_FRAMES.load(Ordering::SeqCst),
        PROBE_MISSING.load(Ordering::SeqCst),
        PROBE_SEEN.load(Ordering::SeqCst),
        MAX_MULTIDRAW_SETS.load(Ordering::SeqCst),
        MAX_BATCHABLE_ENTITIES.load(Ordering::SeqCst),
        MAX_UNBATCHABLE_BINS.load(Ordering::SeqCst),
        PROBE_LINES.load(Ordering::SeqCst),
    );
    exit.write(AppExit::Success);
}
