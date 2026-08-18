# Sibling findings (bevy 0.19.1)

Notes from finishing the investigation behind `ISSUE.md`. Our in-production
incident (a static sky quad turning into giant persistent triangles after hours
of play) went through the `Modified` path, which `ISSUE.md`'s bug does **not**
cover — `Modified` is bridged three times over: `mark_3d_meshes_as_changed_if_
their_assets_changed` (`bevy_mesh/src/components.rs:131`), `calculate_bounds`
(`bevy_camera/src/visibility/mod.rs:568-591`, unconditional `Aabb` rewrite on
`Or<(AssetChanged<Mesh3d>, Changed<Mesh3d>)>`), and the specialization re-queue
(`check_entities_needing_specialization`, `bevy_pbr/src/material.rs:836-847`).
A stale `MeshInputUniform` *content* therefore heals at the next mutation; ours
did not, for hours. Chasing what *can* stay wrong that long surfaced the two
defects below (plus minor ones). All line numbers are 0.19.1 crates.io sources.

**2026-08-18 resolution.** The production incident is now attributed, with a
deterministic repro (`--ghost-bin`; see `README.md` and the module docs of
`src/main.rs`, Bug C) and matching field facts from the author (an
alt-tab/minimize shortly before onset is likely; the corruption survived level
exit, the main menu and re-entry, and only a restart healed it;
`reduce_motion` was OFF, so the sky asset kept mutating ~4/s the whole time —
which rules out every *content*-level staleness, item 2 below included): a
**ghost bin entry**. An entity despawned during a frame with no extracted view
(minimized window: `extract_cameras` removes the view on a zero-sized target,
`camera.rs:566-572`) is never dequeued from the retained bins —
`queue_material_meshes` iterates views and there is none, and the removal
record (`DirtySpecializations`) is wiped the next frame. Once the dead
entity's freed uniform slot is recycled by a later spawn (LIFO), the ghost
draws through the new tenant's live uniform on the multidraw path — or, if
the ghost is the batch set's *representative*, `DrawMesh` returns `Skip` and
one dead entity kills the whole batch set's draw. Item 1 below is the same
defect family observed from the *living* side; the ghost variant needs no
artificial `ViewVisibility` writes at all. Two more findings from the same
session: the no-`else` branch of `extract_cameras` (`camera.rs:555-696`,
reachable by re-inserting the `Camera` component, which resets
`computed.target_info` to `None`) does not merely freeze the view — it
**crashes the process** two frames later (zero-sized cluster dummy texture,
wgpu validation error; `--frozen-view` demonstrates it); and the
`SlabAllocator` large-object path creates dedicated buffers with a raw,
unaligned `size: len` under `mapped_at_creation: true`
(`slab_allocator.rs:1019-1029`), so any U16 index buffer with an odd triangle
count above the threshold panics in `Device::create_buffer` — proven by
bisection in production with `MeshAllocatorSettings { large_threshold: 0 }`.

Status per item: **[repro]** = deterministically reproduced in this repo;
**[proven]** = mechanism proven line-by-line, no standalone repro yet.

---

## 1. [repro] Retained `RenderBin` keeps a stale `InputUniformIndex` when `ViewVisibility` and `VisibleEntities` disagree

`RenderBin` retains `IndexMap<MainEntity, InputUniformIndex>`
(`bevy_render/src/render_phase/mod.rs:176-180`) and the batcher builds
`PreprocessWorkItem { input_index }` from that cached copy, never from the live
`RenderMeshInstances` (`gpu_preprocessing.rs:1942`, `:1959`, `:1998`, `:2017`).
The cache is only rewritten when `DirtySpecializations` re-queues the entity
(`material.rs:1157-1180`; `RenderBin::insert` does overwrite,
`render_phase/mod.rs:2211-2213`, and so does the multidraw path,
`mod.rs:286-317`).

Meanwhile extraction drops the entity's `RenderMeshInstances` entry — returning
its uniform slot to a LIFO free list — the moment `ViewVisibility` reads false
(`bevy_pbr/src/render/mesh.rs:2110-2114` → `:1592-1605` →
`gpu_preprocessing.rs:345-347`), and hands out a *different* slot when it comes
back (`mesh.rs:1569-1583`, `gpu_preprocessing.rs:332-340`).

The two signals are decided by different data: the bin dequeue by the view's
`VisibleEntities` diff and `DirtySpecializations`, the slot free by
`ViewVisibility`. Make them disagree for one frame and the bin keeps the old
index forever — the entity permanently draws through *someone else's*
`MeshInputUniform`.

