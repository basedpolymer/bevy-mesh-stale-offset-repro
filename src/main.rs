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
//! ## The probes
//!
//! `probe_bins` runs in the render app at `RenderSystems::PhaseSort` (after all
//! of `Queue`, before `Prepare` does the batching) and compares, for every
//! entity in every **batchable** `Opaque3d` bin, the cached `InputUniformIndex`
//! against `RenderMeshInstances::render_mesh_queue_data(..).current_uniform_index`.
//! Mismatch → `BIN-STALE frame=… entity=… cached=… live=… cached_slot_owner=…`.
//! It also follows the live slot of the two named entities and prints
//! `SLOT-MOVE` / `SLOT-STOLEN` lines, which is the only smoking gun available
//! on the multidraw path (see the blind spots below).
//!
//! An entity in a bin that the render world has no mesh instance for at all —
//! the ghost of bug C below — gets `BIN-ORPHAN frame=… entity=… cached=…
//! live=<absent> cached_slot_owner=…`, naming whoever holds the slot the dead
//! entry still points at.
//!
//! `probe_view` runs alongside it and reads what `extract_cameras` did (or
//! didn't do) to each view: `Ref<ExtractedCamera>::is_changed()` is false on a
//! frame the camera fell through the no-`else` branch, the view is missing from
//! the query entirely on a frame it took the removal branch, and the `added` /
//! `removed` counts it prints come straight out of `RenderVisibleEntitiesClass`
//! — i.e. from exactly what `iter_to_queue` and `iter_to_dequeue` consult.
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
//! # Bug C — a bin entry that outlives the entity, from a plain `despawn`
//!
//! `--bin-stale` above forces `ViewVisibility` from app code, which is honest
//! but artificial. `--ghost-bin` needs nothing of the sort: it despawns an
//! entity while the view is away, and the entity's bin entry survives it —
//! forever.
//!
//! 1. **The window with no view.** `extract_cameras` removes
//!    `ExtractedCamera` / `ExtractedView` / `RenderVisibleEntities` when the
//!    camera's target size is zero (`bevy_render-0.19.1/src/camera.rs:566-571`)
//!    — the branch a **minimized window** takes, `Resized(0, 0)` having put a
//!    zero size in `computed.target_info`. The repro gets there without
//!    minimizing anything under a screenshot harness, by pointing the camera at
//!    a zero-sized `RenderTarget::None`; every line below is the same code.
//! 2. **The despawn.** `Commands::despawn`, nothing else. Extraction still runs
//!    — it does not care about views — so the entity's `RenderMeshInstances`
//!    entry goes away and its `MeshInputUniform` slot goes back on the LIFO
//!    free list (`bevy_pbr-0.19.1/src/render/mesh.rs:2068-2078` →
//!    `gpu_preprocessing.rs:345-347`). But `queue_material_meshes` iterates
//!    *views* (`bevy_pbr-0.19.1/src/material.rs:1127`), and there is none, so
//!    `iter_to_dequeue` (`:1157-1165`) never runs. The next frame
//!    `clear_dirty_specializations` (`camera.rs:1038-1042`) wipes the record
//!    that the entity ever went away. Nothing sweeps bins against
//!    `RenderMeshInstances` (`render_phase/mod.rs:1309-1315`), so the entry is
//!    a **ghost**, permanently.
//! 3. **The restore.** `RenderVisibleEntities` comes back default-empty via
//!    `#[require]` (`camera.rs:454`, `:574-580`), so the diff reports every
//!    live entity as `added` and they are all queued afresh. That is the
//!    control built into the bug run itself: the living half heals, the dead
//!    one cannot.
//! 4. **The tenant.** The sky is despawned before the window and respawned
//!    after it, so it pops the victim's slot off the LIFO free list. From then
//!    on the ghost's cached `InputUniformIndex` names a **live** uniform:
//!    `BIN-ORPHAN … cached=10 live=<absent> cached_slot_owner=…=sky`.
//! 5. **What it does to the screen.** Worse than a wrong offset. The batch's
//!    representative entity is simply the first one in the bin
//!    (`render_phase/mod.rs:491-499`, `gpu_preprocessing.rs:2193`), the ghost
//!    can be it, and `DrawMesh` then fails to resolve its mesh and returns
//!    `Skip` (`mesh.rs:4450-4452`) — killing the whole draw. On the multidraw
//!    path that is one draw call per *batch set*, so the screen goes **black**:
//!    nine live tiles and the sky, gone, because of one entity that no longer
//!    exists. With `--no-indirect` the sky is a separate batch and survives, so
//!    the nine tiles vanish and the gradient stays.
//!
//! Note that `Camera::is_active = false` is **not** a way in, and
//! `--ghost-bin --inactive` is the control that shows it: it removes the same
//! components (`camera.rs:544-549`), but `extract_core_3d_camera_phases` also
//! drops the view's whole `Opaque3d` phase, bins included
//! (`bevy_core_pipeline-0.19.1/src/core_3d/mod.rs:507`, `:529`), so there is
//! nothing left for a ghost to live in.
//!
//! # Bug F — the same ghost in a *sorted* phase eats its live neighbours
//!
//! `SortedRenderPhase` is retained too since 0.19
//! (`add_retained`, `bevy_render-0.19.1/src/render_phase/mod.rs:1813`;
//! `ViewSortedRenderPhases::prepare_for_new_frame` drains only
//! `transient_items`, `:1587-1601`), it is reached through the exact same
//! view-less window as bug C, and its only dequeue is the same one
//! (`transparent_phase.remove(Entity::PLACEHOLDER, main_entity)`,
//! `bevy_pbr-0.19.1/src/material.rs:1164`, inside the loop over
//! `views: Query<(&ExtractedView, &RenderVisibleEntities)>`, `:1127`). So a
//! translucent mesh despawned while the window is minimized leaves a permanent
//! item in `Transparent3d` — and there the consequence is worse than a wrong
//! uniform, because sorted phases walk their items by *stride*:
//!
//! 1. The batcher skips an item it has no `RenderMeshInstance` for with a bare
//!    `continue` (`batching/gpu_preprocessing.rs:1626-1637`) that does **not**
//!    reset the item's `batch_range` — the range stays whatever `flush` wrote
//!    on the last frame the entity was alive (`:1496-1507`).
//! 2. `SortedRenderPhase::render_range` (`render_phase/mod.rs:1886-1896`)
//!    draws the item and then advances by `batch_range.len()`. The ghost's own
//!    draw is harmless — `DrawMesh` cannot resolve its mesh and returns `Skip`
//!    (`bevy_pbr-0.19.1/src/render/mesh.rs:4450-4452`) — but the *stride* is
//!    not: a ghost whose stale range is `N` long swallows the `N-1` **live**
//!    items that follow it in the sorted order. Nothing draws them; they are
//!    simply gone.
//!
//! A ghost only bites if it was a batch representative, i.e. if its stale
//! `batch_range` is 2 or more; a length-1 ghost advances the cursor by one and
//! is inert. `--ghost-sorted --single` is that control, and it changes nothing
//! else in the scene: it puts `NoAutomaticBatching` on the entity that is about
//! to die, so its flushed range is `0..1` instead of `0..3`.
//!
//! `--ghost-sorted` builds the smallest scene that shows it: one opaque sky, and
//! a three-instance batch of `AlphaMode::Blend` panes sharing one mesh and one
//! material. The ghost is the *farthest* of the three (back-to-front means an
//! ascending sort on view-space Z, `core_3d/mod.rs:426-434`), so it is the batch
//! representative and the first item; it is also parked off-screen with
//! `NoFrustumCulling`, so it never paints a pixel of its own and everything the
//! run shows comes from its effect on the other two. Those two are the live
//! victims: they tile the middle of the screen and must survive.
//!
//! A second consequence is visible in the source but *not* forced by this repro,
//! so it is reported as such: the walk resumes at `ghost_index + N`, which is
//! only the next batch representative as long as the phase has kept the same
//! item count. Land on a batch *member* instead and you draw its mesh through
//! whatever `batch_range` / `extra_index` that member still carries — and a
//! retained `PhaseItemExtraIndex::IndirectParametersIndex` names slots that
//! `clear_indirect_parameters_buffers` (`gpu_preprocessing.rs:2642-2646`) and
//! `allocate` (`:1691-1692`, `:1717-1718`) have handed to a different batch this
//! frame, so `multi_draw_indexed_indirect` reads another batch's parameters
//! (`mesh.rs:4488-4546`).
//!
//! ## The sorted probe
//!
//! `probe_sorted` runs in the render app at `RenderSystems::PrepareBindGroups`,
//! i.e. *after* `batch_and_prepare_sorted_render_phase`, so it reads the exact
//! `batch_range`s `render_range` is about to consume. `SortedRenderPhase::items`
//! is `pub`, so unlike the binned probe it has no blind spot on the multidraw
//! path. For each view it:
//!
//! * names every item the render world has no mesh instance for —
//!   `SORTED-GHOST frame=… index=… entity=… batch_range=… extra_index=…`;
//! * replays `render_range`'s walk (land, draw, `index += batch_range.len()`),
//!   marking instance slots only for items that are actually alive, since a
//!   ghost's draw returns `Skip`, and reports every live item whose instance is
//!   never drawn as `SORTED-SWALLOWED`;
//! * reports a live item that is landed on with a `batch_range` that does not
//!   start at its own instance slot as `SORTED-MISDRAW` (the second consequence
//!   above; expected to stay at 0 in this repro).
//!
//! # The no-`else` branch of `extract_cameras`, and why `--frozen-view` stops there
//!
//! `extract_cameras` also has an `if let` with **no `else`**
//! (`bevy_render-0.19.1/src/camera.rs:555-696`): when
//! `camera.physical_target_size()` is `None` it neither updates *nor removes*
//! the view, which stays frozen at its last good value while the main world
//! moves on. It is reachable from public API: `physical_target_size()` is just
//! `computed.target_info` mapped (`bevy_camera-0.19.1/src/camera.rs:515-517`),
//! and **re-inserting the `Camera` component** — an ordinary way to change
//! `order`, `is_active`, `clear_color`… — resets that field to `None`.
//! `camera_system` does not put it back: its recompute is gated on window/image
//! events, `Camera::is_added` (false for a re-insert), `Projection` changes and
//! viewport changes (`camera.rs:387-392`), none of which fire.
//!
//! `--frozen-view` does exactly that, and it is **not** a working repro: two
//! frames later the app dies of a wgpu validation error. The stale
//! `ExtractedView` keeps `prepare_cluster_dummy_textures`
//! (`bevy_pbr-0.19.1/src/cluster/gpu.rs:1428-1447`) in the running while the
//! freshly extracted cluster config is zero-sized, and a 0-dimension texture is
//! a hard error. Kept in the repo because that is worth knowing: the missing
//! `else` does not merely freeze a view, it takes the process down.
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
//! | `--ghost-bin` | despawn while the camera's target is zero-sized | **CORRUPTED** (bug C) |
//! | `--ghost-bin --no-indirect` | ditto, bins readable by the probe | **CORRUPTED**, and `BIN-ORPHAN` |
//! | `--ghost-bin --no-freeze` | same timeline, view never leaves | clean (the despawn is dequeued) |
//! | `--ghost-bin --late-victim` | despawn one frame *after* the window | clean (ditto) |
//! | `--ghost-bin --inactive` | same window via `is_active = false` | clean (the phase is dropped too) |
//! | `--ghost-sorted` | same window, but the victim is one of three batched `AlphaMode::Blend` panes | **CORRUPTED** (bug F) |
//! | `--ghost-sorted --no-freeze` | same timeline, view never leaves | clean (the despawn is dequeued) |
//! | `--ghost-sorted --single` | ditto but the victim is `NoAutomaticBatching`, so its stale range is `0..1` | clean (a length-1 ghost is inert) |
//! | `--frozen-view` | `Camera` re-insert; the no-`else` branch | validation error, app quits |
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
//! Same day, same machine, `--ghost-bin`: clean at captures 60 and 120,
//! corrupted at every capture from 180 to 600. On the default multidraw path
//! the whole screen is black; with `--no-indirect` the nine tiles are gone and
//! the sky remains, and the probe prints 458 consecutive `BIN-ORPHAN` frames
//! ending at `cached=10 live=<absent> cached_slot_owner=…=sky`. All three
//! controls (`--no-freeze`, `--late-victim`, `--inactive`) stayed clean, and
//! `--ghost-bin --late-victim --no-indirect` did so with the probe looking:
//! 6334 bin entries checked, 0 orphans.
//!
//! Orthogonal flags: `--no-indirect` (readable bins), `--unbatchable`,
//! `--static-target`, `--mutate-target`, `--mutmat` (touch the target's own
//! material every frame).
//!
//! Screenshots land in `screenshots/<mode>/frame_NNNN.png`; every capture prints
//! a verdict line and the run exits by itself after ~11 s with a `SUMMARY:` line.
//! In `--bin-stale` the corruption shows up as the green quad **vanishing** (it
//! is drawn with the decoy's uniform, whose geometry sits off-screen), so the
//! existing "90 % green in the middle" verdict flags it as CORRUPTED. In
//! `--ghost-bin` the verdict also requires the four screen corners to still be
//! sky, so that both shapes the corruption can take are caught.
//!
//! Verified on Windows 11 (RTX 2060), Vulkan and DX12 (`WGPU_BACKEND=dx12`).
//! DX12 caveat: pipeline compilation took ~400 frames on our machine, during
//! which nothing renders in any mode — only the verdicts after that are
//! meaningful there.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, VisibilitySystems};
use bevy::camera::RenderTarget;
use bevy::core_pipeline::core_3d::{Opaque3d, Transparent3d};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::RenderMeshInstances;
use bevy::prelude::*;
use bevy::render::batching::NoAutomaticBatching;
use bevy::render::camera::ExtractedCamera;
use bevy::render::mesh::allocator::MeshAllocatorSettings;
use bevy::render::render_phase::{
    PhaseItem, PhaseItemExtraIndex, ViewBinnedRenderPhases, ViewSortedRenderPhases,
};
use bevy::render::slab_allocator::SlabAllocatorSettings;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use bevy::render::view::{NoIndirectDrawing, RenderVisibleEntities};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::window::{WindowRef, WindowResolution};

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

