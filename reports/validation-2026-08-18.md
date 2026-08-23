# Repro validation run — 2026-08-18

Fresh, end-to-end execution of every mode of this repository at the current
commit. Every line quoted below is copied verbatim
from the logs in `../evidence/logs/<mode>.log`, which are the raw stdout+stderr of
the runs described here.

## What was validated

| item | value |
| --- | --- |
| Commit | `0b1c187e9efc9d9559ff56d0f94ca8eb53e6788b` (`0b1c187`, "docs: ghost-bin is the production incident; correct the old attributions") |
| Working tree | clean |
| Bevy | 0.19.1 (pinned `bevy = "=0.19.1"` in `Cargo.toml`) |
| Build profile | `dev` (`cargo run`), with `[profile.dev.package."*"] opt-level = 2` |
| OS | Windows 11 Pro, kernel 26200 |
| CPU | AMD Ryzen 5 2600 Six-Core, 6 cores, 31.9 GiB RAM |
| GPU | NVIDIA GeForce RTX 2060 (DiscreteGpu), driver `610.88` |
| Backend | **Vulkan** (bevy's default pick on this machine) |
| Capabilities reported | "GPU clustering is supported on this device.", "GPU preprocessing is fully supported on this device." |
| Runs | 15 runs, sequential, 2026-08-18 13:05–13:08 local time |

Adapter line, identical in all fifteen logs:

```
INFO bevy_render::renderer: AdapterInfo { name: "NVIDIA GeForce RTX 2060", vendor: 4318, device: 7944,
device_type: DiscreteGpu, device_pci_bus_id: "0000:08:00.0", driver: "NVIDIA", driver_info: "610.88",
backend: Vulkan, subgroup_min_size: 32, subgroup_max_size: 32, transient_saves_memory: false }
```

Every run opened an 800x600 window, wrote `screenshots/<mode>/frame_NNNN.png`
every 60 frames from 60 to 600 and exited by itself. All fifteen screenshot
directories were regenerated during this session (file timestamps 13:05–13:08);
each contains the expected 10 PNGs except `frozen-view/`, which contains only
`frame_0060.png` because the application dies at frame ~102.

## Results

| # | mode | expected | observed | verdict evidence (verbatim) |
| --- | --- | --- | --- | --- |
| 1 | `cargo run` | **CORRUPTED** from capture 60, magenta triangles (bug A) | **matches** — corrupted at all 10 captures | `frame 60: center_green=0.0% magenta_px=430934 -> CORRUPTED` · `SUMMARY: ok=0 corrupted=10 first_corrupted_capture=60` |
| 2 | `--modified` | clean | **matches** | `frame 600: center_green=100.0% magenta_px=0 -> OK` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 3 | `--culled` | clean | **matches** | `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 4 | `--workaround` | clean | **matches** | `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 5 | `--dedicated` | clean | **matches** | `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 6 | `--bin-stale` | **CORRUPTED** after the visibility window (bug B) | **matches** — clean at 60/120, corrupted 180→600 | `frame 122: spawned decoy 579v30` · `SLOT-MOVE frame=124 entity=target 0 -> 1` · `frame 180: center_green=0.0% magenta_px=0 -> CORRUPTED` · `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180` |
| 7 | `--bin-stale --no-indirect` | **CORRUPTED** + `BIN-STALE` naming `cached_slot_owner=decoy` | **matches** | `BIN-STALE frame=123 entity=373v0=target cached=0 live=1 cached_slot_owner=579v30=decoy (first)` · `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180` · `PROBE-SUMMARY: bin_stale_hits=496 bin_stale_frames=496 bin_orphans=2 bin_entries_checked=1115 …` |
| 8 | `--bin-stale --unbatchable` | clean | **DEVIATION** — 9/10 clean; capture 60 flagged CORRUPTED by a pipeline warm-up, not by the bug (see §Deviations 1) | `frame 60: center_green=0.0% magenta_px=0 -> CORRUPTED` · `frame 120: center_green=100.0% magenta_px=0 -> OK` · `SUMMARY: ok=9 corrupted=1 first_corrupted_capture=60` · `PROBE-SUMMARY: bin_stale_hits=0 …` |
| 9 | `--bin-stale --mutate-target` | clean | **matches** | `frame 180: center_green=100.0% magenta_px=0 -> OK` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` · `PROBE-SUMMARY: bin_stale_hits=0 …` |
| 10 | `--ghost-bin` | **CORRUPTED**, black screen (bug C) | **matches** — clean at 60/120, black 180→600 | `frame 161: despawned victim 383v0` · `SLOT-STOLEN frame=167 bin_still_points_at=1 owner_now=sky target_live=<absent> (first)` · `frame 180: center_green=0.0% center_sky=0.0% corner_sky=0.0% -> CORRUPTED` · `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180` |
| 11 | `--ghost-bin --no-indirect` | **CORRUPTED**, tiles gone / sky alive, `BIN-ORPHAN` lines | **matches** | `BIN-ORPHAN frame=167 entity=383v0=target cached=10 live=<absent> cached_slot_owner=646v41=sky` · `frame 180: center_green=0.0% center_sky=100.0% corner_sky=100.0% -> CORRUPTED` · `PROBE-SUMMARY: … bin_orphans=458 bin_entries_checked=6788 …` |
| 12 | `--ghost-bin --no-freeze` | clean | **matches** | `VIEW frame=162 extracted_view_rewritten=true listed=9 added=0 removed=1 target_listed=false` (the despawn *is* dequeued) · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 13 | `--ghost-bin --late-victim` | clean | **matches** | `frame 165: despawned victim 383v0` · `VIEW frame=166 … removed=1 target_listed=false` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` |
| 14 | `--ghost-bin --inactive` | clean | **matches** | `frame 160: view removed (is_active branch)` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` · `PROBE-SUMMARY: … bin_orphans=0 …` |
| 15 | `--frozen-view` | wgpu validation error, app quits ~2 frames after the freeze | **matches**, with two notes (see §Deviations 3) | `frame 100: re-inserted Camera -> computed.target_info = None (view freezes next extract)` · `ERROR bevy_render::error_handler: Caught rendering error: Validation Error … In Device::create_texture, label = 'clustering dummy texture' / Dimension X is zero` · `Quitting the application due to Validation RenderError` |

Verdict metrics, for reference: the bug-A family prints
`center_green` (share of green in the central 20%x20% box) and `magenta_px`;
the `--ghost-bin` family prints `center_green`, `center_sky` and `corner_sky`,
so that both shapes the corruption can take (quad gone, sky gone) are caught.

## Bug A — stale `first_vertex_index` after a `remove` + `insert` under the same `AssetId`

Modes 1–5. Log files `../evidence/logs/{bug,modified,culled,workaround,dedicated}.log`.

* Bug run: **10/10 captures corrupted, first at capture 60**, exactly as documented.
  `frame 60: center_green=0.0% magenta_px=430934 -> CORRUPTED`; magenta pixel
  counts stay in the 375k–431k range for every later capture (out of 480 000
  pixels), i.e. ~78–90 % of the frame is a foreign mesh's geometry.
* All four controls: `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none`.
* The probe is silent in this family by design (`bin_stale_hits=0`,
  `bin_entries_checked=0`, `max_multidraw_batch_sets=1`) — bug A is a *content*
  defect inside the uniform, not a bin-index defect, and the default multidraw
  path is not readable anyway.

Key captures (curated copies under [`../evidence/`](../evidence/)):

| file | bytes | what it shows |
| --- | --- | --- |
| `screenshots/bug/frame_0060.png` | 12 770 | two giant magenta triangles filling the frame, no green anywhere — **the** bug-A image |
| `screenshots/modified/frame_0600.png` | 8 779 | the intended small centred green quad (control, still clean at the last capture) |
| `screenshots/production/hexzen_giant_triangles_2026-08.png` | 170 872 | the real in-game incident: the sky quad of a shipping game turned into giant stretched triangles over the board. Present and verified in this session. Note that the repository (commit `0b1c187`, and `SIBLING-ISSUES.md` §2026-08-18 resolution) attributes the *production* incident to **bug C**, not bug A; `ISSUE.md` already words it that way. |

## Bug B — stale `InputUniformIndex` retained inside a `RenderBin`

Modes 6–9. Logs `../evidence/logs/bin-stale*.log`.

Timeline observed (identical in modes 6, 8, 9; mode 7 the same one frame earlier
for the probe lines):

```
frame 121: forced ViewVisibility::HIDDEN on the target
frame 122: spawned decoy 579v30
frame 122: forced ViewVisibility::HIDDEN on the target
SLOT-MOVE frame=124 entity=target 0 -> 1
```

* `--bin-stale` (default multidraw): `SUMMARY: ok=2 corrupted=8
  first_corrupted_capture=180` — clean at 60 and 120, corrupted at every
  capture from 180 to 600. `VIEW-SUMMARY: … bin_queued_slot=1 target_slot=1`.
  The probe reports `bin_entries_checked=0` and
  `max_multidraw_batch_sets=1`: this is the documented blind spot, the
  multidraw cached indices are `pub(crate)`.
* `--bin-stale --no-indirect` (bins readable): same pixel verdict
  (`ok=2 corrupted=8 first_corrupted_capture=180`) **plus** the mechanism, named:

  ```
  BIN-STALE frame=123 entity=373v0=target cached=0 live=1 cached_slot_owner=579v30=decoy (first)
  BIN-STALE frame=600 entity=373v0=target cached=0 live=1 cached_slot_owner=579v30=decoy (sampled)
  PROBE-SUMMARY: bin_stale_hits=496 bin_stale_frames=496 bin_orphans=2 bin_entries_checked=1115
  max_multidraw_batch_sets=0 max_batchable_entities=2 max_unbatchable_bins=0 lines_printed=22
  ```

  496 stale frames out of 1115 checked bin entries, unbroken from frame 123 to
  the end of the run. The two `bin_orphans` are transient and belong to the same
  mechanism, not to bug C: frames 122 and 123, while the hidden target has no
  `RenderMeshInstances` entry at all
  (`BIN-ORPHAN frame=122 … cached=0 live=<absent> cached_slot_owner=<none>`,
  then `… cached_slot_owner=579v30=decoy` at 123, after which the target returns
  with index 1 and the line becomes `BIN-STALE`).
* Controls: `--unbatchable` `bin_stale_hits=0` (fresh index lookup, as designed;
  see §Deviations 1 for its capture-60 warm-up flag), `--mutate-target`
  `ok=10 corrupted=0` and `bin_stale_hits=0` (per-frame `Modified` re-queues the bin).

Key captures (curated copies under [`../evidence/`](../evidence/)):

| file | bytes | what it shows |
| --- | --- | --- |
| `screenshots/bin-stale/frame_0180.png` | 8 745 | the green quad **gone**; it is drawn through the decoy's uniform, whose geometry is off-screen |
| `screenshots/bin-stale-noindirect/frame_0180.png` | 8 745 | same, on the path where the probe can read the bin (pair it with the `BIN-STALE` lines) |
| `screenshots/bin-stale-unbatchable/frame_0120.png` | 8 780 | control, quad intact — use 0120 or later, not 0060 |
| `screenshots/bin-stale-mutate/frame_0180.png` | 8 779 | control, quad intact at the same capture where the bug run is empty |

## Bug C — a bin entry that outlives the entity (ghost bin), from a plain `despawn`

Modes 10–14. Logs `../evidence/logs/ghost-bin*.log`.

Timeline observed in `--ghost-bin` (frame numbers are the repo's constants, not
"~122"; see §Deviations 2):

```
frame 156: despawned sky 373v0
VIEW frame=157 extracted_view_rewritten=true listed=10 added=0 removed=1 target_listed=true   <- normal dequeue
frame 160: view removed (zero-sized target branch)
frame 161: despawned victim 383v0                                                             <- no view, no dequeue
frame 163: view restored (zero-sized target branch)
VIEW frame=164 extracted_view_rewritten=true listed=9 added=9 removed=0 target_listed=false   <- the living half heals
frame 166: spawned sky 646v41
VIEW frame=167 extracted_view_rewritten=true listed=10 added=1 removed=0 target_listed=false
SLOT-STOLEN frame=167 bin_still_points_at=1 owner_now=sky target_live=<absent> (first)
```

Note `removed=1` at frame 157 (sky despawned with a view present, dequeued
normally) against `removed=0` for the victim's despawn at 161 — the diff never
reports it, which is the defect in one line of output.

* `--ghost-bin` (default multidraw): `SUMMARY: ok=2 corrupted=8
  first_corrupted_capture=180`, and the corruption is a **fully black screen**
  (`center_green=0.0% center_sky=0.0% corner_sky=0.0%` at every capture from 180
  to 600) — one dead entity as the batch set's representative kills the whole
  draw. `VIEW-SUMMARY: frozen_frames=0 mute_diff_frames=0 slot_stolen_frames=453
  bin_queued_slot=1 target_slot=1 sky_slot=1`. The probe cannot see the bins on
  this path (`bin_entries_checked=0`).
* `--ghost-bin --no-indirect`: `SUMMARY: ok=2 corrupted=8
  first_corrupted_capture=180` with the *other* shape — the nine tiles are gone
  and the sky gradient survives (`center_green=0.0% center_sky=100.0%
  corner_sky=100.0%`) — and the probe names the ghost and its new tenant:

  ```
  BIN-ORPHAN frame=162 entity=383v0=target cached=10 live=<absent> cached_slot_owner=<none>
  BIN-ORPHAN frame=167 entity=383v0=target cached=10 live=<absent> cached_slot_owner=646v41=sky
  BIN-ORPHAN frame=600 entity=383v0=target cached=10 live=<absent> cached_slot_owner=646v41=sky
  PROBE-SUMMARY: bin_stale_hits=0 bin_stale_frames=0 bin_orphans=458 bin_entries_checked=6788
  max_multidraw_batch_sets=0 max_batchable_entities=11 max_unbatchable_bins=0 lines_printed=46
  VIEW-SUMMARY: frozen_frames=0 mute_diff_frames=0 slot_stolen_frames=453 bin_queued_slot=10 target_slot=10 sky_slot=10
  ```

  458 orphan frames, unbroken from frame 162 to 600; from frame 167 on the dead
  entry's cached index 10 is a **live** uniform owned by the respawned sky.
* Controls, all `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` and
  `bin_orphans=0`: `--no-freeze` (the view never leaves, so frame 162 shows
  `removed=1` and the despawn is dequeued), `--late-victim` (despawn at frame
  165, after the window: `VIEW frame=166 … removed=1`), `--inactive`
  (`frame 160: view removed (is_active branch)`, and the phase goes with it).

Key captures (curated copies under [`../evidence/`](../evidence/)):

| file | bytes | what it shows |
| --- | --- | --- |
| `screenshots/ghost-bin/frame_0180.png` | 8 742 | **pure black** frame — nine live tiles and the sky killed by one dead entity, multidraw path |
| `screenshots/ghost-bin-noindirect/frame_0180.png` | 8 861 | sky gradient intact, all nine tiles gone — the same ghost on the readable path, pairs with the `BIN-ORPHAN` lines |
| `screenshots/ghost-bin-nofreeze/frame_0180.png` | 10 533 | control: nine green tiles over the gradient, the intended scene |
| `screenshots/ghost-bin-latevictim/frame_0180.png` | 10 533 | control, identical intended scene |
| `screenshots/ghost-bin-inactive/frame_0180.png` | 10 533 | control, identical intended scene |

## Bonus — `--frozen-view`, the missing `else` in `extract_cameras`

Log `../evidence/logs/frozen-view.log`. The camera component is re-inserted at frame
100, which resets `computed.target_info` to `None`; the view is then neither
updated nor removed. The probe's last line is frame 101, and the process dies
during the next frames. Complete wgpu error text, verbatim and in order:

```
ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In Device::create_texture, label = 'clustering dummy texture'
    Dimension X is zero

ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In Texture::create_view
    Texture with 'clustering dummy texture' label is invalid

ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In a CommandEncoder
    In a pass parameter
      TextureView with '' label is invalid

ERROR bevy_render::error_handler: Caught rendering error: Validation Error

Caused by:
  In Queue::submit
    In a pass parameter
      TextureView with '' label is invalid

ERROR bevy_render::error_handler: Quitting the application due to Validation RenderError
```

The four errors are followed by 37 lines of
`WARN bevy_ecs::world::command_queue: CommandQueue has un-applied commands being
dropped. Did you forget to call SystemState::apply?` as the app tears down.
Only `screenshots/frozen-view/frame_0060.png` (8 761 bytes) is produced; the run
never reaches capture 120, and prints no `SUMMARY:` / `PROBE-SUMMARY:` /
`VIEW-SUMMARY:` line.

## Deviations between expected and observed

**1. `--bin-stale --unbatchable` reports one corrupted capture (frame 60).**
Expected clean; observed `SUMMARY: ok=9 corrupted=1 first_corrupted_capture=60`
on the strength of `frame 60: center_green=0.0% magenta_px=0 -> CORRUPTED`.
This is **not** the bug:

* Capture 60 is 61 frames *before* the mode's forced-hidden window (frames 121
  and 122) and 62 before the decoy spawns, so nothing that `--bin-stale` does
  has happened yet.
