# Six bevy 0.19.1 rendering defects, with deterministic reproductions

This repository is a self-contained bug dossier. It grew out of chasing one
permanent rendering corruption in our game (giant flat triangles drawn
across the screen, surviving scene changes, healed only by restart) and
ended up isolating six distinct defects in bevy's renderer, five of them
with deterministic, self-verifying reproductions in this repo. Everything
was re-verified against bevy `main` at
`b9182578165b6a7d9a2bcf62c727d616c7ccc96a` (2026-08-18), and bug F against
`edfb9ac73fd3d28bb501f26cf80325191db1fb19` (2026-08-23): **all six are
still present** (pinned permalinks in each report), and none of them has an
existing upstream issue
([duplicate search](reports/upstream-state-2026-08-18.md)).

| bug | in one line | severity (suggested) | repro | report | proposed fix |
| --- | --- | --- | --- | --- | --- |
| **A** | Replacing a `Mesh` asset under the same `AssetId` (`remove` + `insert`) never re-extracts the entity — it permanently renders another mesh's vertices | medium | `cargo run` | [bug-a-stale-mesh-offset](reports/bug-a-stale-mesh-offset.md) | [one line, 2D+3D](fixes/bridge-added-events.md) |
| **B** | A one-frame `ViewVisibility`/`VisibleEntities` desync freezes a stale `InputUniformIndex` into a retained bin forever | high (family) | `cargo run -- --bin-stale` | [bugs-b-c-retained-bin-entries](reports/bugs-b-c-retained-bin-entries.md) | directions in the report |
| **C** | A despawn during a view-less frame (**minimized window**) leaves a permanent ghost bin entry — it draws through a stranger's uniform, or blacks out its whole batch set | high | `cargo run -- --ghost-bin` | [bugs-b-c-retained-bin-entries](reports/bugs-b-c-retained-bin-entries.md) | directions in the report |
| **D** | The `SlabAllocator` large-object path creates its dedicated buffer unaligned under `mapped_at_creation: true` — any odd-triangle-count U16 mesh on that path panics, stock settings included | high | `cargo run --bin unaligned` | [bug-d-unaligned-slab-buffer](reports/bug-d-unaligned-slab-buffer.md) | [one line](fixes/slab-large-object-alignment.md) |
| **E** | Re-inserting the `Camera` component kills the process two frames later (frozen view → zero-sized cluster texture → wgpu validation) | high | `cargo run -- --frozen-view` | [bug-e-camera-reinsert-crash](reports/bug-e-camera-reinsert-crash.md) | directions in the report |
| **F** | The same despawn in a retained **sorted** phase: the ghost keeps the `batch_range` of the batch it used to lead, and `render_range`'s stride swallows the live translucent items behind it | high | `cargo run -- --ghost-sorted` | [bug-f-sorted-phase-ghost](reports/bug-f-sorted-phase-ghost.md) | directions in the report |