/// `--frozen-view` timeline. Every step gets its own frame, because each one
/// has to be *extracted* before the next happens; and nothing lands on a
/// capture frame, so every verdict describes a steady state.
///
/// * `FREEZE_FRAME`: the `Camera` component is re-inserted. From the next
///   extraction on, `physical_target_size()` is `None` and the view is frozen.
/// * `FV_HIDE_FRAME`: the target goes `Visibility::Hidden`. Extraction frees
///   its `MeshInputUniform` slot; the frozen view diff stays silent.
/// * `FV_SKY_FRAME`: the sky is spawned and pops that slot off the LIFO free
///   list. It is invisible to the frozen view, so it is not queued anywhere.
/// * `FV_SHOW_FRAME`: the target comes back and gets a *different* slot, while
///   its bin entry still names the old one — now the sky's.
/// * `UNFREEZE_FRAME`: a `Projection` write makes `camera_system` recompute
///   `target_info`, and extraction resumes. Nothing heals: the target was in
///   the visible list before the window and is in it after.
const FREEZE_FRAME: u32 = 100;
const FV_HIDE_FRAME: u32 = 103;
const FV_SKY_FRAME: u32 = 106;
const FV_SHOW_FRAME: u32 = 109;
const UNFREEZE_FRAME: u32 = 112;

/// `--ghost-bin` timeline. Same shape as above: one step per frame, because
/// each one has to be extracted before the next makes sense, and nothing lands
/// on a capture frame.
///
/// * `SKY_DESPAWN_FRAME`: the sky goes away while the view is still alive, so
///   it is dequeued from its bin normally and its uniform slot is freed.
/// * `WINDOW_OPEN_FRAME`: the camera's `RenderTarget` becomes zero-sized. That
///   is the branch a minimized window takes (`camera.rs:566-571`): the render
///   world's `ExtractedView` is *removed*, while the phase itself survives —
///   `extract_core_3d_camera_phases` only drops phases for cameras that are
///   `is_active == false` (`core_3d/mod.rs:507`, `:529`).
/// * `VICTIM_DESPAWN_FRAME`: the victim is despawned inside that window. Its
///   uniform slot is freed as usual, but `queue_material_meshes` has no view to
///   iterate (`material.rs:1127-1131`), so `iter_to_dequeue` never runs and
///   `clear_dirty_specializations` wipes the evidence next frame
///   (`camera.rs:1038-1042`). Its bin entry is a ghost, forever.
/// * `WINDOW_CLOSE_FRAME`: the target is restored. Everything *alive* is queued
///   afresh, because `RenderVisibleEntities` came back empty — that is the
///   built-in control showing the living half heals.
/// * `SKY_RESPAWN_FRAME`: the sky comes back and pops the victim's slot off the
///   LIFO free list. From here on the ghost reads a live uniform.
///
/// The window sits late enough that captures 60 and 120 are both clean
/// references: on the `--no-indirect` path this machine is still compiling
/// pipelines at frame 60 and renders nothing at all.
const SKY_DESPAWN_FRAME: u32 = 156;
const WINDOW_OPEN_FRAME: u32 = 160;
const VICTIM_DESPAWN_FRAME: u32 = 161;
const WINDOW_CLOSE_FRAME: u32 = 163;
const SKY_RESPAWN_FRAME: u32 = 166;
/// `--late-victim`: despawn the victim *after* the window instead of inside it.
const LATE_VICTIM_FRAME: u32 = 165;

