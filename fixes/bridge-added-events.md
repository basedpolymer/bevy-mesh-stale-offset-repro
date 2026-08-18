# Proposed fix for Bug A — bridge `AssetEvent::Added` too (2D + 3D)

Fixes the defect in
[`../reports/bug-a-stale-mesh-offset.md`](../reports/bug-a-stale-mesh-offset.md).
Verified against `main` at `b9182578165b6a7d9a2bcf62c727d616c7ccc96a`;
both twin functions live in `crates/bevy_mesh/src/components.rs` —
`mark_2d_meshes_as_changed_if_their_assets_changed` at `:136` and
`mark_3d_meshes_as_changed_if_their_assets_changed` at `:165`.

## The change

```diff
     for mesh_asset_event in mesh_asset_events.read() {
-        if let AssetEvent::Modified { id } = mesh_asset_event {
+        if let AssetEvent::Modified { id } | AssetEvent::Added { id } = mesh_asset_event {
             changed_meshes.insert(*id);
         }
     }
```

applied to **both** bridge functions.

## Why it is correct

- `Assets::remove(id)` + `Assets::insert(id, new)` — replacing an asset
  under the same id while an entity holds a strong handle — raises
  `Removed` then `Added`, never `Modified`. The current bridges ignore that
  event shape entirely, so the entity is never re-extracted and its
  retained `MeshInputUniform` keeps the old slab range (see the report for
  the full mechanism and the deterministic repro).
- The allocator already treats this case correctly: `free_meshes` drains
  `removed | modified | added`, and the comment added by
  [#25259](https://github.com/bevyengine/bevy/pull/25259)
  (`allocator.rs:636-639` on `main`) explicitly documents the
  remove-then-reinsert event shape. Only the component bridge was never
  wired to it. If the allocator can move the range on `added`, extraction
  must rerun on `added`.
- For a genuinely new id that no entity references yet — the common
  first-load case — the extra arm inserts the id into the local set and the
  component loop matches nothing: no behavior change. For a referenced id
  it produces exactly the missing `set_changed()`.
- Coverage asymmetry today: `Modified` is independently covered three times
  (this bridge, `calculate_bounds` via `AssetChanged`, and the
  specialization re-queue); `Added` on an entity with
  `NoFrustumCulling`/`NoAutoAabb` is covered zero times. That asymmetry is
  the bug.

## Testing

- Regression test shape: tick a world with a `Mesh3d` entity past its
  initial `Changed` state; `remove(id)` + `insert(id, new)`; pump
  `AssetEvent<Mesh>`; run the bridge; assert `Changed<Mesh3d>` matches the
  entity. Fails without the fix, passes with it. (Same shape for 2D.)
- Manual: this repo's default mode — corrupted without the patch (10/10
  captures), clean with it (the `--workaround` control simulates this exact
  `set_changed()` from app code).

## Migration / release note

None — no API change. Entities whose mesh asset is replaced under the same
id are now re-extracted (the correct behavior); no extra cost outside that
pattern.