Bugs C and F are the two that bit us in production, in the same game and the
same way. The real in-game capture we have is bug C's, in
[`evidence/production/`](evidence/production/), with the story in the B/C
report; bug F showed up later as translucent overlays that were simply never
drawn, and has no capture of its own. Another page,
[further-findings](reports/further-findings.md), collects source-level
analyses that have **no** standalone repro (lost sparse-upload scatters, a
re-extraction leak, a `mesh_index` election race, missing
`CheckChangeTicks` observers), and
[notes-issue-25276](reports/notes-issue-25276.md) adds three verified data
points to the existing upstream issue
[#25276](https://github.com/bevyengine/bevy/issues/25276).

## Running the reproductions

Each run of the main binary opens an 800x600 window for ~11 s, writes
`screenshots/<mode>/frame_NNNN.png` every 60 frames, prints a verdict per
capture and a `SUMMARY:` line, and exits by itself. A passive probe
(`probe_bins`) compares the `InputUniformIndex` cached in each readable bin
against the live one in `RenderMeshInstances` and prints `BIN-STALE` /
`BIN-ORPHAN` lines plus a `PROBE-SUMMARY:`. The default GPU path here is
multidraw, whose cached indices are not publicly readable — pass
`--no-indirect` when you want the probe's verdict and not just the pixels.
A second probe (`probe_sorted`) does the same job for the retained
`Transparent3d` phase, replaying what `render_range` is about to do with its
items; `SortedRenderPhase::items` is `pub`, so that one has no multidraw
blind spot and prints `SORTED-GHOST` / `SORTED-SWALLOWED` lines plus a
`SORTED-SUMMARY:` on every path.

```sh
# Bug A + controls
cargo run                     # BUG: giant magenta triangles instead of a green quad
cargo run -- --modified       # control: mutation raises `Modified` instead -> clean
cargo run -- --culled         # control: same as BUG without NoFrustumCulling -> clean
cargo run -- --workaround     # mitigation: Mesh3d::set_changed() after each swap -> clean
cargo run -- --dedicated      # mitigation: large_threshold: 0 -> clean (but see Bug D)

# Bug B + controls
cargo run -- --bin-stale                 # BUG: the quad vanishes for good after frame ~122
cargo run -- --bin-stale --no-indirect   # same, with the bin cache readable by the probe
cargo run -- --bin-stale --unbatchable   # control: fresh index lookup -> clean
cargo run -- --bin-stale --mutate-target # control: per-frame Modified re-queues -> clean

# Bug C + controls
cargo run -- --ghost-bin                 # BUG: the whole screen goes black (captures 180+)
cargo run -- --ghost-bin --no-indirect   # tiles vanish, sky survives; probe prints BIN-ORPHAN
cargo run -- --ghost-bin --no-freeze     # control: view present, the despawn dequeues -> clean
cargo run -- --ghost-bin --late-victim   # control: despawn one frame after the window -> clean
cargo run -- --ghost-bin --inactive      # control: is_active=false drops the phase too -> clean

# Bug F + controls
cargo run -- --ghost-sorted              # BUG: the translucent veil is never drawn (captures 180+)
cargo run -- --ghost-sorted --no-freeze  # control: view present, the despawn dequeues -> clean
cargo run -- --ghost-sorted --single     # control: length-1 ghost, the stride is harmless -> clean

# Bug E
cargo run -- --frozen-view               # crashes ~2 frames after the Camera re-insert
                                         # (note: exits with code 0 via bevy's error handler)

# Bug D (own binary, since it kills the process at frame 2)
cargo run --bin unaligned                     # stock settings, 44 739 243 triangles
cargo run --bin unaligned -- --zero-threshold # same crash the cheap way: large_threshold = 0
```

The full mode-by-mode expectations live in the module docs of
[`src/main.rs`](src/main.rs) and [`src/bin/unaligned.rs`](src/bin/unaligned.rs).

## Supporting documents

- [`reports/validation-2026-08-18.md`](reports/validation-2026-08-18.md) —
  a fresh, end-to-end validation run of all 15 modes at the current commit:
  verbatim verdict lines, probe summaries, timelines, and the deviations
  worth knowing before re-running. Its last section, dated 2026-08-23, adds
  the three `--ghost-sorted` modes (bug F) in the same form.
- [`reports/upstream-state-2026-08-18.md`](reports/upstream-state-2026-08-18.md)
  — duplicate search (none found, queries listed), the state of every
  defect on `main` with permalinks, related issues/PRs verified one by one,
  and the threshold math behind Bug D.
- [`evidence/`](evidence/) — curated screenshots (including the real
  production capture) and the raw logs of the validation runs.
  `screenshots/` is regenerated by every run and gitignored.
- [`fixes/`](fixes/) — the two one-line patches we propose, with reasoning
  and test shapes.

## Provenance

Parts of this investigation and of the repro code were written with AI
assistance (Claude), under human direction and review; every cited
mechanism was checked against the 0.19.1 sources and all repro runs
happened on the real hardware below.

## Verified on

Windows 11 Pro (26200), Ryzen 5 2600, NVIDIA RTX 2060 (driver 610.88),
bevy 0.19.1 (pinned `=0.19.1`).

* **Vulkan** (bevy's default pick here): as described throughout.
* **DX12** (`WGPU_BACKEND=dx12`): same results. Pipeline compilation takes
  ~400 frames on this backend, so *nothing* is drawn before then — in the
  control modes the green quad simply appears late, and in the bug modes
  the corruption appears at the same point.