/// `--ghost-bin`'s tile grid: nine quads sharing one mesh asset and one
/// material, so the victim is one entry among many in a bin that keeps a live
/// representative — without one, the whole batch would simply not be drawn.
const TILE_HALF: f32 = 0.6;
const TILE_POSITIONS: [[f32; 2]; 9] = [
    [0.0, 0.0],
    [-1.5, 0.0],
    [1.5, 0.0],
    [0.0, 1.3],
    [0.0, -1.3],
    [-1.5, 1.3],
    [1.5, 1.3],
    [-1.5, -1.3],
    [1.5, -1.3],
];
/// The victim is a tenth tile parked off to the side with `NoFrustumCulling`:
/// in the bin, never on screen. A clean run cannot tell it apart from a run
/// where it never existed, so anything the corrupted run shows comes from the
/// ghost and nothing else.
const VICTIM_X: f32 = -8.0;

/// The sky quad's half extents in local space, the depth it sits at and the
/// scale its transform applies. The scale matters: on the paths where a *live*
/// entity wins the batch's mesh election, the ghost is drawn as a tile at the
/// sky's transform, and x30 is what turns that into something a screenshot can
/// see.
const SKY_HALF_WIDTH: f32 = 1.4;
const SKY_HALF_HEIGHT: f32 = 1.05;
const SKY_Z: f32 = -29.8;
const SKY_SCALE: f32 = 30.0;
/// The sky's own vertices sit slightly *behind* its transform's plane, so that
/// anything drawn *at* that transform lands in front of the sky rather than
/// z-fighting with it.
const SKY_LOCAL_Z: f32 = -0.01;

/// `--ghost-sorted`'s translucent veil: three instances of **one** mesh asset
/// with **one** `AlphaMode::Blend` material, so they form a single batch in the
/// retained `Transparent3d` phase and the first of them is its representative.
///
/// A pane is 3.5 x 3.4 world units. At ~5.9 units from a default 45° camera the
/// viewport is ~4.89 units tall and ~6.52 wide, so the two live panes side by
/// side span the full width and the middle ~70 % of the height: each covers half
/// of the central box the verdict measures — losing *either* one drops it below
/// the 90 % threshold — while the four corner boxes the verdict also reads
/// (8 % x 8 %, i.e. everything above |y| = 2.05) stay bare sky.
const VEIL_HALF_WIDTH: f32 = 1.75;
const VEIL_HALF_HEIGHT: f32 = 1.7;
/// Vertex alpha of the veil. Blended over the sky's middle band this still
/// leaves an unambiguously green-dominant pixel; see `verdict`.
const VEIL_ALPHA: f32 = 0.75;
/// Where the three panes sit. Back-to-front sorting is an *ascending* sort on
/// view-space Z (`core_3d/mod.rs:426-434`), and view-space Z grows towards the
/// camera, so the most negative world Z sorts **first** — that is the ghost, and
/// being first is what makes it the batch representative whose `batch_range`
/// covers all three instances.
///
/// The ghost is parked at `VICTIM_X` with `NoFrustumCulling`: in the phase,
/// never on screen. The two live panes overlap by 0.2 units at the vertical
/// centre line so the seam cannot leak a column of background pixels.
const VEIL_GHOST_Z: f32 = -1.0;
const VEIL_LEFT_PANE: (f32, f32) = (-1.65, -0.9);
const VEIL_RIGHT_PANE: (f32, f32) = (1.65, -0.85);

/// Screenshot captures still waiting for their observer to fire.
static PENDING: AtomicUsize = AtomicUsize::new(0);
/// Lowest captured frame whose verdict was CORRUPTED (`u32::MAX` if none).
static FIRST_BAD: AtomicU32 = AtomicU32::new(u32::MAX);
static BAD_COUNT: AtomicU32 = AtomicU32::new(0);
static GOOD_COUNT: AtomicU32 = AtomicU32::new(0);

/// Main-world frame number, readable from the render app (which runs on its own
/// thread under `PipelinedRenderingPlugin`) without any extraction plumbing.
static MAIN_FRAME: AtomicU32 = AtomicU32::new(0);
/// `Entity::to_bits` of the target, of the decoy and of the sky, same reason.
static TARGET_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
static DECOY_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
static SKY_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
/// `--ghost-sorted`'s two live veil panes, so the probe lines name them.
static PANE_L_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
static PANE_R_BITS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Probe tallies.
static STALE_HITS: AtomicU32 = AtomicU32::new(0);
static STALE_FRAMES: AtomicU32 = AtomicU32::new(0);
static PROBE_MISSING: AtomicU32 = AtomicU32::new(0);
static PROBE_SEEN: AtomicU32 = AtomicU32::new(0);
static PROBE_LINES: AtomicU32 = AtomicU32::new(0);
/// `probe_sorted` tallies (bug F). `sorted_ghosts` counts item-frames whose
/// `main_entity` has no `RenderMeshInstance`; `sorted_swallowed` counts live
/// items whose instance the `render_range` walk never draws; `sorted_misdrawn`
/// counts live items that are landed on with a `batch_range` that does not start
/// at their own instance slot.
static SORTED_GHOSTS: AtomicU32 = AtomicU32::new(0);
static SORTED_GHOST_FRAMES: AtomicU32 = AtomicU32::new(0);
static SORTED_SWALLOWED: AtomicU32 = AtomicU32::new(0);
static SORTED_SWALLOWED_FRAMES: AtomicU32 = AtomicU32::new(0);
static SORTED_MISDRAWN: AtomicU32 = AtomicU32::new(0);
static SORTED_ITEMS_SEEN: AtomicU32 = AtomicU32::new(0);
static MAX_SORTED_ITEMS: AtomicU32 = AtomicU32::new(0);
/// Peak container census, so the summary can say which path the run took.
static MAX_MULTIDRAW_SETS: AtomicU32 = AtomicU32::new(0);
static MAX_BATCHABLE_ENTITIES: AtomicU32 = AtomicU32::new(0);
static MAX_UNBATCHABLE_BINS: AtomicU32 = AtomicU32::new(0);

/// `probe_view` tallies: frames on which `extract_cameras` did not rewrite the
/// view at all, and how many of those also had an empty added/removed diff.
static FROZEN_FRAMES: AtomicU32 = AtomicU32::new(0);
static MUTE_DIFF_FRAMES: AtomicU32 = AtomicU32::new(0);
/// Slot bookkeeping, the only smoking gun the multidraw path leaves readable:
/// the live uniform slot of the target and of the sky, and the number of frames
/// the sky spent sitting on the slot the target was queued with.
static TARGET_SLOT: AtomicU32 = AtomicU32::new(u32::MAX);
static SKY_SLOT: AtomicU32 = AtomicU32::new(u32::MAX);
static QUEUED_SLOT: AtomicU32 = AtomicU32::new(u32::MAX);
static SLOT_STOLEN_FRAMES: AtomicU32 = AtomicU32::new(0);

/// Frame window the probes narrate line by line (`--frozen-view` and
/// `--ghost-bin` only; left empty otherwise, so the other modes keep their
/// 120-frame census).
static VERBOSE_FROM: AtomicU32 = AtomicU32::new(u32::MAX);
static VERBOSE_TO: AtomicU32 = AtomicU32::new(0);
/// The frame the view goes away, after which nothing can refresh a bin's cached
/// index any more — so the last slot seen before it is the one the bin is stuck
/// with.
static WINDOW_OPEN_AT: AtomicU32 = AtomicU32::new(u32::MAX);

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
    /// Bug B': freeze the render-world view instead, using public API only.
    FrozenView,
    /// Bug C: despawn an entity while the view is gone, so it is never dequeued
    /// from its bin and the entry outlives it.
    GhostBin,
    /// Bug F: the same despawn, but the victim is a batched `AlphaMode::Blend`
    /// mesh, so the ghost lands in the retained *sorted* `Transparent3d` phase
    /// and its stale `batch_range` swallows the live items behind it.
    GhostSorted,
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
    /// `--frozen-view` / `--ghost-bin`: actually take the view away.
    /// `--no-freeze` clears it, which leaves the scene and its timeline in
    /// place and is the control proving the missing view is what breaks things.
    freeze: bool,
    /// `--ghost-bin --late-victim`: despawn the victim one frame *after* the
    /// window instead of inside it.
    late_victim: bool,
    /// `--ghost-bin --inactive`: reach the other removal branch, via
    /// `Camera::is_active`. Expected clean, and the reason is worth seeing.
    inactive: bool,
    /// `--ghost-sorted --single`: `NoAutomaticBatching` on the entity about to
    /// die, so the range it leaves behind is `0..1` and its stride swallows
    /// nothing. The control that isolates `batch_range.len()` as the weapon.
    single: bool,
}

