# Bug F — a ghost item in a retained *sorted* phase swallows its live neighbours

A translucent mesh despawned during a view-less frame (e.g. a **minimized
window**) leaves a permanent item in `Transparent3d` — and because sorted
phases are walked by *stride*, that dead item's stale `batch_range` makes
the render pass skip the live items behind it. They are never drawn at all.
Suggested severity: **high** — same natural trigger and same permanence as
[bug C](bugs-b-c-retained-bin-entries.md), with a wider blast radius per
ghost.

This is bug C's twin for sorted phases. The window, the missing dequeue and
the "nothing ever validates a retained phase against `RenderMeshInstances`"
invariant are shared; what is specific here is what a sorted phase does with
the dead item afterwards.

## Bevy version and features

0.19.1 (wgpu 29.0.4), default features. Every mechanism below re-verified on
`main` at `edfb9ac73fd3d28bb501f26cf80325191db1fb19` (2026-08-23) — the
relevant code is unchanged (permalinks in §Upstream state).

## Relevant system information

Windows 11 Pro (26200), Ryzen 5 2600, reproduced on Vulkan:

```text
AdapterInfo { name: "NVIDIA GeForce RTX 2060", vendor: 4318, device: 7944,
  device_type: DiscreteGpu, device_pci_bus_id: "0000:08:00.0", driver: "NVIDIA",
  driver_info: "610.88", backend: Vulkan, subgroup_min_size: 32,
  subgroup_max_size: 32, transient_saves_memory: false }
```

## What you did

Despawned a `Mesh3d` entity with an `AlphaMode::Blend` material during a
frame in which the camera had no extracted view — what every frame looks
like while the window is **minimized** (`Resized(0,0)` puts a zero size in
`computed.target_info`, and `extract_cameras` then removes `ExtractedCamera`
/ `ExtractedView` / `RenderVisibleEntities`, 0.19.1
`bevy_render/src/camera.rs:567-572`).

Deterministic reproduction, in this repo: `cargo run -- --ghost-sorted`
(~11 s, self-verifying, exits by itself). It reaches the zero-sized-target
branch without actually minimizing — by pointing the camera at a zero-sized
`RenderTarget::None` for three frames, the same code path.

## What went wrong

Expected: a despawned entity stops rendering, and its neighbours are
unaffected. Actual: the dead entity's phase item survives forever, and every
frame after that the render pass jumps over the live translucent items that
follow it in the sorted order — they draw nothing.

### Step 1 — sorted phases are retained too, and their only dequeue is view-gated

`SortedRenderPhase` gained retention in 0.19: items go in through
`add_retained` (`bevy_render/src/render_phase/mod.rs:1813`) and stay in
`items: IndexMap<(Entity, MainEntity), I, EntityHash>` (`:1788`, `pub`)
until something removes them.
`ViewSortedRenderPhases::prepare_for_new_frame` (`:1587-1601`) drains only
`transient_items`, and `queue_material_meshes` uses `add_retained` for both
`Transmissive3d` and `Transparent3d` (`bevy_pbr/src/material.rs:1226` and
`:1326`).

The only code that removes an item is the same dequeue as bug C:

```rust
for &main_entity in dirty_specializations
    .iter_to_dequeue(view.retained_view_entity, render_visible_mesh_entities)
{
    opaque_phase.remove(main_entity);
    alpha_mask_phase.remove(main_entity);
    transmissive_phase.remove(Entity::PLACEHOLDER, main_entity);
    transparent_phase.remove(Entity::PLACEHOLDER, main_entity);   // material.rs:1164
}
```

That loop lives inside `for (view, visible_entities) in &views` with
`views: Query<(&ExtractedView, &RenderVisibleEntities)>`
(`bevy_pbr/src/material.rs:1127`). No view this frame, no iteration, no
removal — and `clear_dirty_specializations` wipes the record the next frame
(`bevy_render/src/camera.rs:1038-1042`), so it never comes back.

`extract_core_3d_camera_phases` does not save you either: it calls
`transparent_3d_phases.prepare_for_new_frame(retained_view_entity)`
(`bevy_core_pipeline/src/core_3d/mod.rs:525`) for every **active** camera
and only `retain`s phases for cameras it saw (`:531`). The zero-sized-target
camera is still active, so it is still iterated and its phase survives
intact. (`Camera::is_active = false` is the *other* branch, `camera.rs:546-551`;
it is not a way in, because `core_3d/mod.rs:507` skips the camera entirely
and the whole phase is then dropped by the `retain` — exactly as
`--ghost-bin --inactive` shows for bins.)

