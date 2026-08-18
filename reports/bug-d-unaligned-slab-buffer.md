# Bug D — `SlabAllocator` large-object path creates its dedicated buffer with an unaligned size under `mapped_at_creation: true`

Any U16 index buffer with an odd triangle count on that path panics —
stock settings included. Suggested severity: **high** — deterministic
crash, data-shaped trigger, one-line fix
([`../fixes/slab-large-object-alignment.md`](../fixes/slab-large-object-alignment.md)).

## Bevy version and features

0.19.1 (wgpu 29.0.4), default features. Still present on `main` at
`b9182578165b6a7d9a2bcf62c727d616c7ccc96a`:
`crates/bevy_render/src/slab_allocator.rs:1056` (`size: len as u64` raw,
`mapped_at_creation: true` at `:1058`, `get_mapped_range_mut().unwrap()` at
`:1061`) —
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/slab_allocator.rs#L1056>.

## Relevant system information

Windows 11 Pro (26200), Ryzen 5 2600, Vulkan (`AdapterInfo` in
[`validation-2026-08-18.md`](validation-2026-08-18.md)). Device limits
printed by the repro: `max_buffer_size=1099511627776`, so the buffer-size
limit check — which wgpu runs *before* the alignment check — is not what
fires here.

## What you did

Spawned a triangle-list mesh with `Indices::U16` and an odd triangle count,
large enough for the index data to take the allocator's large-object path.
Deterministic reproduction, in this repo: `cargo run --bin unaligned` —
**stock `MeshAllocatorSettings`, nothing tuned**: 44 739 243 triangles over
three vertices (index values repeat), so the index buffer is
268 435 458 bytes ≡ 2 (mod 4), just above the default `large_threshold` of
256 MiB. A second mode, `cargo run --bin unaligned -- --zero-threshold`,
hits the same line with a single triangle and `large_threshold: 0` (a
public, documented setting).

## What went wrong

Expected: the mesh uploads. Actual: both modes panic **at frame 2**, before
anything is drawn (full logs:
[`../evidence/logs/unaligned.log`](../evidence/logs/unaligned.log),
[`../evidence/logs/unaligned-zero-threshold.log`](../evidence/logs/unaligned-zero-threshold.log)):

```text
ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In Device::create_buffer, label = 'large mesh slab 3 (index buffer)'
    Buffers that are mapped at creation have to be aligned to `COPY_BUFFER_ALIGNMENT`

thread 'main' (23060) panicked at wgpu-29.0.4\src\backend\wgpu_core.rs:2253:18:
Error in Buffer::get_mapped_range: Validation Error

Caused by:
  Buffer with 'large mesh slab 3 (index buffer)' label is invalid
```

Mechanism: in `SlabAllocator::copy_element_data`, the **general** slab arm
rounds its write size up, with a comment saying why — "round up size to a
multiple of the slot size to satisfy wgpu alignment requirements"
(0.19.1 `slab_allocator.rs:994-996`). The **large-object** arm does not: it
creates the dedicated buffer with `size: len as u64` raw and
`mapped_at_creation: true` (0.19.1 `:1019-1029`). wgpu rejects that
combination whenever `size` is not a multiple of `COPY_BUFFER_ALIGNMENT`
(4) (`wgpu-core-29.0.4/src/device/resource.rs:1063-1066`), the buffer comes
back invalid, and the very next line — `get_mapped_range_mut()` — panics.

Why U16 indices specifically: slots are always 4 bytes
(`ElementLayout::new`, `mesh/allocator.rs:531-545`), vertex data and U32
indices are naturally 4-aligned, but U16 index data is `2 × index_count`
bytes — ≡ 2 (mod 4) exactly when the index count is odd, i.e. when a
triangle list has an odd triangle count. `len` reaches the allocator
unpadded (`copy_mesh_index_data` passes `index_data.len()`,
`allocator.rs:453-471`; `get_index_buffer_bytes` is a plain `cast_slice`).

Threshold math (why stock settings are enough): the large path is taken
when `ceil(index_count/2) * 4 >= min(large_threshold, max_slab_size)` =
256 MiB, i.e. `index_count >= 134 217 727`; the repro uses 134 217 729
(= 3 × 44 739 243, odd triangle count). Anything above the threshold with
an odd triangle count crashes — the parity of an asset's triangle count is
the trigger.

## Additional information

- Bevy fixed this exact arithmetic twice in 2021:
  [#2124](https://github.com/bevyengine/bevy/issues/2124) ("Panic when
  using odd number of `Indices::U16`s (buffer range size must be multiple
  of 4)") and [#156](https://github.com/bevyengine/bevy/issues/156)
  (odd-U16 glTF, names `COPY_BUFFER_ALIGNMENT` and `mapped_at_creation`
  explicitly) — the fix landed at the wgpu helper level. The
  `SlabAllocator` large-object path bypasses it by calling `create_buffer`
  itself.
- Useful contrast in this repo: the main binary's `--dedicated` control
  mode sets the very same `large_threshold: 0` and stays clean — because
  its quad indexes in **U32**. The bug is not "dedicated buffers are
  broken", it is "the dedicated path skips the rounding the general path
  does".
- How we found it: in our game we enabled `large_threshold: 0` (legitimate
  mitigation for Bug A — a dedicated buffer's offset is always 0) and the
  game panicked at the menu on its first odd-triangle U16 mesh
  (`large mesh slab 39 (index buffer)`); confirmed by bisection.
- Suggested one-line fix, mirroring the sibling arm
  ([`../fixes/slab-large-object-alignment.md`](../fixes/slab-large-object-alignment.md)):

  ```rust
  size: (len as u64).next_multiple_of(COPY_BUFFER_ALIGNMENT),
  ```

  The mapped slice is already filled through `slice.slice(..len)`, so the
  padding bytes are never written or read (the draw range comes from the
  mesh's index count, not the buffer size).

Severity argument: deterministic crash, data-shaped trigger (the parity of
an asset's triangle count), reachable with stock settings for large meshes
and via a public documented setting for any mesh; no clean app-side
workaround short of padding all index buffers to a multiple of 4 yourself.