/// The entity under test. Its components are never written after spawn — except
/// in `--bin-stale`, where `force_hide_target` writes `ViewVisibility` on
/// exactly two frames, and in `--frozen-view`, where its `Visibility` is
/// toggled twice.
///
/// In `--ghost-bin` this is the *victim*: the entity that gets despawned while
/// the view is away, and whose bin entry survives it.
#[derive(Component)]
struct Target;

/// The sky, so it can be found again to be despawned.
#[derive(Component)]
struct Sky;

#[derive(Resource)]
struct TargetMesh(Handle<Mesh>);

/// The camera, so `freeze_view` can reach it without a marker query.
#[derive(Resource)]
struct CameraEntity(Entity);

/// Keeps the sky's mesh alive from `Startup`, so its slab range is allocated
/// long before the freeze window and only the *uniform* slot moves during it.
#[derive(Resource)]
struct SkyMesh(Handle<Mesh>);

#[derive(Resource)]
struct SharedMaterial(Handle<StandardMaterial>);

/// Keeps the decoy's mesh alive.
#[derive(Resource)]
struct DecoyMesh(#[allow(dead_code)] Handle<Mesh>);

/// Keeps `--ghost-sorted`'s veil mesh and its `AlphaMode::Blend` material alive
/// for the whole run: all three panes, ghost included, must share both.
#[derive(Resource)]
struct VeilAssets {
    #[allow(dead_code)]
    mesh: Handle<Mesh>,
    #[allow(dead_code)]
    material: Handle<StandardMaterial>,
}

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
    } else if flag("--frozen-view") {
        (Mode::FrozenView, "frozen-view")
    } else if flag("--ghost-bin") {
        (Mode::GhostBin, "ghost-bin")
    } else if flag("--ghost-sorted") {
        (Mode::GhostSorted, "ghost-sorted")
    } else if flag("--rebind") {
        (Mode::Rebind, "rebind")
    } else {
        (Mode::Bug, "bug")
    };

    let unbatchable = flag("--unbatchable") || bin_stale_unbatchable;
    let no_indirect = flag("--no-indirect");
    let mutmat = flag("--mutmat");
    let freeze = !flag("--no-freeze");
    let late_victim = flag("--late-victim");
    let inactive = flag("--inactive");
    let single = flag("--single");

    // Defaults per mode, overridable both ways.
    let default_mutation = match mode {
        Mode::Modified => Mutation::Modified,
        // The point of `--bin-stale`, `--frozen-view` and `--ghost-bin` is a
        // *retained* bin entry: any per-frame asset mutation puts the entity
        // back in `DirtySpecializations`, which re-`add`s it to the bin with a
        // fresh index and closes the window.
        Mode::BinStale | Mode::FrozenView | Mode::GhostBin | Mode::GhostSorted => Mutation::None,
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
    if matches!(mode, Mode::FrozenView | Mode::GhostBin | Mode::GhostSorted) && !freeze {
        tag.push_str("-nofreeze");
    }
    if matches!(mode, Mode::GhostBin | Mode::GhostSorted) && late_victim {
        tag.push_str("-latevictim");
    }
    if mode == Mode::GhostBin && inactive {
        tag.push_str("-inactive");
    }
    if mode == Mode::GhostSorted && single {
        tag.push_str("-single");
    }
    if mutation != default_mutation {
        tag.push_str(match mutation {
            Mutation::None => "-static",
            Mutation::Modified => "-mutate",
            Mutation::RemoveInsert => "-removeinsert",
        });
    }

    let scene_mode = matches!(mode, Mode::FrozenView | Mode::GhostBin | Mode::GhostSorted);
    let churning = !matches!(mode, Mode::FrozenView | Mode::GhostSorted);
    let _ = std::fs::create_dir_all(format!("screenshots/{tag}"));
    println!(
        "run: {tag} (churn={}, mutation={}, unbatchable={unbatchable}, \
         no_indirect={no_indirect}, mutmat={mutmat}, freeze={freeze}, \
         late_victim={late_victim}, inactive={inactive}, single={single})",
        if churning { CHURN_COUNT } else { 0 },
        match mutation {
            Mutation::None => "none",
            Mutation::Modified => "modified",
            Mutation::RemoveInsert => "remove+insert",
        }
    );

    // Narrate the whole window, plus a couple of frames either side.
    match mode {
        Mode::FrozenView => {
            VERBOSE_FROM.store(FREEZE_FRAME - 2, Ordering::SeqCst);
            VERBOSE_TO.store(UNFREEZE_FRAME + 2, Ordering::SeqCst);
            WINDOW_OPEN_AT.store(FREEZE_FRAME, Ordering::SeqCst);
        }
        Mode::GhostBin => {
            VERBOSE_FROM.store(SKY_DESPAWN_FRAME - 2, Ordering::SeqCst);
            VERBOSE_TO.store(SKY_RESPAWN_FRAME + 2, Ordering::SeqCst);
            WINDOW_OPEN_AT.store(WINDOW_OPEN_FRAME, Ordering::SeqCst);
        }
        Mode::GhostSorted => {
            VERBOSE_FROM.store(WINDOW_OPEN_FRAME - 3, Ordering::SeqCst);
            VERBOSE_TO.store(WINDOW_CLOSE_FRAME + 4, Ordering::SeqCst);
            WINDOW_OPEN_AT.store(WINDOW_OPEN_FRAME, Ordering::SeqCst);
        }
        _ => {}
    }

    // The scene modes read their verdict off the sky's gradient, so the empty
    // part of the framebuffer has to be unambiguously *not* the sky.
    let clear = if scene_mode {
        Color::BLACK
    } else {
        Color::srgb(0.04, 0.04, 0.09)
    };

    let mut app = App::new();
    app.insert_resource(ClearColor(clear))
        .insert_resource(Run {
            mode,
            tag: tag.clone(),
            mutation,
            unbatchable,
            no_indirect,
            mutmat,
            freeze,
            late_victim,
            inactive,
            single,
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
                freeze_view,
                toggle_target_visibility,
                blank_view,
                despawn_victim,
                manage_sky,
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

    // The probes are passive and run in every mode.
    app.sub_app_mut(RenderApp).add_systems(
        Render,
        (probe_view, probe_bins)
            .chain()
            .in_set(RenderSystems::PhaseSort),
    );
    // The sorted probe has to read the `batch_range`s that `render_range` will
    // consume, so it runs after `batch_and_prepare_sorted_render_phase`
    // (`RenderSystems::PrepareResourcesBatchPhases`) rather than at `PhaseSort`.
    app.sub_app_mut(RenderApp).add_systems(
        Render,
        probe_sorted.in_set(RenderSystems::PrepareBindGroups),
    );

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

/// A mesh carrying POSITION + NORMAL + UV_0 + COLOR, i.e. a 48-byte vertex.
///
/// `--frozen-view` builds *both* the target and the sky this way on purpose:
/// `MeshAllocator` keys its slabs on the vertex layout, so an identical layout
/// puts the two meshes in the same slab, and a stale `first_vertex_index` still
/// lands on real vertices instead of past the end of the buffer.
fn fat_mesh(
    positions: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
) -> Mesh {
    let vertex_count = positions.len();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; vertex_count]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// A green quad of half-size `half` in the 48-byte layout. 4 vertices, 6
/// indices. `--frozen-view`'s target (half 1.0) and `--ghost-bin`'s tiles
/// (half `TILE_HALF`) are both this.
fn fat_quad(half: f32, brightness: f32) -> Mesh {
    fat_mesh(
        vec![
            [-half, -half, 0.0],
            [half, -half, 0.0],
            [half, half, 0.0],
            [-half, half, 0.0],
        ],
        vec![[0.0, brightness, 0.0, 1.0]; 4],
        vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        vec![0, 1, 2, 0, 2, 3],
    )
}

/// The sky: a quad with a three-stop vertical gradient in vertex colours,
/// scaled up by its transform until it covers the viewport. 6 vertices and 12
/// indices, i.e. deliberately *not* the same counts as the quads it shares a
/// slab with — so a draw that reads the sky's `first_vertex_index` /
/// `index_count` cannot possibly be mistaken for a correct one.
fn sky_quad() -> Mesh {
    let (x, y, z) = (SKY_HALF_WIDTH, SKY_HALF_HEIGHT, SKY_LOCAL_Z);
    let top = [0.03, 0.06, 0.45, 1.0];
    let middle = [0.25, 0.05, 0.50, 1.0];
    let bottom = [0.75, 0.30, 0.02, 1.0];
    fat_mesh(
        vec![
            [-x, y, z],
            [x, y, z],
            [-x, 0.0, z],
            [x, 0.0, z],
            [-x, -y, z],
            [x, -y, z],
        ],
        vec![top, top, middle, middle, bottom, bottom],
        vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [0.0, 0.5],
            [1.0, 0.5],
            [0.0, 1.0],
            [1.0, 1.0],
        ],
        vec![0, 2, 1, 1, 2, 3, 2, 4, 3, 3, 4, 5],
    )
}

/// A veil pane: a wide green quad whose vertex alpha is `VEIL_ALPHA`, in the
/// same 48-byte layout as the sky so both share a slab.
///
/// All three panes of `--ghost-sorted` are instances of this **one** asset with
/// **one** material: `get_index_and_compare_data` compares the material's bind
/// group and the mesh's slabs (`bevy_pbr-0.19.1/src/render/mesh.rs:2794-2801`),
/// so identical mesh + identical material is what guarantees they end up in a
/// single batch rather than three, on both the multidraw and the
/// `--no-indirect` path.
fn veil_quad() -> Mesh {
    let (x, y) = (VEIL_HALF_WIDTH, VEIL_HALF_HEIGHT);
    fat_mesh(
        vec![[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]],
        vec![[0.0, 1.0, 0.0, VEIL_ALPHA]; 4],
        vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        vec![0, 1, 2, 0, 2, 3],
    )
}

/// The sky's transform: far behind everything, and scaled up.
fn sky_transform() -> Transform {
    Transform::from_xyz(0.0, 0.0, SKY_Z).with_scale(Vec3::splat(SKY_SCALE))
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
    let camera_entity = camera.id();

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
    commands.insert_resource(CameraEntity(camera_entity));

    let mesh = meshes.add(match run.mode {
        Mode::FrozenView => fat_quad(1.0, 1.0),
        Mode::GhostBin => fat_quad(TILE_HALF, 1.0),
        _ => target_quad(1.0),
    });
    commands.insert_resource(TargetMesh(mesh.clone()));

    // The sky's mesh exists from the start even in `--frozen-view`, where the
    // entity is only spawned mid-window: keeping the slab allocation out of the
    // window means the only thing that moves in it is the uniform slot.
    if matches!(run.mode, Mode::FrozenView | Mode::GhostBin | Mode::GhostSorted) {
        let sky_mesh = meshes.add(sky_quad());
        commands.insert_resource(SkyMesh(sky_mesh.clone()));
        // `--ghost-bin` needs the sky on screen from frame 1, so that the first
        // capture is a clean reference and the corner check has something to
        // find. `--frozen-view` spawns it inside its window instead.
        if run.mode == Mode::GhostBin {
            commands.spawn((
                Sky,
                Mesh3d(sky_mesh.clone()),
                MeshMaterial3d(material.clone()),
                sky_transform(),
                NoFrustumCulling,
            ));
            // The tiles: same mesh asset, same material, so they and the victim
            // share one bin. They never move and are never touched again.
            for [x, y] in TILE_POSITIONS {
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_xyz(x, y, 0.0),
                ));
            }
        }
        // `--ghost-sorted` keeps the sky opaque (it stays in `Opaque3d` and is
        // never touched again — the corner reference) and puts everything else
        // in the transparent phase.
        if run.mode == Mode::GhostSorted {
            commands.spawn((
                Sky,
                Mesh3d(sky_mesh),
                MeshMaterial3d(material.clone()),
                sky_transform(),
                NoFrustumCulling,
            ));
        }
    }

    // `--ghost-sorted`'s veil: one mesh, one blended material, three instances.
    // The two live panes are spawned here; the third is the target below.
    let veil = if run.mode == Mode::GhostSorted {
        let veil_mesh = meshes.add(veil_quad());
        let veil_material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            cull_mode: None,
            // The single line that moves this scene from `Opaque3d` (binned)
            // into `Transparent3d` (sorted, retained):
            // `bevy_pbr-0.19.1/src/material.rs:1686-1689`.
            alpha_mode: AlphaMode::Blend,
            ..default()
        });
        commands.insert_resource(VeilAssets {
            mesh: veil_mesh.clone(),
            material: veil_material.clone(),
        });
        for (slot, (x, z)) in [VEIL_LEFT_PANE, VEIL_RIGHT_PANE].into_iter().enumerate() {
            let pane = commands
                .spawn((
                    Mesh3d(veil_mesh.clone()),
                    MeshMaterial3d(veil_material.clone()),
                    Transform::from_xyz(x, 0.0, z),
                ))
                .id();
            if slot == 0 {
                PANE_L_BITS.store(pane.to_bits(), Ordering::SeqCst);
            } else {
                PANE_R_BITS.store(pane.to_bits(), Ordering::SeqCst);
            }
        }
        Some((veil_mesh, veil_material))
    } else {
        None
    };

    // `--ghost-bin`'s and `--ghost-sorted`'s victims sit off to the side;
    // everywhere else the entity under test is the thing you are meant to be
    // looking at.
    let target_transform = match run.mode {
        Mode::GhostBin => Transform::from_xyz(VICTIM_X, 0.0, 0.0),
        // The most negative Z of the three panes, so it sorts first and is the
        // batch representative whose `batch_range` spans all three.
        Mode::GhostSorted => Transform::from_xyz(VICTIM_X, 0.0, VEIL_GHOST_Z),
        _ => Transform::IDENTITY,
    };
    let (target_mesh, target_material) = match veil {
        Some((veil_mesh, veil_material)) => (veil_mesh, veil_material),
        None => (mesh, material),
    };
    let mut target = commands.spawn((
        Target,
        Mesh3d(target_mesh),
        MeshMaterial3d(target_material),
        target_transform,
    ));
    // Bug A needs `NoFrustumCulling` to dodge `calculate_bounds`. Bug B needs
    // the entity to stay a normal, CPU-culled, frustum-culled citizen: it must
    // sit in the view's `VisibleEntities` list so nothing dequeues it from the
    // bin while we lie about its `ViewVisibility`.
    //
    // Bug B' wants it too, for a different reason: re-inserting `Camera` also
    // wipes `computed.clip_from_view`, so the main world's frustum is garbage
    // for the length of the freeze. `NoFrustumCulling` keeps the run about the
    // *deliberate* `Visibility` toggle rather than about a side effect — and it
    // is what a sky quad or a fullscreen backdrop carries anyway.
    if !matches!(run.mode, Mode::Culled | Mode::BinStale | Mode::Rebind) {
        target.insert(NoFrustumCulling);
    }
    // `--ghost-sorted --single`: the control that isolates the stride. With
    // `NoAutomaticBatching` the entity is unbatchable (`should_batch()` false →
    // `get_index_and_compare_data` returns no compare data, `mesh.rs:2894`),
    // so it flushes as a batch of one and the range it leaves behind is `0..1`.
    if run.unbatchable || (run.mode == Mode::GhostSorted && run.single) {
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
    let fresh = match run.mode {
        Mode::FrozenView => fat_quad(1.0, brightness),
        Mode::GhostBin => fat_quad(TILE_HALF, brightness),
        _ => target_quad(brightness),
    };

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
    // `--frozen-view` keeps the scene down to two mesh entities: the uniform
    // free list is LIFO, and a deterministic hand-off of the target's slot to
    // the sky is only deterministic if nothing else is freeing slots.
    //
    // `--ghost-sorted` skips it for a different reason: its evidence is the
    // *contents and order* of one retained sorted phase, and 64 spawns and
    // despawns per frame would make the item list a moving target.
    if matches!(run.mode, Mode::FrozenView | Mode::GhostSorted) {
        return;
    }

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

/// `--frozen-view`: freeze the render-world view, then thaw it. No render-world
/// component is written; both halves go through components an app owns.
///
/// **Freezing** re-inserts the `Camera` component. Any `Camera` value an app
/// builds carries a default `ComputedCameraValues`, so this resets
/// `computed.target_info` to `None` — and `camera_system` does not put it back,
/// because its recompute is gated on window/image events, `Camera::is_added`
/// (false for a re-insert), `Projection` changes and viewport changes
/// (`bevy_render-0.19.1/src/camera.rs:387-392`). From the next extraction on,
/// `extract_cameras` takes the `if let` at `camera.rs:555` with all three
/// `Option`s unmatched and its missing `else` leaves `ExtractedView` and
/// `RenderExtractedVisibleEntities` untouched.
///
/// **Thawing** writes `Projection`, which is what a field-of-view slider does.
/// That trips `camera_projection.is_changed()`, `camera_system` recomputes
/// `target_info`, and extraction resumes on the next frame.
fn freeze_view(
    mut commands: Commands,
    run: Res<Run>,
    frame: Res<FrameNo>,
    camera: Res<CameraEntity>,
    mut projections: Query<&mut Projection>,
) {
    if run.mode != Mode::FrozenView || !run.freeze {
        return;
    }
    if frame.0 == FREEZE_FRAME {
        commands.entity(camera.0).insert(Camera {
            // Exactly the settings the camera already had; the point is the
            // re-insert itself, which an app does to change `order`,
            // `is_active`, `clear_color`, `output_mode`...
            is_active: true,
            order: 0,
            ..default()
        });
        println!(
            "frame {}: re-inserted Camera -> computed.target_info = None (view freezes next extract)",
            frame.0
        );
    }
    if frame.0 == UNFREEZE_FRAME {
        for mut projection in &mut projections {
            // Any write is enough; keep the value identical so nothing else
            // about the run changes.
            projection.set_changed();
        }
        println!(
            "frame {}: touched Projection -> camera_system recomputes target_info (view thaws)",
            frame.0
        );
    }
}

/// `--frozen-view`: the legitimate half of the scenario — the game hides an
/// object and shows it again, through `Visibility` and nothing else.
///
/// `check_visibility` turns that into `ViewVisibility`, extraction frees the
/// entity's `MeshInputUniform` slot on the way out and hands it a different one
/// on the way back. With the view frozen, the bin never hears about either.
fn toggle_target_visibility(
    run: Res<Run>,
    frame: Res<FrameNo>,
    mut targets: Query<&mut Visibility, With<Target>>,
) {
    if run.mode != Mode::FrozenView {
        return;
    }
    let next = match frame.0 {
        FV_HIDE_FRAME => Visibility::Hidden,
        FV_SHOW_FRAME => Visibility::Inherited,
        _ => return,
    };
    for mut visibility in &mut targets {
        *visibility = next;
    }
    println!("frame {}: target Visibility::{next:?}", frame.0);
}

/// Spawns and despawns the sky.
///
/// `--frozen-view` spawns it once, inside the freeze window. `--ghost-bin` has
/// it on screen from the start, then despawns it *before* the window and brings
/// it back *after* it: the uniform free list is LIFO, so the order is what
/// makes the sky pop the victim's slot rather than its own.
///
/// It carries `NoFrustumCulling` because a sky quad does, and because in
/// `--frozen-view` the re-inserted `Camera` leaves the main world's frustum
/// garbage until the thaw.
fn manage_sky(
    mut commands: Commands,
    run: Res<Run>,
    frame: Res<FrameNo>,
    sky_mesh: Option<Res<SkyMesh>>,
    material: Res<SharedMaterial>,
    existing: Query<Entity, With<Sky>>,
) {
    let Some(sky_mesh) = sky_mesh else {
        return;
    };
    let spawn_frame = match run.mode {
        Mode::FrozenView => FV_SKY_FRAME,
        Mode::GhostBin => SKY_RESPAWN_FRAME,
        _ => return,
    };

    if run.mode == Mode::GhostBin && frame.0 == SKY_DESPAWN_FRAME {
        for sky in &existing {
            commands.entity(sky).despawn();
            println!("frame {}: despawned sky {sky}", frame.0);
        }
        return;
    }

    if frame.0 != spawn_frame {
        return;
    }
    let sky = commands
        .spawn((
            Sky,
            Mesh3d(sky_mesh.0.clone()),
            MeshMaterial3d(material.0.clone()),
            sky_transform(),
            NoFrustumCulling,
        ))
        .id();
    SKY_BITS.store(sky.to_bits(), Ordering::SeqCst);
    println!("frame {}: spawned sky {sky}", frame.0);
}

/// `--ghost-bin`: take the view away for a few frames and give it back, without
/// touching anything in the render world.
///
/// The default route sets the camera's `RenderTarget` to a **zero-sized**
/// target. `extract_cameras` then reaches `camera.rs:566-571` and *removes*
/// `ExtractedView` / `RenderVisibleEntities` — exactly the branch a minimized
/// window takes, `Resized(0, 0)` having put a zero size in `target_info`. The
/// phase itself survives, because `extract_core_3d_camera_phases` only drops
/// phases for cameras that went `is_active == false`.
///
/// `--inactive` takes that other route instead, and is a control rather than a
/// second repro: `extract_cameras` removes the same components
/// (`camera.rs:544-549`), but `extract_core_3d_camera_phases` also drops the
/// whole `Opaque3d` phase for the view (`core_3d/mod.rs:507`, `:529`), bins
/// included — so there is nothing left to keep a ghost in.
///
/// Either way `camera_system` has to be told to recompute `target_info`, and a
/// `Projection` write — what a field-of-view slider does — is what does it: a
/// bare `RenderTarget` swap is not one of its triggers
/// (`bevy_render-0.19.1/src/camera.rs:387-392`).
fn blank_view(
    run: Res<Run>,
    frame: Res<FrameNo>,
    mut cameras: Query<(&mut Camera, &mut RenderTarget, &mut Projection)>,
) {
    if !matches!(run.mode, Mode::GhostBin | Mode::GhostSorted) || !run.freeze {
        return;
    }
    let open = frame.0 == WINDOW_OPEN_FRAME;
    let close = frame.0 == WINDOW_CLOSE_FRAME;
    if !open && !close {
        return;
    }
    for (mut camera, mut target, mut projection) in &mut cameras {
        if run.inactive {
            camera.is_active = !open;
        } else if open {
            *target = RenderTarget::None { size: UVec2::ZERO };
        } else {
            *target = RenderTarget::Window(WindowRef::Primary);
        }
        projection.set_changed();
    }
    println!(
        "frame {}: view {} ({})",
        frame.0,
        if open { "removed" } else { "restored" },
        if run.inactive {
            "is_active branch"
        } else {
            "zero-sized target branch"
        },
    );
}

/// `--ghost-bin`: despawn the victim, normally, with `Commands::despawn`.
///
/// Inside the window that is all it takes: extraction frees the victim's
/// uniform slot, but `queue_material_meshes` has no view to iterate, so nothing
/// removes it from its bin and `clear_dirty_specializations` drops the fact
/// that it ever went away.
fn despawn_victim(
    mut commands: Commands,
    run: Res<Run>,
    frame: Res<FrameNo>,
    victims: Query<Entity, With<Target>>,
) {
    if !matches!(run.mode, Mode::GhostBin | Mode::GhostSorted) {
        return;
    }
    let due = if run.late_victim {
        LATE_VICTIM_FRAME
    } else {
        VICTIM_DESPAWN_FRAME
    };
    if frame.0 != due {
        return;
    }
    for victim in &victims {
        commands.entity(victim).despawn();
        println!("frame {}: despawned victim {victim}", frame.0);
    }
}

/// Reports what `extract_cameras` did to each view this frame, and what the
/// visibility diff made of it.
///
/// `Ref<ExtractedCamera>::is_changed()` is the whole proof of the no-`else`
/// branch: `extract_cameras` re-inserts `ExtractedCamera` on every frame it
/// processes a camera, so a frame where it reads false is a frame the camera
/// fell through the `if let`. `added` / `removed` come straight out of
/// `RenderVisibleEntitiesClass`, which is exactly what `iter_to_queue` and
/// `iter_to_dequeue` consult. Passive; runs in every mode.
fn probe_view(views: Query<(Ref<ExtractedCamera>, &RenderVisibleEntities)>) {
    let frame = MAIN_FRAME.load(Ordering::Relaxed);
    let target_bits = TARGET_BITS.load(Ordering::Relaxed);

    for (camera, visible) in &views {
        let rewritten = camera.is_changed();
        if !rewritten {
            FROZEN_FRAMES.fetch_add(1, Ordering::SeqCst);
        }
        let Some(class) = visible.get::<Mesh3d>() else {
            continue;
        };
        let added = class.added_entities.len();
        let removed = class.removed_entities.len();
        let listed = class.entities_cpu_culling.len();
        let target_listed = class
            .entities_cpu_culling
            .iter()
            .any(|(_, main_entity)| main_entity.id().to_bits() == target_bits);
        if !rewritten && added == 0 && removed == 0 {
            MUTE_DIFF_FRAMES.fetch_add(1, Ordering::SeqCst);
        }
        if verbose(frame) {
            eprintln!(
                "VIEW frame={frame} extracted_view_rewritten={rewritten} listed={listed} \
                 added={added} removed={removed} target_listed={target_listed}"
            );
            PROBE_LINES.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// True inside the narrated window, and once every 120 frames outside it.
fn verbose(frame: u32) -> bool {
    (frame >= VERBOSE_FROM.load(Ordering::Relaxed) && frame <= VERBOSE_TO.load(Ordering::Relaxed))
        || frame % 120 == 0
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
                        // longer has any mesh instance for at all. Name whoever
                        // owns the slot it is still pointing at: that is the
                        // live uniform the ghost's draw reads.
                        let missing = PROBE_MISSING.fetch_add(1, Ordering::SeqCst) + 1;
                        if should_log(missing, frame) {
                            let owner = owner_of_slot(&instances, cached.0);
                            eprintln!(
                                "BIN-ORPHAN frame={frame} entity={} cached={} live=<absent> \
                                 cached_slot_owner={}",
                                describe(*main_entity),
                                cached.0,
                                owner
                                    .map(describe)
                                    .unwrap_or_else(|| "<none>".to_string()),
                            );
                        }
                    }
                }
            }
        }
    }

    track_slots(&instances, frame);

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