So far this is bug C, phrased for a different container.

### Step 2 — the batcher skips the ghost without resetting its `batch_range`

`batch_and_prepare_sorted_render_phase` walks `0..phase.items.len()` and asks
`GFBD::get_index_and_compare_data` for each item's input index. For a dead
entity that is `None` (`bevy_pbr/src/render/mesh.rs:2887` —
`let mesh_instance = mesh_instances.get(&main_entity)?;`), and the batcher
takes this branch:

```rust
let Some((current_input_index, current_meta)) = current_batch_input_index else {
    // Break a batch if we need to.
    if let Some(batch_set) = batch_set.take() {
        batch_set.flush(
            data_buffer.len() as u32,
            phase,
            &mut phase_indirect_parameters_buffers.buffers,
        );
    }

    continue;                       // gpu_preprocessing.rs:1636
};
```

(`bevy_render/src/batching/gpu_preprocessing.rs:1626-1637`.) The `continue`
leaves the item's `batch_range` and `extra_index` exactly as they were —
i.e. as `SortedRenderBatchSet::flush` wrote them on the last frame the entity
was alive (`:1496-1507`, `*batch_range = self.instance_start_index..instance_end_index`).
`flush` only ever writes the item at `phase_item_start_index`, i.e. the
batch's **first** item, so a ghost that used to lead an N-instance batch is
still carrying a range N long.

### Step 3 — `render_range` advances by that range, and it is a stride

```rust
let mut index = 0;
while index < items.len() {
    let item = &items[index];
    let batch_range = item.batch_range();
    if batch_range.is_empty() {
        index += 1;
    } else {
        let draw_function = draw_functions.get_mut(item.draw_function()).unwrap();
        draw_function.draw(world, render_pass, view, item)?;
        index += batch_range.len();          // render_phase/mod.rs:1895
    }
}
```

(`bevy_render/src/render_phase/mod.rs:1886-1896`.) The design assumes
`batch_range.len()` equals the number of *items* the draw covers: land on a
representative, draw its whole batch in one call, skip its members. A ghost
breaks both halves of that at once:

* its own draw is harmless — `DrawMesh` cannot resolve
  `mesh_instances.mesh_asset_id(item.main_entity())` and returns
  `RenderCommandResult::Skip` (`bevy_pbr/src/render/mesh.rs:4450-4452`), so
  nothing is painted;
* its **stride** is not harmless — `index += N` jumps over the `N-1` items
  that follow it in the sorted order, which are now live entities the
  batcher has just re-batched under a new representative. Nothing lands on
  them. They are never drawn.

A ghost with `batch_range.len() == 1` is therefore inert: it advances the
cursor by one and the walk resumes exactly where it should. **The damage is
proportional to the size of the batch the dead entity used to lead** — which
is why an instanced burst (particles, VFX quads, a stack of overlay veils
sharing one mesh and one material) is the worst case and a lone mesh is a
non-event. `--ghost-sorted --single` is that control.

### The second-order consequence (source-level, *not* forced by this repro)

The walk resumes at `ghost_index + N`. That is the next batch representative
only as long as the phase still holds the same items in the same grouping. If
anything has changed the item count between the last good frame and now — an
entity properly dequeued while the view was present, a new translucent entity
sorted into the middle — the cursor lands on a batch **member** instead, and a
member's `batch_range` / `extra_index` are whatever it was last given
(`0..1` / `PhaseItemExtraIndex::None` from `add_retained`,
`material.rs:1345-1346`, or a stale representative's values from an earlier
frame). Two things follow:

* the member's own mesh is drawn for an instance range that belongs to other
  items — foreign transforms, right geometry, wrong places;
* on the default multidraw path a retained
  `PhaseItemExtraIndex::IndirectParametersIndex { range, .. }` names slots in
  a buffer that `clear_indirect_parameters_buffers`
  (`gpu_preprocessing.rs:2642-2646`, scheduled in `RenderSystems::PrepareViews`,
  `:82`) empties every frame and that `allocate` (`:1691-1692`, `:1717-1718`)
  then hands out again from zero. `multi_draw_indexed_indirect` reads that
  slot (`mesh.rs:4488-4546`) and draws **another batch's** instance counts
  and index ranges through this item's vertex and index buffers.

