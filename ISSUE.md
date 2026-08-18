# Replacing a `Mesh` asset under the same `AssetId` leaves a stale `first_vertex_index` in `MeshInputUniform` — the entity permanently renders another mesh's vertices

*(Ready-to-post issue text. Attach `screenshots/bug/frame_0060.png` and `screenshots/modified/frame_0600.png` where indicated.)*

## Bevy version

0.19.1 (wgpu 29.0.4). Reproduced on Windows 11 (Ryzen 5 2600, RTX 2060) on both **Vulkan** and **DX12**.

## What happens

An entity whose `Mesh` **asset** is replaced in place under the same `AssetId` — while none of its **components** change — keeps rendering with the slab offsets it was extracted with. As soon as the `MeshAllocator` hands the mesh a different offset, the entity draws a *neighbour mesh's* vertex data, permanently, until some component change happens to re-extract it.

We found this hole while chasing a rare, permanent corruption in a shipping game (a static sky quad suddenly turning into giant stretched triangles after hours of play — surviving level exit, the main menu and re-entry, healed only by restarting). That incident ultimately traced to a *different* defect in the same family — a ghost bin entry left behind by a despawn during a view-less (minimized) frame, deterministic repro in this repo's `--ghost-bin` mode — but the `Removed`+`Added` extraction hole below is real, standalone, and reproduces on its own: corruption within ~30 frames, 100% of runs.

| bug mode (frame 60) | control mode (frame 600) |
| --- | --- |
| *(attach `bug/frame_0060.png` — two giant magenta triangles, no green anywhere)* | *(attach `modified/frame_0600.png` — the intended small green quad)* |

## Minimal reproduction

Repo: <https://github.com/basedpolymer/bevy-mesh-stale-offset-repro> — `cargo run`, self-verifying (per-capture verdict lines + screenshots), exits by itself after ~11 s. (An earlier, now-outdated single-file version lives in [this gist](https://gist.github.com/basedpolymer/e9cbe950a0a2d461a4e10795ab627c26).)

The scene: entity **A** is a small green quad (unlit, vertex colors), spawned once, **components never written again**, with `NoFrustumCulling` (it plays a sky quad). Every frame:

```rust
// The ONLY thing that ever touches A — its mesh asset, replaced under the same id.
// The entity still holds a strong handle, so the id stays alive and its
// generation is not recycled: this raises `Removed` then `Added`, never `Modified`.
meshes.remove(id);
meshes.insert(id, fresh_quad).unwrap();
```

plus 64 throwaway meshes per frame with the same vertex stride and vertex count (magenta, several times out of scale, parked behind the camera) so the slab free-list keeps reshuffling and A's range doesn't come back at the same offset.

| mode | what changes | result (10/10 captures, both backends) |
| --- | --- | --- |
| *(none)* | `remove` + `insert` same id, `NoFrustumCulling` | **CORRUPTED** from the first capture, never recovers |
| `--modified` | plain `insert` (raises `Modified`) | clean |
| `--culled` | same as bug, without `NoFrustumCulling` | clean |
| `--workaround` | bug + `Mesh3d::set_changed()` after each swap | clean |
| `--dedicated` | bug + `MeshAllocatorSettings { large_threshold: 0 }` | clean |

## Mechanism (0.19.1 sources)

1. `MeshInputUniform.first_vertex_index` / `first_index_index` / `index_count` are snapshots of the mesh's slab range, written by `RenderMeshInstanceGpuBuilder::prepare` (`bevy_pbr/src/render/mesh.rs:1446-1462`) — which only runs for entities queued by `extract_meshes_for_gpu_building`, whose query filter is purely **component**-based: `Or<(Changed<ViewVisibility>, Changed<GlobalTransform>, …, Changed<Mesh3d>, Changed<Aabb>, …)>` (`bevy_pbr/src/render/mesh.rs:1905-1927`). Nothing in `bevy_pbr` mesh extraction reacts to `AssetEvent<Mesh>`.
2. `MeshAllocator` frees and re-allocates the slab range of every extracted mesh — `free_meshes` chains `removed | modified | added` (`bevy_render/src/mesh/allocator.rs:511-515`) — with no reuse guarantee; the TODO at `allocator.rs:503-504` (“Consider explicitly reusing allocations for changed meshes of the same size”) acknowledges this. Extraction order comes from a `HashSet` drain (`bevy_render/src/render_asset.rs:333`), so with same-stride churn in flight the offset actually moves.
3. On the GPU-driven path (`GpuPreprocessingMode::Culling`, the default on capable Vulkan/DX12/Metal hardware), the indirect draw args are assembled **on the GPU from the retained `MeshInputUniform`**: `build_indirect_params.wgsl:130-141` copies `first_vertex_index` into `base_vertex`. Nothing re-validates it against the allocator. (The non-indirect path is immune: `DrawMesh` reads `mesh_allocator.mesh_vertex_slice(...)` fresh at draw time, `mesh.rs:4456-4486`.)

