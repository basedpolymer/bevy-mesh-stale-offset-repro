# Bugs B & C — retained render-phase bins are never validated against `RenderMeshInstances`

A despawn during a view-less frame (e.g. a **minimized window**) leaves a
permanent ghost entry that draws through a stranger's uniform — or kills its
whole batch set's draw (Bug C, `--ghost-bin`). The same missing validation
lets a one-frame `ViewVisibility`/`VisibleEntities` desync freeze a stale
`InputUniformIndex` into a bin forever (Bug B, `--bin-stale`). Suggested
severity: **high** — permanent, invisible-cause corruption, natural trigger.

## Bevy version and features

0.19.1 (wgpu 29.0.4), default features. All mechanisms re-verified on
`main` at `b9182578165b6a7d9a2bcf62c727d616c7ccc96a` (2026-08-18) — the
relevant code is unchanged (permalinks below).

## Relevant system information

Windows 11 Pro (26200), Ryzen 5 2600, reproduced on Vulkan and DX12:

```text
AdapterInfo { name: "NVIDIA GeForce RTX 2060", vendor: 4318, device: 7944,
  device_type: DiscreteGpu, device_pci_bus_id: "0000:08:00.0", driver: "NVIDIA",
  driver_info: "610.88", backend: Vulkan, subgroup_min_size: 32,
  subgroup_max_size: 32, transient_saves_memory: false }
```

## What you did

Despawned a `Mesh3d` entity during a frame in which the camera had no
extracted view — which is what every frame looks like while the window is
**minimized** (`Resized(0,0)` puts a zero size in `computed.target_info`,
and `extract_cameras` then removes `ExtractedCamera` / `ExtractedView` /
`RenderVisibleEntities`, 0.19.1 `bevy_render/src/camera.rs:566-572`; same
on `main`, now via the `ExtractedCameraComponents` alias:
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L570>).

Deterministic reproduction, in this repo: `cargo run -- --ghost-bin`
(~11 s, self-verifying: per-capture verdict lines, screenshots, and a
passive probe that reads the bins; exits by itself). It reaches the
zero-sized-target branch without actually minimizing (so it can run under a
screenshot harness) by pointing the camera at a zero-sized target for a few
frames — same code path. Scene: a 9-tile grid plus a "sky" quad; the victim
tile is despawned inside the view-less window; the sky is despawned before
and respawned after, so it inherits the victim's uniform slot from the LIFO
free list.

## What went wrong

The dead entity's bin entry is never removed, and once its uniform slot is
recycled the ghost either draws through the new tenant's live uniform or
silently kills its whole batch set's draw. Expected: a despawned entity
stops rendering, whatever the window state was on the frame it died.

The hole, step by step (0.19.1 references, all still true on `main`):

1. `BinnedRenderPhase` entries are retained across frames. The only code
   that removes an entry is the dequeue in `queue_material_meshes`, whose
   per-view query requires the view to exist this frame
   (`&ExtractedView, &RenderVisibleEntities` —
   `bevy_pbr/src/material.rs:1127`; `main`:
   <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_pbr/src/material.rs#L1209>,
   the `dirty_specializations.iter_to_dequeue(...)` call sits inside
   `for (view, visible_entities) in &views`).
2. Mesh extraction keeps running during view-less frames: the despawned
   entity's `RenderMeshInstances` entry goes away and its
   `MeshInputUniform` slot returns to the LIFO free list
   (`bevy_pbr/src/render/mesh.rs:2068-2078` →
   `batching/gpu_preprocessing.rs:345-347`).