This is the shape we saw in the game (contours of unrelated objects drawn
where a veil should have been). The repro in this repo does **not** force it —
its phase keeps a constant item count, so the cursor lands cleanly on the next
representative and the only damage is the swallowing. The repro's probe
watches for it anyway and reports `SORTED-MISDRAW`; that counter stays at 0
here, and we say so rather than dress it up.

## The reproduction

`cargo run -- --ghost-sorted`. Scene, deliberately minimal:

* an **opaque** sky quad (`AlphaMode::Opaque`), which stays in `Opaque3d` and
  is never touched — it is the "everything else is fine" reference the corner
  check reads;
* a **veil**: three instances of one mesh asset with one `AlphaMode::Blend`
  material, so `MeshBatchSetCompareData` (`mesh.rs:2794-2801`) *and* the
  `BatchCompareData` (`AssetId<Mesh>`, `mesh.rs:2813`) match on all three.
  That reaches `SortedPhaseItemBatchability::BatchOk`
  (`gpu_preprocessing.rs:1658-1660`) before the `no_indirect_drawing` test on
  the line after it, so the three are one batch on the multidraw path and on
  `--no-indirect` alike. The runs quoted below took the multidraw path.

The three panes sit at world Z `-1.0`, `-0.9`, `-0.85`. Back-to-front is an
**ascending** sort on view-space Z (`core_3d/mod.rs:426-433`,
`render_phase/rangefinder.rs:18-24`), and view-space Z grows towards the camera, so the
`-1.0` pane sorts **first** and is the batch representative. That pane is the
victim; it is parked off-screen at `x = -8.0` with `NoFrustumCulling`, so it is
queued but never paints a pixel — anything the run shows on screen comes from
its effect on the other two, which tile the middle of the frame and must
survive.

Timeline (shared with `--ghost-bin`, frames chosen so no capture lands inside
the window):

| frame | event |
| --- | --- |
| 160 | camera's `RenderTarget` becomes zero-sized → `ExtractedView` removed |
| 161 | victim despawned with a plain `Commands::despawn` |
| 163 | target restored → the living half is re-queued from an empty `RenderVisibleEntities` |

### The probe

`probe_sorted` runs in the render app at `RenderSystems::PrepareBindGroups`,
i.e. after `batch_and_prepare_sorted_render_phase`
(`RenderSystems::PrepareResourcesBatchPhases`), so the `batch_range`s it reads
are the ones the render pass is about to consume. `SortedRenderPhase::items`
is `pub`, so — unlike the binned probe — this one has **no multidraw blind
spot**; `--no-indirect` is not needed to see the mechanism.

Per view it reconstructs three facts and prints them:

* `SORTED-GHOST` — an item whose `main_entity` has no `RenderMeshInstances`
  entry, with the `batch_range` and `extra_index` it is still carrying;
* `SORTED-SWALLOWED` — a *live* item whose instance the replayed
  `render_range` walk never draws. The replay marks instance slots only for
  items that are alive, since a ghost's draw returns `Skip`;
* `SORTED-MISDRAW` — a live item landed on with a `batch_range` that does not
  start at its own instance slot (the second-order consequence above).

## Results

Run 2026-08-23, Windows 11 / RTX 2060 / Vulkan, debug build, default
(multidraw) path. Every line below is verbatim from
[`../evidence/logs/ghost-sorted*.log`](../evidence/logs/).

| mode | result |
| --- | --- |
| `--ghost-sorted` | **CORRUPTED** — `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180`; the veil is gone from every capture from 180 on, the opaque sky is untouched |
| `--ghost-sorted --no-freeze` (view never leaves) | clean — `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none`, `sorted_ghosts=0` |
| `--ghost-sorted --single` (length-1 ghost) | clean — `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` **with the ghost still there**: `sorted_ghosts=458` |

### The bug run, frame by frame

The three panes batch as one, and the representative is the one about to die:

