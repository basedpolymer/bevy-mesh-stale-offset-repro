# Further findings — source-level analyses, no standalone repro

Everything on this page was proven by reading the sources (0.19.1 **and**
`main` at `b9182578165b6a7d9a2bcf62c727d616c7ccc96a`, checked 2026-08-18),
but has **no deterministic reproduction in this repo** — unlike bugs
A/B/C/D/E. Treat these as leads with line-level evidence, not as
repro-confirmed defects.

## 1. Sparse `MeshInputUniform` upload: dirty state cleared at staging, scatter can early-out and silently drop the work

Still present on `main`, where the file was rewritten since 0.19.1
(per-element dirty bits + a summary word instead of 256-element pages) —
`main` references:

- `prepare_sparse_upload` (`sparse_buffer_vec.rs:670`) clears the dirty
  state **at staging time**, before anything is submitted:
  `atomic_dirty_word.store(0, …)` at `:709`,
  `atomic_summary_word.store(0, …)` at `:713`
  (<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/render_resource/sparse_buffer_vec.rs#L709>).
- `update_sparse_buffers` (`:188`) still has two early-outs that drop the
  staged work with no re-marking: compute pipeline not ready → `return`
  (`:199-203`, loses *every* job of the frame); bind group missing →
  `continue` (`:219-224`, loses that buffer).
- `prepare_to_populate_buffers` then drains the staging buffers
  unconditionally (`:761-763`) — nothing re-marks.

Consequence: the CPU believes the data is clean while the GPU keeps the old
uniform contents (`first_vertex_index` included) until the *next* CPU write
to the affected element. Transient (heals at the next mutation), but one
lost scatter can corrupt every affected uniform for seconds. The path was
introduced by [#23242](https://github.com/bevyengine/bevy/pull/23242).

**Fix direction**: clear the dirty state only after submission, or re-mark
on every early-out. **Why no repro**: "pipeline not ready" after warm-up is
not forceable from app code, and the natural window (first frames) renders
nothing anyway. Instrumenting the early-outs with counters would size the
real-world frequency.

## 2. Re-extraction leak on despawn

Byte-identical on `main`: an entity despawned while listed in
`meshes_to_reextract_next_frame` is neither removed (the guard
`&& !meshes_to_reextract_next_frame.contains(&entity)`,
`crates/bevy_pbr/src/render/mesh.rs:2107` —
<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_pbr/src/render/mesh.rs#L2107>)
nor re-extracted (`all_meshes_query.get` fails for a dead entity, `:2089`)
— its instance entry and uniform slot leak for good. Memory only, no
visual consequence.

## 3. No `CheckChangeTicks` observers in bevy_asset / bevy_pbr tick holders

Long-lived tick holders on the asset/pbr side do not subscribe to
`CheckChangeTicks`; after 2^32 ticks (roughly 2-4 h of real time at high
frame rates) the wrap arithmetic can produce **false positives** in
`AssetChanged` (over-detection: wasted work, not corruption), plus a dead
tick in the prepass cache. Hygiene-level.

## 4. `unpack_bins` / `mesh_preprocess` `mesh_index` election race

The adjacency test runs over an array documented as *not* grouped by bin;
last writer wins, so one bad index can impose its geometry on a whole bin.
This is the amplifier that turns a single wrong index (bugs A/B/C) into a
bin-wide corruption. A GPU-side race is very hard to reproduce
deterministically, which is why it stays on this page. Adjacent, already
merged on `main` (not in 0.19.1):
[#24971](https://github.com/bevyengine/bevy/pull/24971) (each invocation of
the indirect-parameters building shader now writes only its own batch
range) and [#24984](https://github.com/bevyengine/bevy/pull/24984).

## Fixed on `main` already (0.19.1 only — not worth filing)

`AtomicSparseBufferVec::grow` under-marking (0.19.1
`sparse_buffer_vec.rs:635-647`: the partial word was skipped when
`old_final_page % 64 == 0`, and the new page count was not rounded up) is
gone on `main`: `grow` delegates to `set_dirty_bits_for_vector_growth`
(`:801`), which handles the boundary case and uses `div_ceil`.
