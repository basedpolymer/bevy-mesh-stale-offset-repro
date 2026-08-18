# Stale `first_vertex_index` after replacing a `Mesh` asset (bevy 0.19.1)

An entity whose `Mesh` **asset** is replaced under the same `AssetId` — and whose
components never change — keeps the slab offsets it was extracted with. Once the
`MeshAllocator` hands its mesh a different offset, the entity draws a *neighbour
mesh's* vertices, permanently.

Run it:

```sh
cargo run                # BUG:  giant magenta triangles instead of a green quad
cargo run -- --modified  # control: mutation raises `Modified` instead
cargo run -- --culled    # control: same as BUG but without `NoFrustumCulling`
cargo run -- --workaround   # fix (a): `Mesh3d::set_changed()` after each swap
cargo run -- --dedicated    # fix (b): `MeshAllocatorSettings { large_threshold: 0 }`
```

A second, unrelated bug found while investigating is reproduced here too — a
stale `InputUniformIndex` retained inside a `RenderBin` after a one-frame
`ViewVisibility`/`VisibleEntities` desync (see `SIBLING-ISSUES.md` §1 and the
module docs of `src/main.rs`):

```sh
cargo run -- --bin-stale                 # BUG B: the quad vanishes for good after frame ~122
cargo run -- --bin-stale --no-indirect   # same, with the bin cache readable by the probe
cargo run -- --bin-stale --unbatchable   # control: fresh index lookup, clean
cargo run -- --bin-stale --mutate-target # control: per-frame Modified re-queues the bin, clean
```

The third bug is the one that bit us in production — a **ghost bin entry**.
Despawn an entity during a frame where the camera's target size is zero (the
exact branch a **minimized window** takes in `extract_cameras`) and nothing
ever dequeues it: `queue_material_meshes` iterates views and there is none,
the removal record is wiped next frame, and no sweep of bins against
`RenderMeshInstances` exists. The entry is permanent; once a respawn pops the
dead entity's uniform slot off the LIFO free list, the ghost draws through a
*live stranger's* uniform. Worse: on the multidraw path the ghost can be the
batch set's **representative** entity, `DrawMesh` returns `Skip`, and one dead
entity kills the whole batch set's draw call (see `src/main.rs` module docs,
Bug C):

```sh
cargo run -- --ghost-bin                 # BUG C: the whole screen goes black after frame ~122
cargo run -- --ghost-bin --no-indirect   # tiles vanish, sky survives; probe prints BIN-ORPHAN
cargo run -- --ghost-bin --no-freeze     # control: view present, the despawn dequeues -> clean
cargo run -- --ghost-bin --late-victim   # control: despawn one frame after the window -> clean
cargo run -- --ghost-bin --inactive      # control: is_active=false drops the phase too -> clean
cargo run -- --frozen-view               # bonus: the no-`else` branch of extract_cameras does
                                         #        not freeze the view - it CRASHES the app
                                         #        (0-sized cluster texture, wgpu validation)
```

Every mode also runs a passive probe (`probe_bins`) that compares the
`InputUniformIndex` cached in each batchable bin against the live one in
`RenderMeshInstances` and prints `BIN-STALE` / `BIN-ORPHAN` lines plus a final
`PROBE-SUMMARY:`. The default GPU path here is multidraw, whose cached indices
are not publicly readable — pass `--no-indirect` when you want the probe's
verdict and not just the pixels. `SIBLING-ISSUES.md` also documents a third
finding (sparse `MeshInputUniform` upload losing pages, mechanism-proven, no
standalone repro yet).

## Bug D — unaligned dedicated buffer (separate binary)

The fourth bug is a hard crash, and it lives in its own binary because it kills
the process in the first frames rather than corrupting pixels. The
`SlabAllocator` large-object path creates its dedicated buffer with a **raw
`size: len`** under `mapped_at_creation: true`
(`bevy_render-0.19.1/src/slab_allocator.rs:1014-1037`), while the general-slab
path right above it rounds the write up to the slot size "to satisfy wgpu
alignment requirements" (`:992-1006`). A U16 index buffer has a byte length of
`2 x index_count`, which is `= 2 (mod 4)` for every **odd** index count — i.e.
for every triangle list with an odd triangle count. wgpu rejects that outright.

```sh
cargo run --bin unaligned                     # BUG D: stock settings, 44 739 243 triangles
cargo run --bin unaligned -- --zero-threshold # same crash the cheap way: large_threshold = 0
```

The default mode changes **no setting at all**: `large_threshold` defaults to
256 MiB (`slab_allocator.rs:187`) and the allocator takes the large-object path
as soon as `ceil(index_count / 2) * 4 >= 256 MiB`, so `134 217 729` indices
(odd, and `3 x 44 739 243`) over three vertices is the whole recipe — index
values may repeat, so the vertex buffer stays tiny. `--zero-threshold` is the
one-triangle variant, and it is how we bisected this in a shipping game.

Both modes die in frame 2 on this machine, at mesh-upload time, before anything
is drawn (full logs in `drafts/logs/`):

