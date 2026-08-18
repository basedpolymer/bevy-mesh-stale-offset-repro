# Notes on bevyengine/bevy#25276 — the wrong-sort-key binary search is worse than reported

[#25276](https://github.com/bevyengine/bevy/issues/25276)
(`RenderVisibleEntitiesClass::entity_pair_is_visible binary-searches with
the wrong sort key`, open, created 2026-08-03, a 0.19 regression from
#22966) is the closest existing upstream report to a *natural* trigger of
the Bug B desync in
[`bugs-b-c-retained-bin-entries.md`](bugs-b-c-retained-bin-entries.md).
While investigating that family we re-verified #25276's mechanism on `main`
(`b9182578165b6a7d9a2bcf62c727d616c7ccc96a`) and can add three data points.
These are source-level findings — this repo has no standalone reproduction
for them (the upstream issue already carries a failing test by its author).

1. **The doc comment that makes this look benign is wrong.**
   `visibility/mod.rs` claims the render entity in these pairs is "always
   `Entity::PLACEHOLDER`" for 3D meshes — but `extract_cameras` records the
   real `RenderEntity` and only falls back to `PLACEHOLDER` when the
   mapping fails
   (<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L590>).
   So the wrong sort key really is live for the `Mesh3d` visibility class,
   not just in theory.
2. **The false negatives don't only drop pending *specializations*** — they
   also hit `iter_to_dequeue` and the pending re-queues, so entries can be
   lost on the removal side too.
3. **The failure rate scales with entity churn**: render-entity generations
   are what make the `(Entity, MainEntity)` tuple order diverge from the
   `MainEntity`-only sort, and generations churn exactly under
   spawn/despawn load. Practical symptom: entities that never appear
   (stuck unspecialized), worst in scenes that respawn a lot.

The fix suggested in #25276's description (`binary_search_by_key` on
`MainEntity`, then verify the render entity matches) looks right to us. For
triage context: the same "cached index / cached list never revalidated"
family produces *permanent* corruption — see
[`bugs-b-c-retained-bin-entries.md`](bugs-b-c-retained-bin-entries.md),
which has a deterministic repro in this repo.