/// Bug F's probe: reads the retained `Transparent3d` phase and replays what
/// `SortedRenderPhase::render_range` is about to do with it.
///
/// Runs at `RenderSystems::PrepareBindGroups`, i.e. after
/// `batch_and_prepare_sorted_render_phase`
/// (`RenderSystems::PrepareResourcesBatchPhases`), so the `batch_range`s it
/// reads are the ones the render pass will consume. `SortedRenderPhase::items`
/// is `pub` (`bevy_render-0.19.1/src/render_phase/mod.rs:1788`), so there is no
/// multidraw blind spot here — unlike `probe_bins`.
///
/// Three facts are reconstructed per view:
///
/// * **ghosts** — items whose `main_entity` has no `RenderMeshInstances` entry.
///   `DrawMesh` will return `Skip` for them (`mesh.rs:4450-4452`), so they paint
///   nothing; what matters is the `batch_range` they still carry.
/// * **instance slots** — the batcher hands `data_buffer` indices out in item
///   order and only to items it did *not* skip, so a live item's instance slot
///   is simply the number of live items before it.
/// * **the walk** — `render_range` lands on an item, draws it, and advances by
///   `batch_range.len()` (`render_phase/mod.rs:1886-1896`). Instances are marked
///   drawn only when the item landed on is alive. Any live item whose slot is
///   never marked is `SORTED-SWALLOWED`; any live item landed on whose range
///   does not start at its own slot is `SORTED-MISDRAW`.
fn probe_sorted(
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    instances: Res<RenderMeshInstances>,
    mut last_census: Local<u32>,
) {
    let frame = MAIN_FRAME.load(Ordering::Relaxed);
    let mut items_here = 0u32;
    let mut ghosts_here = 0u32;
    let mut swallowed_here = 0u32;
    let mut misdrawn_here = 0u32;

    for phase in phases.values() {
        let items: Vec<&Transparent3d> = phase.items.values().collect();
        if items.is_empty() {
            continue;
        }
        items_here += items.len() as u32;

        // Live / dead, and the instance slot each live item was given.
        let mut slot_of = vec![None; items.len()];
        let mut live_count = 0usize;
        for (i, item) in items.iter().enumerate() {
            if instances
                .render_mesh_queue_data(item.main_entity())
                .is_some()
            {
                slot_of[i] = Some(live_count);
                live_count += 1;
            }
        }

        // Replay the walk.
        let mut drawn = vec![false; live_count];
        let mut landed = vec![false; items.len()];
        let mut index = 0usize;
        while index < items.len() {
            let range = items[index].batch_range.clone();
            if range.is_empty() {
                index += 1;
                continue;
            }
            landed[index] = true;
            // A ghost's draw returns `Skip`, so it marks nothing — that is the
            // whole difference between a stride that is merely long and a
            // stride that loses geometry.
            if slot_of[index].is_some() {
                for slot in range.start..range.end {
                    if let Some(cell) = drawn.get_mut(slot as usize) {
                        *cell = true;
                    }
                }
            }
            index += range.len();
        }

        for (i, item) in items.iter().enumerate() {
            match slot_of[i] {
                None => {
                    ghosts_here += 1;
                    let hits = SORTED_GHOSTS.fetch_add(1, Ordering::SeqCst) + 1;
                    if should_log(hits, frame) {
                        eprintln!(
                            "SORTED-GHOST frame={frame} index={i} entity={} \
                             batch_range={}..{} extra_index={} live=<absent> \
                             stride_over={} items",
                            describe(item.main_entity()),
                            item.batch_range.start,
                            item.batch_range.end,
                            show_extra_index(&item.extra_index),
                            item.batch_range.len(),
                        );
                    }
                }
                Some(slot) => {
                    if !drawn[slot] {
                        swallowed_here += 1;
                        let hits = SORTED_SWALLOWED.fetch_add(1, Ordering::SeqCst) + 1;
                        if should_log(hits, frame) {
                            eprintln!(
                                "SORTED-SWALLOWED frame={frame} index={i} entity={} \
                                 instance_slot={slot} never_drawn=true",
                                describe(item.main_entity()),
                            );
                        }
                    } else if landed[i] && item.batch_range.start as usize != slot {
                        misdrawn_here += 1;
                        let hits = SORTED_MISDRAWN.fetch_add(1, Ordering::SeqCst) + 1;
                        if should_log(hits, frame) {
                            eprintln!(
                                "SORTED-MISDRAW frame={frame} index={i} entity={} \
                                 own_slot={slot} draws_instances={}..{} extra_index={}",
                                describe(item.main_entity()),
                                item.batch_range.start,
                                item.batch_range.end,
                                show_extra_index(&item.extra_index),
                            );
                        }
                    }
                }
            }
        }

        if verbose(frame) {
            let listing: Vec<String> = items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    format!(
                        "[{i}] {} d={:.3} range={}..{} {}",
                        describe(item.main_entity()),
                        item.distance,
                        item.batch_range.start,
                        item.batch_range.end,
                        if slot_of[i].is_some() { "live" } else { "GHOST" },
                    )
                })
                .collect();
            eprintln!(
                "SORTED frame={frame} items={} live={live_count} :: {}",
                items.len(),
                listing.join(" | ")
            );
            PROBE_LINES.fetch_add(1, Ordering::SeqCst);
        }
    }

    if ghosts_here > 0 {
        SORTED_GHOST_FRAMES.fetch_add(1, Ordering::SeqCst);
    }
    if swallowed_here > 0 {
        SORTED_SWALLOWED_FRAMES.fetch_add(1, Ordering::SeqCst);
    }
    SORTED_ITEMS_SEEN.fetch_add(items_here, Ordering::SeqCst);
    max_store(&MAX_SORTED_ITEMS, items_here);

    if frame >= *last_census + 120 {
        *last_census = frame;
        eprintln!(
            "SORTED-PROBE frame={frame} views={} items={items_here} ghosts={ghosts_here} \
             swallowed={swallowed_here} misdrawn={misdrawn_here}",
            phases.len()
        );
    }
}