3. The removal record is wiped the next frame (`clear_dirty_specializations`,
   0.19.1 `camera.rs:1038-1042`; `main` `camera.rs:1039`), and no sweep of
   bins against `RenderMeshInstances` exists — `prepare_for_new_frame`
   clears only `batch_sets` (0.19.1 `render_phase/mod.rs:1309-1315`;
   byte-identical on `main`:
   <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_phase/mod.rs#L1420>).
   The entry is a permanent ghost.
4. When the view comes back, `RenderVisibleEntities` returns default-empty
   (`#[require]`, `camera.rs:454`), so the diff reports every *live* entity
   as `added` and they all heal — the dead one is in no list.

Two consequences, both reproduced:

- **Wrong-uniform draw.** The batcher builds `PreprocessWorkItem` from the
  bin's cached `InputUniformIndex`, never from the live
  `RenderMeshInstances` (`gpu_preprocessing.rs:1942/:1959/:1998/:2017`).
  Once a later spawn pops the dead entity's slot off the free list, the
  ghost draws through the new tenant's live uniform — on the multidraw
  path (the default on capable hardware) that is transform *and* vertex
  range.
- **Batch-set kill.** The batch's representative entity is the first entry
  in the bin (`render_phase/mod.rs:491-499`, `gpu_preprocessing.rs:2193`).
  If that is the ghost, `DrawMesh` cannot resolve its mesh and returns
  `Skip` (`mesh.rs:4450-4452`) — one dead entity kills the whole batch
  set's draw. In the repro the entire screen goes black.

### Bug C results (2026-08-18, Vulkan)

Despawn window ≈ frames 156-166, captures every 60 frames, so captures
60/120 are clean and 180-600 corrupted. Full record:
[`validation-2026-08-18.md`](validation-2026-08-18.md); raw log:
[`../evidence/logs/ghost-bin-noindirect.log`](../evidence/logs/ghost-bin-noindirect.log).

| mode | result |
| --- | --- |
| `--ghost-bin` | **CORRUPTED** — `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180`; screen fully black (`center_green=0.0% center_sky=0.0% corner_sky=0.0%`) |
| `--ghost-bin --no-indirect` | **CORRUPTED** — the 9 tiles vanish, sky survives; probe: `BIN-ORPHAN … cached=10 live=<absent> cached_slot_owner=646v41=sky`, `PROBE-SUMMARY: … bin_orphans=458 bin_entries_checked=6788` |
| `--ghost-bin --no-freeze` (view never leaves) | clean — the normal dequeue works |
| `--ghost-bin --late-victim` (despawn one frame after the window) | clean (probe looking: 0 orphans) |
| `--ghost-bin --inactive` (`is_active = false` instead) | clean — that branch removes the same components, but `extract_core_3d_camera_phases` also drops the whole phase, so there is nothing for a ghost to live in; only the zero-size branch is dangerous |

One log line pair says it all: the sky's despawn with a view present
reports `removed=1` (frame 157); the victim's despawn inside the window
reports `removed=0` (frame 161) — the removal never reaches the render
world's queue bookkeeping.

| intended scene (control) | `--ghost-bin`, capture 180 | `--ghost-bin --no-indirect`, capture 180 |
| --- | --- | --- |
| ![nine green tiles over a sky gradient](../evidence/ghost-bin-nofreeze/frame_0180.png) | ![pure black frame](../evidence/ghost-bin/frame_0180.png) | ![sky gradient intact, all nine tiles gone](../evidence/ghost-bin-noindirect/frame_0180.png) |

Left: what every control renders. Middle: one dead entity as the batch
set's representative kills the whole draw. Right: the same ghost on the
probe-readable path — tiles gone, sky (the ghost's new slot tenant) intact.

### Bug B — the living side of the same missing validation

`cargo run -- --bin-stale` desyncs `ViewVisibility` (slot freed at
extraction) from `VisibleEntities` (nothing dequeues the bin) for one frame
(frames 121-122) — the bin then keeps a stale `InputUniformIndex` forever:
`BIN-STALE frame=123 entity=373v0=target cached=0 live=1
cached_slot_owner=579v30=decoy`, 496 consecutive frames
([`../evidence/logs/bin-stale-noindirect.log`](../evidence/logs/bin-stale-noindirect.log)).
The green quad vanishes for the rest of the run — it is drawn through the
decoy's uniform, whose geometry sits off-screen
(![quad gone](../evidence/bin-stale/frame_0180.png)).

Controls: `--unbatchable` clean (that path re-reads the live index,
`gpu_preprocessing.rs:1884`; its capture 60 shows an empty warm-up frame on
a cold pipeline cache — the meaningful captures are 120-600, all clean,
probe `bin_stale_hits=0`); `--mutate-target` clean (per-frame `Modified`
re-queues the bin). The forcing here is artificial (app code writes
`ViewVisibility` after `CheckVisibility`), but it isolates the invariant
violation shared with Bug C: **bins cache an index into a recycling free
list and nothing ever revalidates it**. `--ghost-bin` needs no artificial
writes at all.

## Additional information

**Production sighting** (how we found it): in our game, after a window
minimize coinciding with a particle-burst despawn, a freed uniform slot was
later recycled by a rebuilt sky quad — from then on, giant flat triangles
in the sky's colors were drawn across the board, permanently: the
corruption survived leaving the level, the main menu and re-entering (the
bins belong to a permanent camera's `RetainedViewEntity`); only restarting
healed it. The cause is invisible from app code — the dead entity no
longer exists anywhere the app can see.

![real in-game capture: giant flat triangles in the sky's colors drawn across the game board](../evidence/production/hexzen_giant_triangles_2026-08.png)

**Why we think this deserves priority**: any windowed app can be minimized;
despawning meshes every frame is ordinary (particles, VFX); the failure is
permanent, unbounded in time, and undiagnosable from the app side; on the
default multidraw path one ghost can black out a whole batch set.

**Observability trap** for anyone re-running: on the non-indirect path only
the transform flows through the stale index (`DrawMesh` re-reads the vertex
range CPU-side, `mesh.rs:4456-4486`), so a purely visual test can miss the
bug; the probe reads the bins directly. On the default multidraw path the
cached indices are `pub(crate)` — pass `--no-indirect` for probe
visibility.

**The sorted twin**: the same window and the same missing dequeue produce a
permanent item in the retained `Transparent3d` phase, where the consequence
is different in kind — the ghost keeps the `batch_range` of the batch it used
to lead and `render_range`'s stride skips the live items behind it. Separate
report and separate repro:
[`bug-f-sorted-phase-ghost.md`](bug-f-sorted-phase-ghost.md)
(`cargo run -- --ghost-sorted`). Fix direction (a) below covers both.

**Workaround we ship**: an `ExtractSchedule` system reading
`Extract<RemovedComponents<Mesh3d>>` and calling
`BinnedRenderPhase::remove(main_entity)` on every retained binned phase of
every view — the dequeue `queue_material_meshes` would have done if the
view had been there. `remove` goes through `cached_entity_bin_keys`, so it
covers multidraw bins, and is an idempotent no-op when the normal path
already ran. Cost ~0 outside despawn frames.

**Fix directions**, from least to most invasive:
(a) upstream the insurance dequeue above (process removals independently of
views, 2D included);
(b) validate the cached `InputUniformIndex` against
`RenderMeshInstances::render_mesh_queue_data(..)` at batch time, refresh or
drop on mismatch — catches ghost *and* stale entries;
(c) stabilize uniform indices per entity, the approach
[#24381](https://github.com/bevyengine/bevy/pull/24381) took for
`VisibilityRange` indices (same "recycled index, stale reference" class);
(d) a periodic sweep of bins against `RenderMeshInstances` (bounds the
damage window instead of closing it).

**Related**: [#25163](https://github.com/bevyengine/bevy/issues/25163) /
[#25253](https://github.com/bevyengine/bevy/pull/25253) — the 2D form of
"retained phase items never dequeued after a despawn" (different root
cause: an early `return` in `queue_material2d_meshes`), fixed on `main`
2026-08-11; its author noted the 3D `queue_material_meshes` doesn't have
that early return — this report is the 3D path losing the dequeue for a
different reason (no view at all).
[#25365](https://github.com/bevyengine/bevy/issues/25365) — UI sibling
(stale rendered content after despawn), open.
[#17772](https://github.com/bevyengine/bevy/pull/17772) — origin of the bin
index cache. [#24381](https://github.com/bevyengine/bevy/pull/24381) —
accepted fix pattern for this bug class.
[#25276](https://github.com/bevyengine/bevy/issues/25276) — closest
existing report to a natural trigger of the Bug B desync; see
[`notes-issue-25276.md`](notes-issue-25276.md).