```
SORTED frame=159 items=3 live=3 :: [0] 376v0=target d=-6.000 range=0..3 live | [1] 374v0=pane_left d=-5.900 range=0..1 live | [2] 375v0=pane_right d=-5.850 range=0..1 live
frame 160: view removed (zero-sized target branch)
frame 161: despawned victim 376v0
SORTED-GHOST frame=162 index=0 entity=376v0=target batch_range=0..3 extra_index=indirect(0..1, batch_set=none) live=<absent> stride_over=3 items
SORTED-SWALLOWED frame=162 index=1 entity=374v0=pane_left instance_slot=0 never_drawn=true
SORTED-SWALLOWED frame=162 index=2 entity=375v0=pane_right instance_slot=1 never_drawn=true
frame 163: view restored (zero-sized target branch)
SORTED frame=164 items=3 live=2 :: [0] 376v0=target d=-6.000 range=0..3 GHOST | [1] 374v0=pane_left d=-5.900 range=0..2 live | [2] 375v0=pane_right d=-5.850 range=0..1 live
```

Read the last line against the first. The dead entity is still item 0 and
still says `range=0..3` — the batcher `continue`d over it and left the range
alone. The living pair has been re-batched correctly underneath: `pane_left`
is now the representative, and `flush` gave it `range=0..2`, exactly the two
instances that exist (`pane_right` keeps the `0..1` `add_retained` gave it,
as any batch member does). And none of it is ever drawn, because
`render_range` lands on item 0, gets `Skip` from `DrawMesh`, and adds 3 to a
cursor in a 3-item list.

Everything after that is steady state, to the last frame of the run:

```
SORTED-PROBE frame=240 views=1 items=3 ghosts=1 swallowed=2 misdrawn=0
SORTED-PROBE frame=600 views=1 items=3 ghosts=1 swallowed=2 misdrawn=0
SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180
SORTED-SUMMARY: sorted_ghosts=458 sorted_ghost_frames=458 sorted_swallowed=916 sorted_swallowed_frames=458 sorted_misdrawn=0 sorted_items_checked=1854 max_sorted_items=3
```

458 consecutive frames, two live items lost on every one of them, from frame
162 to the end. The pixel verdict says the same thing in the other language:

```
frame 120: center_veil=100.0% center_sky=0.0% corner_sky=100.0% -> OK
frame 180: center_veil=0.0% center_sky=100.0% corner_sky=100.0% -> CORRUPTED
frame 600: center_veil=0.0% center_sky=100.0% corner_sky=100.0% -> CORRUPTED
```

`corner_sky=100.0%` throughout: the opaque half of the scene never flinched,
which is what makes this a *sorted phase* failure and not a general one.

| intended scene (control) | `--ghost-sorted`, capture 180 |
| --- | --- |
| ![two translucent green panes over a purple-to-mauve sky gradient](../evidence/ghost-sorted/frame_0120.png) | ![the same sky gradient alone, both panes gone](../evidence/ghost-sorted/frame_0180.png) |

Left: the scene, capture 120 of the bug run itself, before the window. Right:
capture 180 of the same run. Two live entities, both still visible, both still
batched, drawn nowhere — because of one entity that no longer exists.

### `--no-freeze`: the dequeue, when the view is there to run it

```
frame 161: despawned victim 376v0
VIEW frame=162 extracted_view_rewritten=true listed=3 added=0 removed=1 target_listed=false
SORTED frame=162 items=2 live=2 :: [0] 374v0=pane_left d=-5.900 range=0..2 live | [1] 375v0=pane_right d=-5.850 range=0..1 live
SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none
SORTED-SUMMARY: sorted_ghosts=0 sorted_ghost_frames=0 sorted_swallowed=0 sorted_swallowed_frames=0 sorted_misdrawn=0 sorted_items_checked=1396 max_sorted_items=3
```

Same timeline, same despawn, one difference: `removed=1` reaches
`iter_to_dequeue`, `transparent_phase.remove` runs, and the phase drops to
**two** items. Compare `items=2` here with `items=3 live=2` in the bug run:
that is the entire defect, in one number.

### `--single`: the ghost is not the weapon, its stride is

This control changes exactly one thing — `NoAutomaticBatching` on the entity
that is about to die — and the ghost is still created, still permanent:

