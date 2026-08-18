# Proposed fix for Bug D — round up large-object slab buffer sizes to `COPY_BUFFER_ALIGNMENT`

Fixes the defect in
[`../reports/bug-d-unaligned-slab-buffer.md`](../reports/bug-d-unaligned-slab-buffer.md).
Verified against `main` at `b9182578165b6a7d9a2bcf62c727d616c7ccc96a`:
`crates/bevy_render/src/slab_allocator.rs:1056` (`size: len as u64`),
`:1058` (`mapped_at_creation: true`), `:1061`
(`get_mapped_range_mut().unwrap()`). The differences from 0.19.1 are
cosmetic for this bug (`main` ORs the usages before the descriptor, and
`get_mapped_range_mut` now returns a `Result` that is unwrapped).

## The change

Mirror the general-slab arm, which already rounds with the comment "round
up size to a multiple of the slot size to satisfy wgpu alignment
requirements":

```diff
                 let buffer = render_device.create_buffer(&BufferDescriptor {
                     label: Some(&format!(
                         "large {} slab {} ({}buffer)",
                         I::label(),
                         slab_id,
                         buffer_usages_to_str(buffer_usages)
                     )),
-                    size: len as u64,
+                    // `mapped_at_creation: true` requires the size to be a
+                    // multiple of `COPY_BUFFER_ALIGNMENT`; the general slab
+                    // arm above already rounds for the same reason.
+                    size: (len as u64).next_multiple_of(COPY_BUFFER_ALIGNMENT),
                     usage: buffer_usages | BufferUsages::COPY_DST,
                     mapped_at_creation: true,
                 });
```

(`COPY_BUFFER_ALIGNMENT` = 4, re-exported by wgpu; take the `usage` line as
it currently reads on `main`.)

## Why it is correct

- wgpu requires `size % COPY_BUFFER_ALIGNMENT == 0` whenever
  `mapped_at_creation` is set
  (`wgpu-core-29.0.4/src/device/resource.rs:1063-1066`); today
  `Device::create_buffer` fails validation and the very next line panics.
- The mapped range is already filled through `slice.slice(..len)`, so the
  padding bytes are never written or read: draw ranges come from the mesh's
  index count, not from the buffer size. `mapped_at_creation` zero-fills
  the buffer, so the padding contents are defined.
- Bevy fixed this same arithmetic in 2021
  ([#2124](https://github.com/bevyengine/bevy/issues/2124),
  [#156](https://github.com/bevyengine/bevy/issues/156)) at the wgpu helper
  level; this path bypasses that fix by calling `create_buffer` directly.

## Testing

- Unit test shape: allocate a 6-byte element (any `len % 4 != 0`) through
  the large-object path; without the fix `create_buffer` fails validation,
  with it the allocation succeeds.
- Manual: `cargo run --bin unaligned` in this repo — panics without the
  patch (stock settings, frame 2), clean with it; its U32 sibling (the main
  binary's `--dedicated` mode) behaves identically before and after.

## Migration / release note

None — no API change. Large-object slab buffers may be up to 3 bytes
larger than the element data; behavior is otherwise identical.
