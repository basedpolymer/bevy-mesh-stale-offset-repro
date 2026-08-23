# Upstream state check — 2026-08-18

Research pass behind the reports in this directory. Everything below was
verified today against the live GitHub API, the vendored `0.19.1` crates.io
sources, and Bevy `main`.

- **Bevy `main` verified at** `b9182578165b6a7d9a2bcf62c727d616c7ccc96a`
  ("Add a static hint of whether the summary tick is present or not (#25429)",
  2026-08-18T07:19:19Z).
- **Bug F is not covered by this page** — it was isolated later. Its own
  upstream check, against `main` at
  `edfb9ac73fd3d28bb501f26cf80325191db1fb19` (2026-08-23), lives in
  [`bug-f-sorted-phase-ghost.md`](bug-f-sorted-phase-ghost.md)
  §Upstream state. The duplicate search below was run for the bug-C family
  and its nearest neighbours (#25163 / #25253 / #25365) are the same ones bug
  F has to be distinguished from.
- **`bevy 0.19.1` was published** 2026-08-13T00:07:22Z. Two `main` merges from
  2026-08-11 (#25253, #24971) are therefore *not* in it — see §2.

---

## 1. Bevy’s bug-report template (for reference)

**Bug template** (`.github/ISSUE_TEMPLATE/bug_report.md` on `main`). Front matter applies
`labels: C-Bug, S-Needs-Triage` automatically; there is no reporter-set
severity label (`P-High` etc. is a triage decision, not ours). Sections:

1. **Bevy version and features** — release number or commit hash, plus non-default
   cargo features.
2. **\[Optional\] Relevant system information** — Rust version, OS/browser and
   version, and *for rendering bugs* the `AdapterInfo { ... }` line Bevy prints at
   startup. The template also asks you to consider testing the upstream
   dependency's own examples (`wgpu`, `winit`, `gilrs`) to isolate the layer.
3. **What you did** — how you arrived at the problem, with a code snippet or link.
4. **What went wrong** — expected vs. actual.
5. **Additional information** — screenshots, logs, theories, workarounds, links
   to related bugs/PRs/discussions.

The other templates in that directory are `feature_request.md`,
`docs_improvement.md`, `performance_regression.md` and `config.yml`.

The reports in this directory cover everything the template asks for; the
`AdapterInfo` line of the test machine is:

```text
AdapterInfo { name: "NVIDIA GeForce RTX 2060", vendor: 4318, device: 7944,
  device_type: DiscreteGpu, device_pci_bus_id: "0000:08:00.0", driver: "NVIDIA",
  driver_info: "610.88", backend: Vulkan, subgroup_min_size: 32,
  subgroup_max_size: 32, transient_saves_memory: false }
```

---

## 2. Duplicate search

Method: `gh api search/issues` with `repo:bevyengine/bevy` (authenticated, so the
result counts are trustworthy). Queries that returned nothing are listed so the
negative result is auditable.

### (a) Ghost / stale bin entries, missing bin sweep, minimized-window despawn

**No duplicate found.** Queries with `total=0`:
`RenderBin stale`, `"retained" bins despawn`, `bin entry despawn stale`,
`InputUniformIndex`, `minimized window rendering corruption`,
`retained bins never cleared`, `minimized corruption`,
`batch set representative Skip DrawMesh`, `mesh renders wrong geometry despawn`.
Queries that returned hits but nothing on point: `RenderBin` (2: #17772,
#16922), `prepare_for_new_frame` (2: #24180, #23083), `in:title stale` (14),
`in:title ghost` (14, all UI ghost-nodes).

Adjacent, worth citing but **not** duplicates:

| # | type/state | why it is close, why it differs |
| --- | --- | --- |
| [#25163](https://github.com/bevyengine/bevy/issues/25163) | issue, **closed** 2026-08-11 | "Sprite flickering" — the 2D form of *retained phase items that are never dequeued after a despawn*. Different root cause: `queue_material2d_meshes` returned early when `render_material_instances` was empty. |
| [#25253](https://github.com/bevyengine/bevy/pull/25253) | PR, **merged** 2026-08-11 | Fixes #25163 by moving that early return below the dequeue loop and making it a `continue`. **On `main`, not in 0.19.1** (0.19.1 still has the early `return`, `bevy_sprite_render-0.19.1/src/mesh2d/material.rs:764-765`; on `main` the check now sits inside the per-view loop at `crates/bevy_sprite_render/src/mesh2d/material.rs:831`). Its author explicitly notes "The 3D `queue_material_meshes` doesn't have one" — our ghost is the 3D path losing the dequeue for a *different* reason (no view at all). Strong precedent that upstream accepts this bug class. |
| [#25365](https://github.com/bevyengine/bevy/issues/25365) | issue, **open** 2026-08-11 | "UI leaves stale rendered content after despawning and replacing a Feathers UI scene" — same family (retained render content outliving a despawn), UI subsystem. |
| [#25276](https://github.com/bevyengine/bevy/issues/25276) | issue, **open** | see §4; closest existing report to our item 1's *natural trigger*. |
| #17772, #24381, #16385, #16695, #17793, #21002 | all merged PRs | history, confirmed in §5. |

### (b) `extract_cameras` crash, zero-sized cluster texture, minimized-window crash

**No duplicate found** for the specific mechanism (re-inserting `Camera` resets
`ComputedCameraValues::target_info` to `None`, the view freezes, and
`prepare_cluster_dummy_textures` then creates a zero-sized texture). Queries
with `total=0`: `zero-sized texture validation error`,
`re-inserting Camera component crash`, `minimized corruption`.
`cluster dummy texture` → 3 hits, none relevant.

Adjacent:

| # | type/state | relation |
| --- | --- | --- |
| [#20301](https://github.com/bevyengine/bevy/issues/20301) | issue, **open**, `C-Bug A-Rendering S-Ready-For-Implementation` | "Bevy crashes when disabling Camera entities" (0.16.1) — a *different* way to leave the render world with an inconsistent camera, and evidence the maintainers treat camera-extraction crashes as real bugs. |
| [#16704](https://github.com/bevyengine/bevy/issues/16704) / [#20781](https://github.com/bevyengine/bevy/pull/20781) | issue closed / PR open | "Custom viewport crashes when minimizing the window" — the minimize-with-viewport crash, adjacent to our zero-size branch. |
| [#19162](https://github.com/bevyengine/bevy/issues/19162) | issue, **open** | "Crash occurs when attempting to minimize the window". |
| [#23615](https://github.com/bevyengine/bevy/issues/23615) | issue, **open**, `S-Needs-Design` | "Changing a camera's `RenderTarget` doesn't properly update the viewport size" — the same `target_info` recompute gap in `camera_system`, from the `RenderTarget` side rather than the `Camera`-re-insert side. This is the closest thing to a partial duplicate of *half* of our finding; our half is the crash. |
| [#21426](https://github.com/bevyengine/bevy/issues/21426) | issue, **closed** | `bevy_egui`: panic on window focus/restore due to camera extraction query. |

### (c) `SlabAllocator` `COPY_BUFFER_ALIGNMENT` panic

**No open duplicate.** But Bevy has had this exact arithmetic bug twice before,
and both are closed — cite them, they make the report land instantly:

| # | state | content |
| --- | --- | --- |
| [#2124](https://github.com/bevyengine/bevy/issues/2124) | issue, **closed** 2021-05-08, `C-Bug A-Rendering` | "Panic when using odd number of `Indices::U16`s (buffer range size must be multiple of 4)" — `Error in Buffer::get_mapped_range: buffer range size invalid: range_size 42 must be multiple of 4`. Verbatim ancestor of what we get today. |
| [#156](https://github.com/bevyengine/bevy/issues/156) | issue, **closed** 2021-05-08 | "Panic on loading GLTF file with an odd number of Uint16 indices" — names `COPY_BUFFER_ALIGNMENT` and `mapped_at_creation` explicitly; was fixed at the wgpu level (`create_buffer_with_data` padding). |

The current large-object path bypasses that historical fix because it calls
`create_buffer` itself instead of going through a padding helper.

Other queries: `COPY_BUFFER_ALIGNMENT` (2: #14257, #156), `SlabAllocator` (3:
#25162 merged, #24298 **closed unmerged**, #23232 merged), `large_threshold`
(0), `mapped_at_creation panic` (5, none relevant), `unaligned buffer size`
(7, none relevant). Note [#24298](https://github.com/bevyengine/bevy/pull/24298)
("Optimize bevy_solari binding layouts and bevy_render SlabAllocator
robustness") touched `SlabAllocator` robustness but was **closed without
merging** on 2026-08-12, and its fix was about `SlabGrowthResult::CantGrow`, not
alignment.

### (d) `#25276` — see §4.

### (e) `unpack_bins` / `mesh_preprocess` `mesh_index` election race

**No duplicate found.** `unpack_bins` → 0, `mesh_preprocess mesh_index` → 0.
`build_indirect_params` → 1 hit:
[#24971](https://github.com/bevyengine/bevy/pull/24971), **merged 2026-08-11**
("Fix occasional flickering by ensuring that each invocation of the indirect
parameters building shader only writes to the batch range it's supposed to").
That is a *neighbouring* correctness fix in the same shader family — the
indirect-parameters *metadata* buffer being half-current, half-previous-frame
after #23662 moved its population to the GPU. It is on `main` but **not in
0.19.1** (0.19.1 predates it by two days at the release level; the batch-range
uniform it introduces is absent from `bevy_render-0.19.1`). It does not touch
the `mesh_index` election in `unpack_bins`. Also adjacent:
[#24984](https://github.com/bevyengine/bevy/pull/24984) "Fix the crash in Bistro
by avoiding binning mesh instances multiple times".

### (f) `AssetEvent::Added` not bridged / mesh asset replaced under the same id

**No duplicate found.** `mark_3d_meshes_as_changed_if_their_assets_changed` →
3 hits, all known (#19064 open PR about `PostUpdate` specialization, #25019,
#21002). `AssetEvent Added Mesh3d` → 5 hits, of which one is interesting:

| # | state | relation |
| --- | --- | --- |
| [#24892](https://github.com/bevyengine/bevy/issues/24892) | issue, **closed** 2026-08-02, was `P-High` | "MeshAllocator leaks GPU memory on in-place mesh modification" — `get_mut` (i.e. `Modified`) never freed the previous allocation. Fixed by [#25259](https://github.com/bevyengine/bevy/pull/25259) "Fix mesh re-allocation logic", merged 2026-08-04. Same subsystem, opposite symptom (leak vs. stale offset). Confirms the allocator's free/realloc semantics are actively maintained — and #25259's added comments now *document* the remove-then-reinsert case we exploit (see §3). |

`Assets insert same id stale mesh` → 2, `first_vertex_index stale` → 1, neither
relevant. `MeshInputUniform stale` → 2 (#24381, #23255).

### Meta

`author:basedpolymer` in `bevyengine/bevy` → **0 results**: none of this has been
filed by us before, under this account.

---

## 3. Defect → state on `main` (`b918257`)

All permalinks are pinned to `b9182578165b6a7d9a2bcf62c727d616c7ccc96a`.

| # | defect | path on `main` | state |
| --- | --- | --- | --- |
| A | `AssetEvent::Added` not bridged to `Mesh3d` | `crates/bevy_mesh/src/components.rs` | **PRESENT** |
| B | no sweep of retained bins | `crates/bevy_render/src/render_phase/mod.rs` | **PRESENT** (byte-identical) |
| C | ghost bin entry: view-less frame + despawn | `bevy_render/src/camera.rs`, `bevy_pbr/src/material.rs` | **PRESENT** |
| C' | `extract_cameras` no-`else` branch | `crates/bevy_render/src/camera.rs` | **PRESENT** |
| D | unaligned dedicated buffer | `crates/bevy_render/src/slab_allocator.rs` | **PRESENT** |
| E | sparse upload: dirty bits cleared at staging, scatter can early-out | `crates/bevy_render/src/render_resource/sparse_buffer_vec.rs` | **PRESENT**, but the file was rewritten (element-granular bits + summary, no longer 256-element pages) — our §2 line references must be re-derived before filing |
| F | `AtomicSparseBufferVec::grow` under-marks | same file | **FIXED on `main`** by the rewrite |
| G | re-extraction leak (`meshes_to_reextract_next_frame`) | `crates/bevy_pbr/src/render/mesh.rs` | **PRESENT** (byte-identical) |

Nothing moved path. All nine files we needed were still at their 0.19.1 paths.

### A — the bridge still matches only `AssetEvent::Modified`

`crates/bevy_mesh/src/components.rs:159` (fn), **`:165`** (the match):

```rust
pub fn mark_3d_meshes_as_changed_if_their_assets_changed(
    mut meshes_3d: Query<&mut Mesh3d>,
    mut mesh_asset_events: MessageReader<AssetEvent<Mesh>>,
) {
    let mut changed_meshes: HashSet<AssetId<Mesh>, FixedHasher> = HashSet::default();
    for mesh_asset_event in mesh_asset_events.read() {
        if let AssetEvent::Modified { id } = mesh_asset_event {
```

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_mesh/src/components.rs#L165>

The **2D twin has the same hole**, `:130` / **`:136`** —
`mark_2d_meshes_as_changed_if_their_assets_changed`:
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_mesh/src/components.rs#L136>.
Worth mentioning in the issue: the one-line fix should cover both.

Supporting facts still true on `main`:

- `MeshAllocator::free_meshes` still frees `removed | modified | added`
  (`crates/bevy_render/src/mesh/allocator.rs:641-644`) and the TODO
  ("Consider explicitly reusing allocations for changed meshes of the same
  size") is still at `:632`.
  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/mesh/allocator.rs#L641>
- #25259 added a comment there that *states our scenario in upstream's own
  words* (`allocator.rs:636-639`): "despite its name, `added` holds every mesh
  extracted this frame rather than only … removed from `Assets` and reinserted
  under the same ID, which arrives as `Removed` then `Added` and so never
  appears in `modified`." Quote it — upstream already knows the event shape,
  it just never wired the component bridge to it.

### B — retained bins are still never swept

`crates/bevy_render/src/render_phase/mod.rs:1420-1426`, identical to 0.19.1
(`:1309-1315`):

```rust
pub fn prepare_for_new_frame(&mut self) {
    self.batch_sets.clear();

    for unbatchable_bin in self.unbatchable_meshes.values_mut() {
        unbatchable_bin.buffer_indices.clear();
    }
}
```

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_phase/mod.rs#L1420>

The per-entity cache is still `cached_entity_bin_keys: MainEntityHashMap<CachedBinnedEntity<BPI>>`
at `:166` —
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_phase/mod.rs#L166> —
and nothing validates it against `RenderMeshInstances`.

### C — the ghost path is intact

- `queue_material_meshes` still iterates views:
  `crates/bevy_pbr/src/material.rs:1189` (fn), `:1209`
  (`for (view, visible_entities) in &views`), `:1236-1238`
  (`dirty_specializations.iter_to_dequeue(...)` — inside the loop, so it never
  runs when there is no view).
  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_pbr/src/material.rs#L1209>
- `clear_dirty_specializations` still wipes `removed_renderables` every frame:
  `crates/bevy_render/src/camera.rs:1039`.
  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L1039>
- The zero-sized-target branch still *removes the view*, `camera.rs:570-576`.
  Refactor note for the issue text: on `main` the removal is expressed as a
  bundle alias, `type ExtractedCameraComponents = (ExtractedCamera,
  ExtractedView, RenderVisibleEntities, TemporalJitter, MipBias, RenderLayers,
  Projection, NoIndirectDrawing, ViewUniformOffset)` (`camera.rs:515-525`), so
  0.19.1's explicit `.remove::<(...)>()` tuple now reads:

  ```rust
  if target_size.x == 0 || target_size.y == 0 {
      commands
          .entity(render_entity)
          .remove::<ExtractedCameraComponents>();
      continue;
  }
  ```

  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L570>
  The `is_active == false` branch (`:549-554`) removes the same alias — and our
  `--inactive` control still holds, because `extract_core_3d_camera_phases`
  drops the phase itself in that case.

### C' — the no-`else` `if let` is still there

`crates/bevy_render/src/camera.rs:558` opens
`if let (Some(URect{..}), Some(viewport_size), Some(target_size)) = (camera.physical_viewport_rect(), camera.physical_viewport_size(), camera.physical_target_size())`
and the block closes at `:703` with `};` — **no `else`**. A camera whose
`physical_target_size()` is `None` is therefore neither updated nor removed, and
its render-world view stays frozen at the last good value.

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L558>

### D — the large-object buffer is still created unaligned

`crates/bevy_render/src/slab_allocator.rs`, `SlabAllocator::copy_element_data`
(`:994`). The **general** slab rounds (`:1023-1024`):

```rust
// round up size to a multiple of the slot size to satisfy wgpu
// alignment requirements
if let Some(size) = BufferSize::new((len as u64).next_multiple_of(slot_size)) {
```

The **large-object** slab does not (`:1042-1063`):

```rust
Slab::LargeObject(ref mut large_object_slab) => {
    ...
    let buffer = render_device.create_buffer(&BufferDescriptor {
        label: ...,
        size: len as u64,           // :1056  <- raw
        usage: buffer_usages,
        mapped_at_creation: true,   // :1058  <- forces the 4-byte rule
    });
    {
        let mut slice = buffer.slice(..).get_mapped_range_mut().unwrap();  // :1061
```

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/slab_allocator.rs#L1056>

Differences from 0.19.1, both cosmetic for this bug: `main` ORs
`BufferUsages::COPY_DST | self.extra_buffer_usages` into `usage` before the
descriptor, and `get_mapped_range_mut()` now returns a `Result` that is
`.unwrap()`ped (0.19.1 panics inside instead). The default threshold is
unchanged at `:191` (`large_threshold: 1024 * 1024 * 256`) and the dispatch test
is unchanged at `:681-683`.

### E — sparse upload: still clears at staging, still has the early-outs

Present, **but the file was rewritten** between 0.19.1 and `main` (0.19.1: pages
of 256 elements with `dirty_pages`; `main`: per-element `dirty_bits` plus a
`summary` bitfield). Our `SIBLING-ISSUES.md` §2 line numbers and the "pages of
256" wording are 0.19.1-only and must be restated before filing. What survives:

- `prepare_sparse_upload` (`:670`) still clears the dirty state **at staging
  time**, before anything is submitted: `atomic_dirty_word.store(0, ...)` at
  `:709` and `atomic_summary_word.store(0, ...)` at `:713`.
  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_resource/sparse_buffer_vec.rs#L709>
- `update_sparse_buffers` (`:188`) still has the two drop-the-work early-outs:
  compute pipeline not ready → `return` (`:199-203`, loses *every* job of the
  frame), bind group missing → `continue` (`:219-224`, loses that buffer).
  <https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_resource/sparse_buffer_vec.rs#L199>
- `prepare_to_populate_buffers` still drains the staging buffers
  unconditionally afterwards (`:761-763`), so nothing re-marks the pages. It
  does now `error!` on the missing-buffer arm instead of failing silently.

The introducing PR is
[#23242](https://github.com/bevyengine/bevy/pull/23242) ("Introduce sparse buffer
uploads for mesh input uniforms"), useful context for whoever triages it.

### F — `grow()` under-marking is FIXED on `main`

0.19.1's inline logic in `AtomicSparseBufferVec::grow`
(`sparse_buffer_vec.rs:635-647`) skipped the partial word when
`old_final_page % 64 == 0` and used `index_to_page(new_len)` without rounding
up. On `main` that block is gone: `grow` (`:588`) delegates to
`set_dirty_bits_for_vector_growth` (`:801`), which handles the
exactly-on-a-boundary case explicitly, uses `div_ceil` for both the dirty-word
and summary-word counts, and masks off the bits past the last valid element.

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_resource/sparse_buffer_vec.rs#L801>

**Do not file this one against `main`** — at most "affects 0.19.1, fixed on
`main` by the sparse-buffer rewrite".

### G — the re-extraction leak is unchanged

`crates/bevy_pbr/src/render/mesh.rs:2089` (`all_meshes_query.get` silently fails
for a despawned entity) and `:2107`
(`&& !meshes_to_reextract_next_frame.contains(&entity)` keeps the removal from
being queued). Byte-identical to 0.19.1 `:2057` / `:2074-2075`.

<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_pbr/src/render/mesh.rs#L2107>

---

## 4. `#25276` in full

<https://github.com/bevyengine/bevy/issues/25276>

- **Title**: `RenderVisibleEntitiesClass::entity_pair_is_visible binary-searches with the wrong sort key`
- **State**: **open**. Created 2026-08-03 by **wlgys8**.
- **Labels**: `C-Bug`, `A-Rendering`, `P-Regression`, `S-Needs-Investigation`.
- **Comments: 0.** Nobody has replied. Our comment would be the first.

Content: Bevy 0.19.0 and current `main`; a regression from 0.18.1 introduced
during 0.19 development by #22966. `entity_pair_is_visible` returns false for
pairs that *are* in `entities_cpu_culling`, because the list is sorted by
`MainEntity` alone while the search compares the full `(Entity, MainEntity)`
tuple — and tuple `Ord` compares `Entity` first. The report includes a failing
test built from a list correctly sorted by `MainEntity` but with the opposite
`Entity` order. Stated impact: `DirtySpecializations::iter_to_specialize` uses
this method to retain pending specialization-queue entries, so false negatives
drop visible pending entities and asynchronously prepared meshes/materials can
be missing from the specialized pipeline cache. Suggested fix:
`binary_search_by_key` on `MainEntity` only, then verify the render `Entity`
matches; plus a regression test for mismatched entity ordering.

**What our comment adds** (all still true on `main`, verified today):

1. The doc comment claiming the render entity is "always `Entity::PLACEHOLDER`"
   for 3D meshes is **false**: `extract_cameras` records the real `RenderEntity`
   and only falls back to `PLACEHOLDER` when the mapping fails
   (`crates/bevy_render/src/camera.rs:590-596` on `main`). So the wrong sort key
   really does bite the `Mesh3d` visibility class, not just in theory.
2. The false negatives also hit `iter_to_dequeue` / the pending queue, i.e. they
   drop *re-queues*, not only specializations.
3. Render-entity generations churn under spawn/despawn load, which is exactly
   when the tuple ordering diverges from the `MainEntity` ordering — so the
   failure rate grows with entity churn.

Since the issue is open with no discussion, comment there rather than filing a
new issue for this one (Bevy's reporting page explicitly asks for that).

---

## 5. Cross-checked references

Every reference already cited in `ISSUE.md` / `SIBLING-ISSUES.md`, verified via
`repos/bevyengine/bevy/issues/<n>`:

| # | kind | state | dates | title |
| --- | --- | --- | --- | --- |
| 17772 | PR | closed, **merged** 2025-02-11 | opened 2025-02-10 | Cache `MeshInputUniform` indices in each `RenderBin`. |
| 24381 | PR | closed, **merged** 2026-05-31 | opened 2026-05-21 | Stabilize VisibilityRange buffer indices to fix stale HLOD culling in the GPU-driven path |
| 25019 | PR | closed, **merged** 2026-07-16 | opened 2026-07-16 | Parallelize mark_3d_meshes_as_changed_if_their_assets_changed |
| 25276 | issue | **open** | opened 2026-08-03 | RenderVisibleEntitiesClass::entity_pair_is_visible binary-searches with the wrong sort key |
| 16385 | PR | closed, **merged** 2024-12-05 | opened 2024-11-14 | Retain `RenderMeshInstance` and `MeshInputUniform` data from frame to frame. |
| 16695 | PR | closed, **merged** 2024-12-09 | opened 2024-12-06 | Allow holes in the `MeshInputUniform` buffer. |
| 17793 | PR | closed, **merged** 2025-02-11 | opened 2025-02-11 | Don't relocate the meshes when mesh slabs grow. |
| 21002 | PR | closed, **merged** 2025-09-13 | opened 2025-09-13 | Mark meshes as changed *after* AssetEvents are processed. |

All eight are as our documents describe them. The only correction worth making:
#25019 is titled "Parallelize …" and its body is purely a `par_iter_mut()`
performance change — our "merely parallelized it" phrasing is exact.

New references worth adding to our documents: **#25163 / #25253** (2D dequeue
family, fixed on `main` only), **#2124 / #156** (the 2021 ancestors of the
alignment bug), **#24892 / #25259** (allocator free/realloc, and the comment
that describes our remove+reinsert event shape), **#20301 / #23615** (camera
extraction), **#24971** (indirect-params range fix, on `main` only),
**#23242** (introduced the sparse upload path).

---

## 6. Alignment bug — mechanism, threshold, and U16 feasibility

### Mechanism (0.19.1, confirmed line by line)

`bevy_render-0.19.1/src/slab_allocator.rs`, `SlabAllocator::copy_element_data`:

- **General slab** (`:984-1012`) writes through `RenderQueue::write_buffer_with`
  with an explicitly rounded size:
  `BufferSize::new((len as u64).next_multiple_of(slot_size))`, commented "round
  up size to a multiple of the slot size to satisfy wgpu alignment
  requirements".
- **Large-object slab** (`:1014-1037`) creates a dedicated `Buffer` with
  `size: len as u64` and `mapped_at_creation: true`, then immediately
  `buffer.slice(..).get_mapped_range_mut()`.

wgpu validates that combination and refuses:
`wgpu-core-29.0.4/src/device/resource.rs:1063-1066`

```rust
if desc.mapped_at_creation {
    if !desc.size.is_multiple_of(wgt::COPY_BUFFER_ALIGNMENT) {
        return Err(resource::CreateBufferError::UnalignedSize);
    }
```

whose `Display` is *"Buffers that are mapped at creation have to be aligned to
`COPY_BUFFER_ALIGNMENT`"* (`wgpu-core-29.0.4/src/resource.rs:1005-1006`). The
buffer comes back invalid, and the very next line —
`get_mapped_range_mut()` — panics.

Note the ordering inside `create_buffer`: the `max_buffer_size` check is at
`:1007`, *before* the alignment check at `:1063`. On this machine the device
reports `max_buffer_size = 1099511627776` (1 TiB), so the size check is never
the one that fires; the binary prints the limit so the two can never be
confused.

### Why only U16 indices

`ElementLayout::new` (`bevy_render-0.19.1/src/mesh/allocator.rs:531-545`):

```rust
const { assert!(4 == COPY_BUFFER_ALIGNMENT); }
let elements_per_slot = [1, 4, 2, 4][size as usize & 3];
```

so a *slot* is always 4 bytes, and the **general** path's rounding is to that.
Vertex data (stride ≥ 4, usually a multiple of 4) and U32 indices are naturally
4-aligned. U16 index data is `2 × index_count` bytes, which is `≡ 2 (mod 4)`
whenever the index count is odd — and a triangle list has an odd index count
(`3n`) exactly when it has an odd triangle count. `len` reaches the allocator
unpadded: `MeshAllocator::copy_mesh_index_data` passes `index_data.len()`
(`allocator.rs:453-471`) and `Mesh::get_index_buffer_bytes` is a plain
`cast_slice` of the `Vec<u16>` (`bevy_mesh-0.19.1/src/mesh.rs:848-855`).

### `MeshAllocatorSettings::large_threshold` — value and unit

`MeshAllocatorSettings` (`bevy_render-0.19.1/src/mesh/allocator.rs:65-80`) is a
`Deref` wrapper around `SlabAllocatorSettings` plus `extra_buffer_usages`; the
threshold lives in the inner struct:

- **`SlabAllocatorSettings::large_threshold` default = `1024 * 1024 * 256` =
  268 435 456 = 256 MiB** (`slab_allocator.rs:187`), documented as "The maximum
  size of vertex or index data that can be placed in a general slab, **in
  bytes**".
- Companions: `min_slab_size` 1 MiB, `max_slab_size` 512 MiB, `growth_factor`
  1.5.
- **Unit**: bytes — but the comparison is not against the raw data length. In
  `SlabAllocator::allocate` (`:645-663`):

  ```rust
  let data_element_count = data_byte_len.div_ceil(layout.size()) as u32;
  let data_slot_count = data_element_count.div_ceil(layout.elements_per_slot());
  if data_slot_count as u64 * layout.slot_size()
      >= settings.large_threshold.min(settings.max_slab_size)
  { self.allocate_large(...) } else { self.allocate_general(...) }
  ```

  i.e. **the byte size rounded up to whole 4-byte slots**, compared against
  `min(large_threshold, max_slab_size)` = `min(256 MiB, 512 MiB)` = 256 MiB.

### Can the default threshold be crossed with a U16 index buffer? — YES

For U16 indices `layout.size() = 2`, `elements_per_slot = 2`, `slot_size = 4`,
so `data_slot_count = ceil(index_count / 2)` and the condition is

```text
ceil(index_count / 2) * 4 >= 268 435 456   <=>   index_count >= 134 217 727
```

Pick the first value at or above that which is **odd** (unaligned byte length)
and **divisible by 3** (triangle list): `index_count = 134 217 729 = 3 × 44 739 243`,
an odd triangle count. Then:

- index bytes = 268 435 458, and `268 435 458 mod 4 = 2` — unaligned;
- slot bytes = `67 108 865 × 4 = 268 435 460 ≥ 268 435 456` — large path taken.

The vertex buffer stays trivial: index *values* may repeat, so three vertices
suffice (the repro cycles `0,1,2`). Peak host cost is the 256 MiB `Vec<u16>`
plus its extraction clone. **Verdict: the default `MeshAllocatorSettings` are
enough — no setting has to be touched to hit this crash.**

---

## 7. Repro result — `src/bin/unaligned.rs`

New binary in this repo (`cargo build --bin unaligned`). `Cargo.toml` gained
`default-run = "bevy-mesh-stale-offset-repro"` so a bare `cargo run` still
launches the main repro. Two modes:

| invocation | settings | mesh | index bytes |
| --- | --- | --- | --- |
| `cargo run --bin unaligned` | **stock**, untouched | 44 739 243 triangles / 3 vertices | 268 435 458 (`≡ 2 mod 4`) |
| `cargo run --bin unaligned -- --zero-threshold` | `large_threshold: 0` | 1 triangle / 3 vertices | 6 (`≡ 2 mod 4`) |

**Both crash, in frame 2**, at mesh-upload time, before anything is drawn.
Windows 11 Pro (26200), Ryzen 5 2600, RTX 2060 (driver 610.88), Vulkan, debug
build. Full logs: `../evidence/logs/unaligned.log` (stock) and
`../evidence/logs/unaligned-zero-threshold.log`.

Stock-defaults run, verbatim:

```text
mode: default-threshold
  index count      : 134217729 (odd: true, triangles: 44739243)
  index byte length: 268435458 (mod 4 = 2)
  large_threshold  : 268435456 (stock default, untouched)
  slot bytes       : 268435460 (>= threshold: true)
...
device limits: max_buffer_size=1099511627776 max_storage_buffer_binding_size=2147483644
frame 2
ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In Device::create_buffer, label = 'large mesh slab 3 (index buffer)'
    Buffers that are mapped at creation have to be aligned to `COPY_BUFFER_ALIGNMENT`


thread 'main' (23060) panicked at wgpu-29.0.4\src\backend\wgpu_core.rs:2253:18:
Error in Buffer::get_mapped_range: Validation Error

Caused by:
  Buffer with 'large mesh slab 3 (index buffer)' label is invalid
```

`--zero-threshold` is identical apart from the slab id and the thread
(`'Compute Task Pool (4)'` instead of `'main'`, since the tiny mesh is uploaded
from the pool):

```text
  In Device::create_buffer, label = 'large mesh slab 7 (index buffer)'
    Buffers that are mapped at creation have to be aligned to `COPY_BUFFER_ALIGNMENT`
```

Note for the issue: the `--dedicated` control mode of the *main* repro binary
sets the very same `large_threshold: 0` and stays clean — because its quad uses
`Indices::U32`. That is a useful contrast to include: the bug is not "dedicated
buffers are broken", it is "dedicated buffers skip the rounding the general path
does".

### Suggested fix (one line, mirrors the sibling branch)

```rust
size: (len as u64).next_multiple_of(COPY_BUFFER_ALIGNMENT),
```

with the mapped slice still filled through `slice.slice(..len)`, exactly as the
code already does. The trailing padding bytes are never read: the draw range
comes from the mesh's index count, not from the buffer size.

---

## 8. Filing checklist derived from all of the above

1. **Ghost/stale bin entries** (`--ghost-bin`, `--bin-stale`) — no duplicate.
   Cite #25163/#25253 as the accepted 2D precedent, #17772 as the origin of the
   cache, #24381 as the accepted fix pattern, #25365 as the UI sibling. Note
   that the 3D `queue_material_meshes` was explicitly called out as *not* having
   the 2D early return, so this is a distinct hole.
2. **`extract_cameras` no-`else` branch crashes** — no duplicate. Cite #20301
   and #23615 as neighbours; #23615 covers the `target_info` staleness from the
   `RenderTarget` side and may be where a maintainer wants this merged.
3. **`SlabAllocator` alignment** — no open duplicate, and a clean closed
   precedent pair (#2124, #156). Repro attached, stock settings, crashes in two
   frames. This is the easiest of the four to get merged.
4. **Comment on #25276** — open, zero comments, our three additions above.
5. **`unpack_bins`/`mesh_preprocess` `mesh_index` race** — no duplicate; mention
   #24971 so triage sees the adjacent fix already merged.
6. **`ISSUE.md`** (`Removed`+`Added`) — no duplicate; quote the #25259 comment
   in `allocator.rs:636-639`, which describes the exact event shape upstream
   already recognizes. Ask for the 2D twin (`components.rs:136`) to be fixed in
   the same patch.
7. **Do not file**: `grow()` under-marking (fixed on `main`). **Restate before
   filing**: the sparse-upload early-outs (§2 of `SIBLING-ISSUES.md`) — the file
   was rewritten and every line number in our notes is 0.19.1-only.