* `screenshots/bin-stale-unbatchable/frame_0060.png` is an empty frame — the
  plain dark clear colour, no green quad, no magenta, nothing drawn at all —
  while `frame_0120.png` shows the intended centred green quad, and every
  capture from 120 to 600 is `OK`.
* This is the pipeline warm-up already documented in `src/main.rs:319-321`
  ("on the `--no-indirect` path this machine is still compiling pipelines at
  frame 60 and renders nothing at all"). `NoAutomaticBatching` puts the entity
  on a non-multidraw pipeline as well, so it pays the same warm-up. The probe
  agrees the control is clean: `bin_stale_hits=0 bin_stale_frames=0`.

Consequences for anyone quoting these results: the sentence "every control stayed clean" is
true of the *bug* window but not literally of `--bin-stale --unbatchable`'s
capture 60 on a cold pipeline cache. Either quote `first_corrupted_capture` for
the controls with the warm-up caveat, or attach `frame_0120.png` rather than
`frame_0060.png` for that control. `--ghost-bin --no-indirect` did **not** hit
the warm-up in this session (capture 60 was `OK`), so it is timing-dependent,
not deterministic.

**2. The onset frame quoted for `--ghost-bin` in the run order ("~frame 122") is
the `--bin-stale` timeline, not bug C's.** Bug B's decoy does spawn at frame 122
(`DECOY_FRAME = 122`). Bug C's timeline is later and separate: sky despawn 156,
view removed 160, victim despawned 161, view restored 163, sky respawned 166,
first `SLOT-STOLEN` / live-tenant `BIN-ORPHAN` at 167. Both bugs share the same
first corrupted *capture*, 180, because captures are every 60 frames. No
behavioural discrepancy — only the frame number to quote in prose.

**3. `--frozen-view` quits cleanly rather than crashing.** The expected
validation error and the ~2-frame lifetime are confirmed (freeze at frame 100,
last probe line at 101, errors immediately after). Two details worth knowing
before writing the issue: the process **exit code is 0** — bevy's
`error_handler` quits the app on a `Validation RenderError` instead of panicking,
so a CI harness checking exit status alone would score this run as a success;
and the four errors cascade from one root cause (a zero-dimension
`'clustering dummy texture'`), the last three being knock-on invalid-view errors.

**4. Blind spots behaved exactly as documented, but leave the default-path runs
without probe evidence.** On the default multidraw path both `--bin-stale` and
`--ghost-bin` report `bin_entries_checked=0` and therefore
`bin_stale_hits=0` / `bin_orphans=0` — the cached indices live in
`RenderMultidrawableBatchSet::gpu_buffers`, which is `pub(crate)`. The pixel
verdicts and the `SLOT-MOVE` / `SLOT-STOLEN` lines are the only evidence there.
Quote the `--no-indirect` runs whenever the issue needs a probe number.

**5. `SLOT-STOLEN` appears in the `--ghost-bin` controls too.**
`slot_stolen_frames=453` is reported by all five ghost-bin runs, including the
three clean controls. That is expected — the sky respawn recycles the victim's
freed LIFO slot in every variant — and it means `SLOT-STOLEN` on its own is not
evidence of the defect. What separates bug from control is `BIN-ORPHAN` (458 in
`--ghost-bin --no-indirect`, 0 in every control) and the pixel verdict.

## Reproducing this document

```sh
git checkout 0b1c187
cargo run                                # 1
cargo run -- --modified                  # 2
cargo run -- --culled                    # 3
cargo run -- --workaround                # 4
cargo run -- --dedicated                 # 5
cargo run -- --bin-stale                 # 6
cargo run -- --bin-stale --no-indirect   # 7
cargo run -- --bin-stale --unbatchable   # 8
cargo run -- --bin-stale --mutate-target # 9
cargo run -- --ghost-bin                 # 10
cargo run -- --ghost-bin --no-indirect   # 11
cargo run -- --ghost-bin --no-freeze     # 12
cargo run -- --ghost-bin --late-victim   # 13
cargo run -- --ghost-bin --inactive      # 14
cargo run -- --frozen-view               # 15
```

Screenshot directory names follow the flags: `bug`, `modified`, `culled`,
`workaround`, `dedicated`, `bin-stale`, `bin-stale-noindirect`,
`bin-stale-unbatchable`, `bin-stale-mutate`, `ghost-bin`,
`ghost-bin-noindirect`, `ghost-bin-nofreeze`, `ghost-bin-latevictim`,
`ghost-bin-inactive`, `frozen-view`. The matching logs are
`../evidence/logs/<same name>.log`.

## Addendum — 2026-08-23: the three `--ghost-sorted` modes (bug F)

Same machine, same setup as above, three further runs added when bug F was
isolated. Full report:
[`bug-f-sorted-phase-ghost.md`](bug-f-sorted-phase-ghost.md); raw logs
`../evidence/logs/ghost-sorted{,-nofreeze,-single}.log`.

| item | value |
| --- | --- |
| Commit | working tree of `cc8d0b3` plus the `--ghost-sorted` mode (committed as the bug-F change) |
| Bevy | 0.19.1, unchanged |
| Build profile | `dev` (`cargo run`) |
| Backend | **Vulkan**, default multidraw path (`--no-indirect` not needed: `SortedRenderPhase::items` is `pub`) |
| Runs | 3, sequential, 2026-08-23 22:25–22:26 local time |

| # | mode | expected | observed | verdict evidence (verbatim) |
| --- | --- | --- | --- | --- |
| 16 | `--ghost-sorted` | **CORRUPTED** after the view-less window (bug F) | **matches** — clean at 60/120, corrupted 180→600 | `frame 161: despawned victim 376v0` · `SORTED-GHOST frame=162 index=0 entity=376v0=target batch_range=0..3 extra_index=indirect(0..1, batch_set=none) live=<absent> stride_over=3 items` · `SORTED-SWALLOWED frame=162 index=1 entity=374v0=pane_left instance_slot=0 never_drawn=true` · `frame 180: center_veil=0.0% center_sky=100.0% corner_sky=100.0% -> CORRUPTED` · `SUMMARY: ok=2 corrupted=8 first_corrupted_capture=180` · `SORTED-SUMMARY: sorted_ghosts=458 sorted_ghost_frames=458 sorted_swallowed=916 sorted_swallowed_frames=458 sorted_misdrawn=0 sorted_items_checked=1854 max_sorted_items=3` |
| 17 | `--ghost-sorted --no-freeze` | clean | **matches** | `VIEW frame=162 extracted_view_rewritten=true listed=3 added=0 removed=1 target_listed=false` · `SORTED frame=162 items=2 live=2 :: [0] 374v0=pane_left d=-5.900 range=0..2 live \| [1] 375v0=pane_right d=-5.850 range=0..1 live` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` · `SORTED-SUMMARY: sorted_ghosts=0 sorted_ghost_frames=0 sorted_swallowed=0 sorted_swallowed_frames=0 sorted_misdrawn=0 sorted_items_checked=1396 max_sorted_items=3` |
| 18 | `--ghost-sorted --single` | clean, **with the ghost still present** | **matches** | `SORTED-GHOST frame=240 index=0 entity=376v0=target batch_range=0..1 extra_index=indirect(0..1, batch_set=none) live=<absent> stride_over=1 items` · `frame 600: center_veil=100.0% center_sky=0.0% corner_sky=100.0% -> OK` · `SUMMARY: ok=10 corrupted=0 first_corrupted_capture=none` · `SORTED-SUMMARY: sorted_ghosts=458 sorted_ghost_frames=458 sorted_swallowed=2 sorted_swallowed_frames=2 sorted_misdrawn=0 sorted_items_checked=1854 max_sorted_items=3` |

The pair 16/18 is the whole argument: identical ghost count (458 frames),
`stride_over` 3 against 1, `sorted_swallowed` 916 against 2, `corrupted` 8
against 0.

Key captures (curated copies under [`../evidence/`](../evidence/)):

| file | bytes | what it shows |
| --- | --- | --- |
| `screenshots/ghost-sorted/frame_0120.png` | 9 149 | the intended scene — two translucent green panes over the sky gradient, corners bare sky. Capture 120 of the **bug** run, i.e. before the window |
| `screenshots/ghost-sorted/frame_0180.png` | 8 861 | the same run 60 frames later: the sky gradient alone, both live panes gone |
| `screenshots/ghost-sorted-single/frame_0180.png` | 9 149 | control, byte-identical scene to the reference, with the ghost present but one item long |

Three deviations worth knowing, none of them behavioural:

**A6. `SORTED-SWALLOWED` fires twice in the `--single` control.** Frames 162
and 163, both inside the view-less window: the sorted batcher requires
`&ExtractedView` too (`gpu_preprocessing.rs:1572`), so it does not run there
and `pane_left` still carries the `range=1..3` it held while the ghost owned
instance slot 0. Nothing is rendered on those frames either, and from 164 the
range is rewritten to `0..2`. Do not read those two as a residual bug.

**A7. Capture 60 is warm-up-sensitive here too.** The transparent pipeline is
a different pipeline from the opaque one and compiles later; a run that is
still compiling it at frame 60 shows sky and no veil and is flagged
`CORRUPTED` in every mode, controls included. It did not happen in these three
runs, but an earlier run of the same scene did hit it. Same class as
§Deviations 1.

**A8. `PROBE-SUMMARY` is empty in all three runs** (`bin_entries_checked=0`,
`max_multidraw_batch_sets=1`). Expected: bug F's scene has one opaque bin on
the multidraw path, and bug F's evidence comes from `SORTED-*` lines, which
have no such blind spot.

```sh
cargo run -- --ghost-sorted              # 16
cargo run -- --ghost-sorted --no-freeze  # 17
cargo run -- --ghost-sorted --single     # 18
```