**Repro**: `cargo run -- --bin-stale` in this repo (see `src/main.rs` module
docs). Forces `ViewVisibility::HIDDEN` for two frames *after*
`VisibilitySystems::CheckVisibility`, spawns a decoy to claim the freed slot:
corruption from the first capture after the window to the end of the run, on
both the multidraw and the `--no-indirect` path. The probe (`probe_bins`)
prints the smoking gun: `BIN-STALE frame=124 entity=…=target cached=0 live=1
cached_slot_owner=…=decoy`, 496 consecutive frames. Controls:
`--bin-stale --unbatchable` clean (the unbatchable path re-reads the live
index, `gpu_preprocessing.rs:1884`); `--bin-stale --mutate-target` clean
(per-frame `Modified` re-queues the bin and closes the window).

**Caveats and natural triggers.** The forcing writes `ViewVisibility` from app
code, which is artificial. But the desync class exists in the wild:

- #25276 (open): `RenderVisibleEntitiesClass::entity_pair_is_visible` binary-
  searches `(Entity, MainEntity)` on a list sorted by `MainEntity` alone
  (`bevy_render/src/view/visibility/mod.rs:271-279` vs `:300-303`, `:423-425`).
  Worse than described there: the comment at `visibility/mod.rs:78-81` claiming
  the render entity is "always `Entity::PLACEHOLDER`" for 3D meshes is false —
  `extract_cameras` records the real `RenderEntity` and only falls back to
  `PLACEHOLDER` on a failed mapping (`bevy_render/src/camera.rs:588-597`). So
  the wrong sort key is real for the `Mesh3d` class. Its false negatives hit
  the `pending` queue (`camera.rs:1013-1020`, `:921-929`) — losing re-queues.
- Maintenance hole: if a visibility class is missing from a view's extraction
  for one frame, `entities_cpu_culling` keeps the stale list and that frame's
  removals are lost forever (`bevy_render/src/view/visibility/mod.rs:410-419`).
- There is **no sweep**: nothing ever validates bin entries against
  `RenderMeshInstances`. `prepare_for_new_frame` clears only `batch_sets`
  (`render_phase/mod.rs:1309-1315`). A phantom entry is unbounded in time. The
  probe also catches the transient form: `BIN-ORPHAN` — the batcher pushes a
  `PreprocessWorkItem` whose `input_index` is sitting on the free list.

**Observability note**: on this machine the default path is multidraw, whose
cached indices live in `pub(crate)` fields (`RenderMultidrawableBatchSet`);
the probe needs `--no-indirect` (`NoIndirectDrawing` demotes multidrawable to
batchable, `render_phase/mod.rs:963`) to see anything. Also: on the
non-indirect path only the *transform* flows through the stale index (`DrawMesh`
re-reads the vertex range CPU-side), so with an identity-transform tenant the
screen stays pixel-perfect while the probe screams — a purely visual test
misses the bug entirely.