/// Renders a `PhaseItemExtraIndex` compactly, since the indirect-parameters
/// variant is the one that matters and its `Debug` is three lines long.
fn show_extra_index(extra: &PhaseItemExtraIndex) -> String {
    match extra {
        PhaseItemExtraIndex::None => "none".to_string(),
        PhaseItemExtraIndex::DynamicOffset(offset) => format!("dynamic({offset})"),
        PhaseItemExtraIndex::IndirectParametersIndex {
            range,
            batch_set_index,
        } => format!(
            "indirect({}..{}, batch_set={})",
            range.start,
            range.end,
            batch_set_index
                .map(|index| u32::from(index).to_string())
                .unwrap_or_else(|| "none".to_string()),
        ),
    }
}

/// Follows the live `MeshInputUniform` slot of the target and of the sky.
///
/// This is what the multidraw path leaves readable. Its cached bin indices live
/// in `RenderMultidrawableBatchSet::gpu_buffers`, which is `pub(crate)`, so
/// `BIN-STALE` can only be printed on the batchable path (`--no-indirect`). The
/// slot ledger still names the crime: `QUEUED_SLOT` is the slot the target held
/// the last time anything could have queued it — i.e. before the view froze —
/// and `SLOT-STOLEN` fires on every frame the sky is sitting on that slot while
/// the target has moved elsewhere.
fn track_slots(instances: &RenderMeshInstances, frame: u32) {
    let target = live_slot_of(instances, TARGET_BITS.load(Ordering::Relaxed));
    let sky = live_slot_of(instances, SKY_BITS.load(Ordering::Relaxed));

    if let Some(target) = target {
        let previous = TARGET_SLOT.swap(target, Ordering::SeqCst);
        if previous != target {
            if previous != u32::MAX {
                eprintln!("SLOT-MOVE frame={frame} entity=target {previous} -> {target}");
                PROBE_LINES.fetch_add(1, Ordering::SeqCst);
            }
            // Before the window, every slot change is followed by a re-queue,
            // so the bin's copy tracks it. Once the view is gone, this stops
            // being true and the last value is the one the bin is stuck with.
            if frame < WINDOW_OPEN_AT.load(Ordering::Relaxed) {
                QUEUED_SLOT.store(target, Ordering::SeqCst);
            }
        }
    }
    if let Some(sky) = sky {
        let previous = SKY_SLOT.swap(sky, Ordering::SeqCst);
        if previous != sky && previous == u32::MAX {
            eprintln!("SLOT-TAKEN frame={frame} entity=sky slot={sky}");
            PROBE_LINES.fetch_add(1, Ordering::SeqCst);
        }
    }

    let queued = QUEUED_SLOT.load(Ordering::SeqCst);
    if queued != u32::MAX && sky == Some(queued) && target != Some(queued) {
        let hits = SLOT_STOLEN_FRAMES.fetch_add(1, Ordering::SeqCst) + 1;
        if should_log(hits, frame) {
            eprintln!(
                "SLOT-STOLEN frame={frame} bin_still_points_at={queued} owner_now=sky \
                 target_live={} ({})",
                target
                    .map(|slot| slot.to_string())
                    .unwrap_or_else(|| "<absent>".to_string()),
                if hits == 1 { "first" } else { "sampled" },
            );
        }
    }
}