```
SORTED frame=159 items=3 live=3 :: [0] 376v0=target d=-6.000 range=0..1 live | [1] 374v0=pane_left d=-5.900 range=1..3 live | [2] 375v0=pane_right d=-5.850 range=0..1 live
SORTED-GHOST frame=240 index=0 entity=376v0=target batch_range=0..1 extra_index=indirect(0..1, batch_set=none) live=<absent> stride_over=1 items
SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none
SORTED-SUMMARY: sorted_ghosts=458 sorted_ghost_frames=458 sorted_swallowed=2 sorted_swallowed_frames=2 sorted_misdrawn=0 sorted_items_checked=1854 max_sorted_items=3
```

`sorted_ghosts=458` — identical to the bug run, frame for frame. What changed
is `stride_over=1` instead of `3`, and with it `sorted_swallowed`: **916 → 2**,
and 10/10 captures clean. The ghost costs one wasted `Skip` per frame and
nothing else.

Those remaining 2 are worth naming rather than rounding away: they are frames
162 and 163, both *inside* the view-less window, where
`batch_and_prepare_sorted_render_phase` does not run at all (it needs
`&ExtractedView` too, `gpu_preprocessing.rs:1572`) so `pane_left` still
carries the `range=1..3` it was given while the ghost was alive and occupying
instance slot 0. Nothing is rendered on those frames either — there is no view
— so they cost nothing; from frame 164 the batcher rewrites the range to
`0..2` and the walk is exact again.

### Notes for anyone re-running