**Fix directions**: validate/refresh the cached index at batch time when the
entity's live index differs; or a periodic sweep of bins against
`RenderMeshInstances`; or stabilize uniform indices per entity (the approach
 #24381 took for `VisibilityRange` indices, same bug class).

---

## 2. [proven] Sparse `MeshInputUniform` upload: dirty bits cleared at staging, scatter can early-out and silently drop the pages

The `current_input_buffer` is an `AtomicSparseBufferVec`
(`gpu_preprocessing.rs:292`, pages of 256 elements, `:308-311`).

1. `set()` writes the CPU value and marks the page dirty
   (`render_resource/sparse_buffer_vec.rs:564-567`, `:586-590`).
2. `write_buffers` takes the sparse path when the buffer did not resize, has
   ≥ 3 storage buffers, and ≤ 15 % of pages are dirty (`:689-702`, threshold
   `:97`) — i.e. roughly ≥ 7 pages / ~1.8 k slots with a single dirty page.
3. `prepare_sparse_upload` stages the dirty pages **and clears the dirty bits
   right there** (`:779`) — before anything is submitted.
4. The scatter compute runs later, in a `RenderGraphSystems::Begin` system
   (`:63-68`), and has three early-outs that drop the staged work with no
   re-marking: compute pipeline not ready → `return`, all jobs of the frame
   lost (`:227-231`); bind group missing → `continue`, that buffer lost
   (`:235-240`); job never pushed while the staging buffers are drained anyway
   (`:876-886`, `:826-833`).

Any frame that takes one of those exits leaves the CPU convinced the page is
clean while the GPU keeps the old `MeshInputUniform` — old `first_vertex_index`
included. Nothing ever re-dirties the page until the *next* CPU write to one of
its 256 slots.

**No longer our production incident — refuted 2026-08-18.** This attribution
required a long mutation silence after the lost scatter (the next CPU write to
any of the page's 256 slots re-dirties and heals it). The author has since
confirmed `reduce_motion` was **off** during the incident, and the sky's
ε-guard was measured analytically across every shipped theme: ~4 writes/s
typical, worst gap ≈ 2.2 s. A page loss under those conditions heals in well
under a second; our corruption lasted hours. The incident is the ghost bin
entry of the header note (`--ghost-bin`). The mechanism on this page is still
real and still worth fixing — a lost scatter corrupts every uniform on the
page for up to a couple of seconds — but it is a transient glitch, not a
permanent one. Instrumenting the three early-outs (`:227-231`, `:235-240`,
`:876-886`) with counters remains the way to size its real-world frequency.

**Fix direction**: clear the dirty bits only after `render_queue.submit`
(`:268`), or re-mark the staged pages on every early-out path.

---

## 3. Minor defects found on the way

- `AtomicSparseBufferVec::grow` under-marks: when `old_final_page % 64 == 0`
  the `old_final_page_in_word != 0` branch marks nothing, and
  `new_page_count = index_to_page(new_len)` is not rounded up
  (`sparse_buffer_vec.rs:635-647`). New pages inside an existing word can be
  born clean.
- Re-extraction leak: an entity despawned while listed in
  `meshes_to_reextract_next_frame` is neither removed (guard at
  `bevy_pbr/src/render/mesh.rs:2074-2075`) nor re-extracted
  (`all_meshes_query.get` fails, `:2057`) — its uniform slot and instance entry
  leak for good. No visual consequence, memory only.

## Filing plan (2026-08-18, post-`--ghost-bin`)

What to file, in order, with proposed severity:

1. **Ghost/stale bin entries: retained bins are never validated against
   `RenderMeshInstances`** — one issue covering the family: the ghost entry
   from a despawn during a view-less frame (deterministic: `--ghost-bin`;
   natural trigger: window minimize), the stale `InputUniformIndex` on the
   living side (deterministic: `--bin-stale`), and the missing sweep. On the
   multidraw path a single ghost can black out a whole batch set
   (representative + `DrawMesh` `Skip`) or draw through a stranger's uniform.
   Severity: **P-High** (permanent, invisible-cause corruption in a shipped
   game; screenshots + probe logs attached). Related: #17772, #24381.
2. **`extract_cameras` no-`else` branch crashes the app** — re-inserting
   `Camera` resets `computed.target_info` to `None`; the view freezes and a
   zero-sized cluster dummy texture kills the process 2 frames later
   (deterministic: `--frozen-view`). Severity: **P-High** (crash from public
   API).
3. **`SlabAllocator` large-object path violates `COPY_BUFFER_ALIGNMENT`** —
   raw `size: len` with `mapped_at_creation: true`; any odd-triangle-count U16
   index buffer above the threshold panics. Proven by bisection in production.
   Severity: **P-High** (deterministic crash, data-dependent).
4. **Comment on #25276** — worse than reported: the wrong-key binary search
   (tuple `Ord` vs `MainEntity`-only sort; render-entity generations dominate
   under churn) silently drops *pending* specialization retries, and the
   "always `Entity::PLACEHOLDER`" comment is false (cameras record real
   render entities). Consequence: entities that never appear. Severity:
   **P-Medium**.
5. **`unpack_bins`/`mesh_preprocess` `mesh_index` election race** — adjacency
   test over an array documented as not grouped by bin; last writer wins; one
   bad index can impose its geometry on the whole bin. Severity: **P-Medium**.
6. **ISSUE.md** (the `Removed`+`Added` extraction hole) — still valid,
   standalone, repro'd; no longer claimed as our production incident (text
   already corrected). Severity: **P-Medium**. Plus the P-Low hygiene items
   above (§2 scatter early-outs, `grow()` under-marking, reextraction leak,
   `CheckChangeTicks` never observed by bevy_asset/bevy_pbr tick holders).

Production evidence for item 1 lives in `screenshots/production/` (real
in-game capture, 2026-08) — attach it alongside the repro captures.

## Upstream status snapshot (2026-08-18)

- The `Removed`+`Added` hole of `ISSUE.md` is still open on `main` (the bridge
  matches only `Modified`; #25019 just parallelized it).
- Related history, all already in 0.19.1: #16385 (retained instances), #16695
  (uniform free list), #17772 (the bin index cache — origin of item 1),
  #17793 (slab grow keeps offsets), #21002 (bridge ordering).
- Related precedent: #24381 stabilized `VisibilityRange` buffer indices to fix
  the same "recycled index, stale reference" class.
- #25276 (open) is the closest existing report to item 1's natural trigger.