/// The live uniform slot of the entity whose `Entity::to_bits` is `bits`.
fn live_slot_of(instances: &RenderMeshInstances, bits: u64) -> Option<u32> {
    if bits == u64::MAX {
        return None;
    }
    let RenderMeshInstances::GpuBuilding(gpu) = instances else {
        return None;
    };
    gpu.keys()
        .copied()
        .find(|entity| entity.id().to_bits() == bits)
        .and_then(|entity| instances.render_mesh_queue_data(entity))
        .map(|data| data.current_uniform_index.0)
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

/// Renders a slot number, or `none` for the never-set sentinel.
fn show_slot(slot: u32) -> String {
    if slot == u32::MAX {
        "none".to_string()
    } else {
        slot.to_string()
    }
}

fn max_store(cell: &AtomicU32, value: u32) {
    let _ = cell.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
        (value > cur).then_some(value)
    });
}

/// Names an entity as `target` / `decoy` / `sky` / raw id, so a `BIN-STALE` line
/// reads as an accusation rather than as a pair of numbers.
fn describe(entity: MainEntity) -> String {
    let bits = entity.id().to_bits();
    if bits == TARGET_BITS.load(Ordering::Relaxed) {
        format!("{}=target", entity.id())
    } else if bits == DECOY_BITS.load(Ordering::Relaxed) {
        format!("{}=decoy", entity.id())
    } else if bits == SKY_BITS.load(Ordering::Relaxed) {
        format!("{}=sky", entity.id())
    } else if bits == PANE_L_BITS.load(Ordering::Relaxed) {
        format!("{}=pane_left", entity.id())
    } else if bits == PANE_R_BITS.load(Ordering::Relaxed) {
        format!("{}=pane_right", entity.id())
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
        .observe(verdict(f, run.mode))
        .observe(save_to_disk(path));
}

/// Counts the target's green in the middle of the screen, magenta anywhere, and
/// — for `--frozen-view` — the sky's gradient in the middle of the screen.
///
/// Three failure shapes count as corruption: borrowed churn geometry (magenta
/// everywhere, bug A); a target that has simply stopped appearing because it is
/// being drawn from someone else's uniform (no green in the middle, bug B); and
/// a target that has *become the sky* (the gradient in the middle, bug B').
///
/// The scene modes ignore the magenta count — they have no churn geometry.
/// `--frozen-view` reads its verdict off the green alone; `--ghost-bin` also
/// requires the four screen corners to still be sky, because the corruption has
/// two shapes there and only one of them empties the middle (see the module
/// docs on the mesh election).
fn verdict(frame: u32, mode: Mode) -> impl FnMut(On<ScreenshotCaptured>) {
    let scene_mode = matches!(mode, Mode::FrozenView | Mode::GhostBin | Mode::GhostSorted);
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

        // The four corners, 8% x 8% each: in a clean scene mode capture they see
        // nothing but the sky.
        let (cx, cy) = ((w * 8) / 100, (h * 8) / 100);

        let mut center_total = 0u32;
        let mut center_green = 0u32;
        let mut center_veil = 0u32;
        let mut center_sky = 0u32;
        let mut corner_total = 0u32;
        let mut corner_sky = 0u32;
        let mut magenta = 0u32;
        for y in 0..h {
            for x in 0..w {
                let Ok(c) = img.get_color_at(x, y) else {
                    continue;
                };
                let c = c.to_srgba();
                let is_green = c.green > 0.45 && c.red < 0.30 && c.blue < 0.30;
                // `--ghost-sorted` reads its verdict off *translucent* green
                // over the sky's gradient, which keeps some red and blue: a
                // green-dominance test rather than an absolute one. The sky
                // alone (green ~0.25 against blue ~0.74) never passes it.
                let is_veil =
                    c.green > 0.45 && c.green > c.red + 0.25 && c.green > c.blue + 0.25;
                let is_magenta = c.red > 0.45 && c.blue > 0.45 && c.green < 0.35;
                // The scene modes clear to black, so anything lit that isn't
                // green is the sky's gradient.
                let opaque_green = if mode == Mode::GhostSorted {
                    is_veil
                } else {
                    is_green
                };
                let is_sky = !opaque_green && c.red + c.green + c.blue > 0.35;
                if is_magenta {
                    magenta += 1;
                }
                if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                    center_total += 1;
                    if is_green {
                        center_green += 1;
                    }
                    if is_veil {
                        center_veil += 1;
                    }
                    if is_sky {
                        center_sky += 1;
                    }
                }
                if (x < cx || x >= w - cx) && (y < cy || y >= h - cy) {
                    corner_total += 1;
                    if is_sky {
                        corner_sky += 1;
                    }
                }
            }
        }

        let pct = 100.0 * center_green as f32 / center_total.max(1) as f32;
        let veil_pct = 100.0 * center_veil as f32 / center_total.max(1) as f32;
        let sky_pct = 100.0 * center_sky as f32 / center_total.max(1) as f32;
        let corner_pct = 100.0 * corner_sky as f32 / corner_total.max(1) as f32;
        let ok = if mode == Mode::GhostSorted {
            // Each live pane covers half of the central box, so losing either
            // one takes the share below the threshold; the corners prove the
            // opaque half of the scene is untouched.
            veil_pct >= 90.0 && corner_pct >= 90.0
        } else {
            pct >= 90.0
                && (scene_mode || magenta == 0)
                && (mode != Mode::GhostBin || corner_pct >= 90.0)
        };
        if ok {
            GOOD_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            BAD_COUNT.fetch_add(1, Ordering::SeqCst);
            let _ = FIRST_BAD.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
                (frame < cur).then_some(frame)
            });
        }
        if mode == Mode::GhostSorted {
            println!(
                "frame {frame}: center_veil={veil_pct:.1}% center_sky={sky_pct:.1}% \
                 corner_sky={corner_pct:.1}% -> {}",
                if ok { "OK" } else { "CORRUPTED" }
            );
        } else if scene_mode {
            println!(
                "frame {frame}: center_green={pct:.1}% center_sky={sky_pct:.1}% \
                 corner_sky={corner_pct:.1}% -> {}",
                if ok { "OK" } else { "CORRUPTED" }
            );
        } else {
            println!(
                "frame {frame}: center_green={pct:.1}% magenta_px={magenta} -> {}",
                if ok { "OK" } else { "CORRUPTED" }
            );
        }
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
    println!(
        "SORTED-SUMMARY: sorted_ghosts={} sorted_ghost_frames={} sorted_swallowed={} \
         sorted_swallowed_frames={} sorted_misdrawn={} sorted_items_checked={} \
         max_sorted_items={}",
        SORTED_GHOSTS.load(Ordering::SeqCst),
        SORTED_GHOST_FRAMES.load(Ordering::SeqCst),
        SORTED_SWALLOWED.load(Ordering::SeqCst),
        SORTED_SWALLOWED_FRAMES.load(Ordering::SeqCst),
        SORTED_MISDRAWN.load(Ordering::SeqCst),
        SORTED_ITEMS_SEEN.load(Ordering::SeqCst),
        MAX_SORTED_ITEMS.load(Ordering::SeqCst),
    );
    println!(
        "VIEW-SUMMARY: frozen_frames={} mute_diff_frames={} slot_stolen_frames={} \
         bin_queued_slot={} target_slot={} sky_slot={}",
        FROZEN_FRAMES.load(Ordering::SeqCst),
        MUTE_DIFF_FRAMES.load(Ordering::SeqCst),
        SLOT_STOLEN_FRAMES.load(Ordering::SeqCst),
        show_slot(QUEUED_SLOT.load(Ordering::SeqCst)),
        show_slot(TARGET_SLOT.load(Ordering::SeqCst)),
        show_slot(SKY_SLOT.load(Ordering::SeqCst)),
    );
    exit.write(AppExit::Success);
}
