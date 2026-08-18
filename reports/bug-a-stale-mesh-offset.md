# Bug A — replacing a `Mesh` asset under the same `AssetId` leaves a stale `first_vertex_index` in `MeshInputUniform`

The entity permanently renders another mesh's vertices. Suggested
severity: **medium** — silent permanent visual corruption, but a narrow
trigger and a one-line fix candidate
([`../fixes/bridge-added-events.md`](../fixes/bridge-added-events.md)).

## Bevy version and features

0.19.1 (wgpu 29.0.4), default features. Still present on `main` at
`b9182578165b6a7d9a2bcf62c727d616c7ccc96a`: the bridge matches only
`AssetEvent::Modified`
(<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_mesh/src/components.rs#L165>),
and its **2D twin has the same hole**
(`mark_2d_meshes_as_changed_if_their_assets_changed`,
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_mesh/src/components.rs#L136>).
[#25019](https://github.com/bevyengine/bevy/pull/25019) only parallelized
the system.

## Relevant system information

Windows 11 Pro (26200), Ryzen 5 2600, reproduced on **Vulkan** and
**DX12** (`AdapterInfo` in
[`validation-2026-08-18.md`](validation-2026-08-18.md)).

## What you did

Replaced an entity's `Mesh` **asset** in place under the same `AssetId`,
while never touching any of the entity's components:

```rust
// The entity still holds a strong handle, so the id stays alive and its
// generation is not recycled: this raises `Removed` then `Added`, never
// `Modified`.
meshes.remove(id);
meshes.insert(id, fresh_quad).unwrap();
```

Deterministic reproduction, in this repo: `cargo run` (default mode; ~11 s,
self-verifying, exits by itself). Scene: entity **A** is a small green quad
(unlit, vertex colors), spawned once, components never written again, with
`NoFrustumCulling` (it plays a sky quad); its mesh asset is replaced every
frame as above, plus 64 throwaway meshes per frame with the same vertex
stride and count (magenta, out of scale, parked behind the camera) so the
slab free-list keeps reshuffling and A's range does not come back at the
same offset.

## What went wrong

Expected: A keeps rendering its green quad. Actual: A's quad disappears on
the very first frames (stale offset into not-yet-reused slab space →
degenerate triangles) and within ~30 frames the window fills with two giant
stretched **magenta** triangles — another mesh's vertices — permanently.

| bug mode, capture 60 | `--modified` control, capture 600 |
| --- | --- |
| ![two giant magenta triangles filling the frame](../evidence/bug/frame_0060.png) | ![the intended small centred green quad](../evidence/modified/frame_0600.png) |

Fresh verdicts (2026-08-18, commit-pinned,
[`validation-2026-08-18.md`](validation-2026-08-18.md)): bug mode
`SUMMARY: ok=0 corrupted=10 first_corrupted_capture=60` (`frame 60:
center_green=0.0% magenta_px=430934 -> CORRUPTED`); all four control modes
`ok=10 corrupted=0`.

| mode | what changes | result |
| --- | --- | --- |
| *(none)* | `remove` + `insert` same id, `NoFrustumCulling` | **CORRUPTED**, never recovers |
| `--modified` | plain `insert` (raises `Modified`) | clean |
| `--culled` | same as bug, without `NoFrustumCulling` | clean |
| `--workaround` | bug + `Mesh3d::set_changed()` after each swap | clean |
| `--dedicated` | bug + `MeshAllocatorSettings { large_threshold: 0 }` | clean |

Mechanism (0.19.1 references, all re-verified on `main`):

1. `MeshInputUniform.first_vertex_index` / `first_index_index` /
   `index_count` are snapshots of the mesh's slab range, written by
   `RenderMeshInstanceGpuBuilder::prepare`
   (`bevy_pbr/src/render/mesh.rs:1446-1462`) — which only runs for
   entities queued by `extract_meshes_for_gpu_building`, whose query filter
   is purely **component**-based (`Or<(Changed<ViewVisibility>,
   Changed<GlobalTransform>, …, Changed<Mesh3d>, Changed<Aabb>, …)>`,
   `mesh.rs:1905-1927`). Nothing in mesh extraction reacts to
   `AssetEvent<Mesh>`.
2. `MeshAllocator` frees and re-allocates the slab range of every extracted
   mesh — `free_meshes` chains `removed | modified | added`
   (`bevy_render/src/mesh/allocator.rs:511-515`; `main` `:641-644`) — with
   no reuse guarantee (the TODO at `:632` on `main` acknowledges it), and
   extraction order comes from a `HashSet` drain (`render_asset.rs:333`),
   so with same-stride churn in flight the offset actually moves.
3. On the GPU-driven path (`GpuPreprocessingMode::Culling`, the default on
   capable hardware), the indirect draw args are assembled on the GPU from
   the retained `MeshInputUniform` (`build_indirect_params.wgsl:130-141`
   copies `first_vertex_index` into `base_vertex`). Nothing re-validates it
   against the allocator. (The non-indirect path is immune: `DrawMesh`
   reads the vertex slice fresh at draw time, `mesh.rs:4456-4486`.)

Two systems normally bridge asset changes back to component changes, and
both have a hole:

- `mark_3d_meshes_as_changed_if_their_assets_changed`
  (`bevy_mesh/src/components.rs`) matches **only `AssetEvent::Modified`**.
  `remove(id)` + `insert(id, new)` raises `Removed` then `Added`
  (`bevy_asset/src/assets.rs:383-397`; `remove` uses `remove_still_alive`,
  so the id and generation survive while a strong handle exists) and is
  silently ignored. The `--modified` control proves this half.
- `calculate_bounds` heals the `Added` case by accident (it rewrites `Aabb`
  for `Or<(AssetChanged<Mesh3d>, Changed<Mesh3d>)>`, and `AssetChanged`
  fires on `Added`) — but its query carries `Without<NoFrustumCulling>,
  Without<NoAutoAabb>` (`bevy_camera/src/visibility/mod.rs:557-592`). An
  entity opted out of frustum culling — sky quads, fullscreen backdrops,
  precisely the meshes people mutate at runtime — is not covered. The
  `--culled` control proves this half.

With both bridges out, the uniform goes stale on the first swap and there
is no healing path: the input buffer is sparse and retained
(`gpu_preprocessing.rs:287-402`), and wholesale re-extraction only happens
at `RenderStartup` (`mesh.rs:263-266`).

## Additional information

- Upstream already documents this exact event shape:
  [#25259](https://github.com/bevyengine/bevy/pull/25259) ("Fix mesh
  re-allocation logic", merged 2026-08-04) added a comment in
  `allocator.rs:636-639` on `main` explaining that a mesh "removed from
  `Assets` and reinserted under the same ID … arrives as `Removed` then
  `Added` and so never appears in `modified`". The allocator handles it;
  the component bridge was never wired to it.
- Suggested fix
  ([`../fixes/bridge-added-events.md`](../fixes/bridge-added-events.md)):
  make the bridge also match `AssetEvent::Added` — in both the 3D and 2D
  twins. The allocator already frees/re-allocates on `added`; for genuinely
  new ids no entity references yet, the extra match arm is a no-op. For
  contrast: `Modified` is covered three times over, independently (the
  bridge; `calculate_bounds`; and the specialization re-queue via
  `AssetChanged<Mesh3d>`, `bevy_pbr/src/material.rs:836-847`); `Added` on a
  `NoFrustumCulling` entity is covered zero times.
- Independently, implementing the allocator TODO (preferring the just-freed
  range for a re-extracted mesh of the same size) would shrink the hazard
  class, but only the event fix closes it.
- Related: [#24892](https://github.com/bevyengine/bevy/issues/24892) /
  [#25259](https://github.com/bevyengine/bevy/pull/25259) (allocator
  free/realloc semantics — opposite symptom, leak vs stale offset),
  [#16385](https://github.com/bevyengine/bevy/pull/16385) /
  [#16695](https://github.com/bevyengine/bevy/pull/16695) (retained
  instances / uniform holes),
  [#21002](https://github.com/bevyengine/bevy/pull/21002) (bridge
  ordering), [#17793](https://github.com/bevyengine/bevy/pull/17793) (slab
  grow keeps offsets).
- DX12 caveat for anyone re-running: pipeline compilation took ~400 frames
  on our machine, so nothing at all renders before that point in any mode;
  verdicts are meaningful only after warm-up.
- Why medium rather than high: the trigger is narrow — the
  `remove`+`insert`-same-id pattern combined with
  `NoFrustumCulling`/`NoAutoAabb` — and two app-side workarounds exist
  (`set_changed()` after the swap, or `large_threshold: 0`, though see
  [Bug D](bug-d-unaligned-slab-buffer.md) before using the latter).