* **No `--no-indirect` needed.** This run took the default multidraw path
  (`PROBE-SUMMARY: … max_multidraw_batch_sets=1 … bin_entries_checked=0` — the
  binned probe's documented blind spot) and the sorted probe still saw
  everything, because `SortedRenderPhase::items` is `pub`.
* **Pipeline warm-up.** On a cold pipeline cache this machine can still be
  compiling the transparent pipeline at capture 60, which renders the sky and
  no veil and would be flagged `CORRUPTED` in *every* mode including the
  controls — the same warm-up documented for other modes in
  [`validation-2026-08-18.md`](validation-2026-08-18.md) §Deviations 1. It did
  not occur in the three runs quoted here (captures 60 and 120 are `OK`
  everywhere), so treat capture 60 as timing-dependent rather than meaningful.
* **`sorted_items_checked` differs between the bug run and `--no-freeze`**
  (1854 against 1396) simply because the phase keeps three items in one and two
  in the other. Compare `sorted_swallowed`, not the census.

## Upstream state

Verified against `main` at `edfb9ac73fd3d28bb501f26cf80325191db1fb19`
(2026-08-23) by reading the raw sources at that commit. Every element of the
chain is still there:

| what | 0.19.1 | `main` @ `edfb9ac` |
| --- | --- | --- |
| `SortedRenderPhase::items` is `pub`, retained | `render_phase/mod.rs:1788` | [`:1899`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L1899) |
| `add_retained` | `render_phase/mod.rs:1813` | [`:1924`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L1924) |
| `remove(render_entity, main_entity)` | `render_phase/mod.rs:1829` | [`:1940`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L1940) |
| `prepare_for_new_frame` drains only `transient_items` | `render_phase/mod.rs:1587-1601` | [`:1698-1712`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L1698-L1712) — byte-identical |
| `render_range`: `index += batch_range.len()` | `render_phase/mod.rs:1895` | [`:2006`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L2006) — the whole loop is byte-identical |
| batcher's `continue` with no `batch_range` reset | `gpu_preprocessing.rs:1626-1637` | [`:1908-1919`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/batching/gpu_preprocessing.rs#L1908-L1919) — byte-identical |
| `flush` writes only `phase_item_start_index` | `gpu_preprocessing.rs:1496-1507` | [`:1775-1786`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/batching/gpu_preprocessing.rs#L1775-L1786) |
| batcher requires `&ExtractedView` | `gpu_preprocessing.rs:1572` | [`:1854`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/batching/gpu_preprocessing.rs#L1854) |
| the transparent dequeue, view-gated | `material.rs:1127`, `:1164` | [`:1204`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_pbr/src/material.rs#L1204), [`:1242`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_pbr/src/material.rs#L1242) |
| the phase survives a zero-sized target | `core_3d/mod.rs:507`, `:525`, `:531` | [`:507`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_core_pipeline/src/core_3d/mod.rs#L507), [`:524`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_core_pipeline/src/core_3d/mod.rs#L524) |
| `extract_cameras` zero-size removal branch | `camera.rs:567-572` | [`:570`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/camera.rs#L570) |
| `DrawMesh` returns `Skip` for a dead entity | `render/mesh.rs:4450-4452` | [`:4643`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_pbr/src/render/mesh.rs#L4643) |
| `sort_phase_system` also requires `&ExtractedView` | `render_phase/mod.rs:2174-2175` | [`:2285-2286`](https://github.com/bevyengine/bevy/blob/edfb9ac73fd3d28bb501f26cf80325191db1fb19/crates/bevy_render/src/render_phase/mod.rs#L2285-L2286) |

No existing upstream issue covers it. The duplicate search behind
[`upstream-state-2026-08-18.md`](upstream-state-2026-08-18.md) was run for
the bug-C family; the nearest neighbours are
[#25163](https://github.com/bevyengine/bevy/issues/25163) /
[#25253](https://github.com/bevyengine/bevy/pull/25253) (the 2D form of
"retained phase items never dequeued after a despawn", different root cause,
fixed on `main` 2026-08-11) and
[#25365](https://github.com/bevyengine/bevy/issues/25365) (UI sibling, open).
Neither mentions the sorted phase or the stride.

## Proposed fix directions

Two independent holes, and they are worth closing independently — either one
alone downgrades the bug, both together close it.

**(a) Dequeue that does not depend on a view being present.** Process
`RemovedComponents<Mesh3d>` (and material removals) in a system that iterates
*phases*, not views, and calls `SortedRenderPhase::remove` /
`BinnedRenderPhase::remove` for every retained phase of every view. This is
the same fix direction as bug C's (a), and one implementation covers both
containers, 2D included. It is what we ship in the game (below).

**(b) Reset the item's `batch_range` on the batcher's skip path.** In
`batch_and_prepare_sorted_render_phase`, the `continue` at
`gpu_preprocessing.rs:1636` should leave behind an item that cannot mislead
the walk:

```rust
let Some((current_input_index, current_meta)) = current_batch_input_index else {
    if let Some(batch_set) = batch_set.take() {
        batch_set.flush(/* … */);
    }
    // This item contributes no instance this frame. Make sure the render
    // pass neither draws it nor strides over anything because of it.
    let (batch_range, extra_index) =
        phase.items[current_index].batch_range_and_extra_index_mut();
    *batch_range = 0..0;
    *extra_index = PhaseItemExtraIndex::None;
    continue;
};
```

`render_range` already has the branch for it (`batch_range.is_empty()` →
`index += 1`, `render_phase/mod.rs:1890-1891`), so an empty range is exactly
the "skip me, cost nothing" encoding the walk expects. This is a strictly
local change and it also covers the second-order consequence: it is the same
`continue` that leaves a stale `extra_index` pointing at reallocated indirect
parameters. Note that it fixes the *symptom* generally, not only for ghosts —
any item the batcher skips (unloaded material, wrong pipeline) currently
keeps last frame's stride.

A third, more structural option: make `render_range` walk items rather than
strides — e.g. have `flush` also record the number of *items* the batch
covers, or mark members explicitly — so that a wrong `batch_range` can only
lose instances, never neighbours. That is a bigger change than either of the
above and we would not propose it first.

## Game-side workaround

What we ship, as a stopgap, is (a) implemented in app code: a system in
`ExtractSchedule` that reads `Extract<RemovedComponents<Mesh3d>>` and sweeps
every retained phase of every view —
`ViewSortedRenderPhases<Transparent3d>` and
`ViewSortedRenderPhases<Transmissive3d>` via `items.retain(…)`, alongside the
`BinnedRenderPhase::remove` sweep we already had for bug C — with an
`Entities::contains` belt so an entity whose id has been recycled is not
mistaken for the dead one. It is the removal `queue_material_meshes` would
have done had the view been there, it is an idempotent no-op when the normal
path did run, and it costs nothing outside despawn frames.

It is a workaround, not a fix: it only covers phases the app knows about, it
cannot see a despawn that happens inside a plugin's own phase, and every app
that draws translucent meshes and can be minimized needs its own copy.