```text
ERROR bevy_render::error_handler: Caught rendering error: Validation Error
Caused by:
  In Device::create_buffer, label = 'large mesh slab 3 (index buffer)'
    Buffers that are mapped at creation have to be aligned to `COPY_BUFFER_ALIGNMENT`

thread 'main' panicked at wgpu-29.0.4/src/backend/wgpu_core.rs:2253:18:
Error in Buffer::get_mapped_range: Validation Error
Caused by:
  Buffer with 'large mesh slab 3 (index buffer)' label is invalid
```

Note that the `--dedicated` control of the main binary sets the very same
`large_threshold: 0` and stays clean — because its quad uses `Indices::U32`.
Bevy has been here before: #2124 and #156 are the 2021 form of the same
arithmetic, fixed then at the wgpu level.

Each run of the **main** binary opens an 800x600 window for ~11 s, writes
`screenshots/<mode>/frame_NNNN.png` every 60 frames, prints a verdict per
capture, and exits by itself.

## Scene

* Entity **A**: a 2x2 green quad at the origin, unlit `StandardMaterial` with
  white base colour so what you see is the vertex colour that lives in the slab.
  Spawned once; **no component of A is ever written again**.
* Every frame A's mesh asset is replaced with an identical quad (only the green
  brightness cycles).
* Every frame 64 throwaway meshes are created and destroyed. They use the same
  vertex stride (same slab) and the same vertex count (they fit exactly in the
  range A just freed), and they are several times out of scale and magenta.
  Their entities sit 5000 units behind the camera, so the churn geometry is never
  legitimately visible.

## What goes wrong

1. `MeshInputUniform::first_vertex_index` / `first_index_index` are snapshots of
   the mesh's slab range, written by `RenderMeshInstanceGpuBuilder::prepare`.
   That only runs for entities queued by `extract_meshes_for_gpu_building`, whose
   query is filtered on `Changed<...>` of **components** — `Mesh3d`,
   `GlobalTransform`, `ViewVisibility`, `Aabb`, ... It never looks at
   `AssetEvent<Mesh>`. (`bevy_pbr/src/render/mesh.rs:1901`)
2. `MeshAllocator::free_meshes` frees the range of every mesh in
   `removed | modified | added` and `allocate_meshes` re-allocates it. The
   extraction order comes from a `HashSet` drain, so the offsets handed out
   change from frame to frame. (`bevy_render/src/mesh/allocator.rs:500`,
   `render_asset.rs:333`)
3. The GPU builds the indirect draw args from whatever the uniform still says.

Two systems normally hide this, and both have to be stepped around:

* `mark_3d_meshes_as_changed_if_their_assets_changed`
  (`bevy_mesh/src/components.rs:131`) calls `set_changed()` on every `Mesh3d`
  whose asset raised **`AssetEvent::Modified`**. The ordinary `Assets::get_mut`
  mutation is therefore safe. Replacing the asset with `remove(id)` +
  `insert(id, new)` raises **`Removed` then `Added`** (`assets.rs:383`) — the id
  stays alive because the entity still holds a strong handle — and that system
  ignores both. `--modified` is the control that proves this half.
* `calculate_bounds` (`bevy_camera/src/visibility/mod.rs:557`) unconditionally
  rewrites `Aabb` for `Or<(AssetChanged<Mesh3d>, Changed<Mesh3d>)>`, and
  `AssetChanged` *does* fire on `Added`. That write marks `Aabb` changed and
  re-extracts the entity by accident. But its query carries
  `Without<NoFrustumCulling>`, so an entity opted out of frustum culling — a sky
  quad, a fullscreen backdrop, which is how we hit this in a shipping game — is
  not covered. `--culled` is the control that proves this half.

## What you see, and how fast

* The green quad is **gone from the very first frames** — A's stale offset points
  into slab space that no live mesh occupies yet, so the triangles are degenerate.
* Within roughly **half a second** (frame ~30 at 60 fps) A lands on a churn mesh's
  vertices and the window fills with two giant stretched magenta triangles.
* It never recovers. Every later capture is corrupted, with the triangles
  changing shape frame to frame as the offset keeps moving.

The four control modes stay a clean, centred green quad for the whole run.

The per-capture verdict counts A's green in the central 20%x20% box and magenta
anywhere:

```
frame 60: center_green=0.0% magenta_px=430934 -> CORRUPTED    # no flag
frame 60: center_green=100.0% magenta_px=0 -> OK              # any control mode
```

## Provenance

Parts of this investigation and of the repro code were written with AI
assistance (Claude), under human direction and review; every cited mechanism
was checked against the 0.19.1 sources and all repro runs happened on the real
hardware below.

## Verified on

Windows 11 Pro (26200), Ryzen 5 2600, NVIDIA RTX 2060 (driver 610.88), bevy 0.19.1.

* **Vulkan** (bevy's default pick here): as described above.
* **DX12** (`WGPU_BACKEND=dx12`): same result. Note that pipeline compilation
  takes ~400 frames on this backend, so *nothing* is drawn before then — in the
  control modes the green quad simply appears late, and in the bug mode the
  magenta triangles appear at the same point.