Two systems normally bridge asset changes back to component changes, and **both have a hole**:

- `mark_3d_meshes_as_changed_if_their_assets_changed` (`bevy_mesh/src/components.rs:131-151`) calls `set_changed()` on the `Mesh3d` — but it matches **only `AssetEvent::Modified`** (`components.rs:137`). Replacing an asset via `Assets::remove(id)` + `Assets::insert(id, new)` raises `Removed` then `Added` (`bevy_asset/src/assets.rs:383-397`; `remove` uses `remove_still_alive`, so the id and generation survive while the entity's strong handle exists), and is silently ignored. The `--modified` control proves this half.
- `calculate_bounds` (`bevy_camera/src/visibility/mod.rs:557-592`) happens to heal the `Added` case by accident — it unconditionally rewrites `Aabb` for `Or<(AssetChanged<Mesh3d>, Changed<Mesh3d>)>`, and `AssetChanged` fires on `Added` too — but its query carries `Without<NoFrustumCulling>, Without<NoAutoAabb>`. An entity opted out of frustum culling (sky quads, fullscreen backdrops — precisely the meshes people mutate at runtime) is not covered. The `--culled` control proves this half.

With both bridges out of the way, the uniform goes stale on the first swap and there is no healing path: the input buffer is sparse and retained (`bevy_render/src/batching/gpu_preprocessing.rs:287-402`), and wholesale re-extraction only happens at `RenderStartup` (`mesh.rs:263-266`).

## Suggested fix

The one-line candidate: make `mark_3d_meshes_as_changed_if_their_assets_changed` also match `AssetEvent::Added` — the allocator already frees/re-allocates on `added` (that is exactly the remove-then-reinsert-same-id scenario its own comment at `allocator.rs:506-510` describes), so the bridge should re-extract on it too. For genuinely new ids no entity references yet, the extra match is a no-op.

For contrast: `Modified` is covered three times over, independently (the bridge; `calculate_bounds`; and the specialization re-queue, since `check_entities_needing_specialization` uses `AssetChanged<Mesh3d>`, `bevy_pbr/src/material.rs:836-847`). `Added` on a `NoFrustumCulling` entity is covered zero times.

Independently, implementing the allocator TODO (preferring the just-freed range for a re-extracted mesh of the same size) would shrink the hazard class, but only the event fix closes it.

## Notes

- Onset: A's quad disappears on the very first frames (stale offset pointing at not-yet-reused slab space → degenerate triangles), and the giant triangles appear once a churn mesh lands in A's old range — frame ~30 at 60 fps in the repro. The triangles change shape frame to frame as the offset keeps moving.
- DX12 caveat for anyone re-running: pipeline compilation took ~400 frames on our machine, so nothing at all renders before that point on either mode; the verdict is meaningful only after warm-up.
- Checked 2026-08-18: the bridge on `main` still matches only `AssetEvent::Modified` (#25019 merely parallelized the system), so this is still live.
- Our original in-production sighting predates this analysis and went through the `Modified` path. We have since traced it the rest of the way: `Modified` turns out to be covered three times over (see above), so that incident was **not** this bug — the evidence points at a sibling defect in the sparse upload of the `MeshInputUniform` buffer (`AtomicSparseBufferVec::prepare_sparse_upload` clears the dirty bits at staging time, `sparse_buffer_vec.rs:779`, while `update_sparse_buffers` can still early-out and silently drop the upload, `:227-231`/`:235-240`/`:876-886`), which we are filing separately. The repro above is deliberately restricted to the `Removed`+`Added` hole, which we can prove from the 0.19.1 sources and reproduce deterministically.
