# Bug E — re-inserting the `Camera` component crashes the app two frames later

The no-`else` branch of `extract_cameras` leaves a frozen `ExtractedView`,
and a zero-sized cluster dummy texture fails wgpu validation. Suggested
severity: **high** — deterministic process-down from safe, public,
idiomatic API use.

## Bevy version and features

0.19.1 (wgpu 29.0.4), default features. Still present on `main` at
`b9182578165b6a7d9a2bcf62c727d616c7ccc96a`: the `if let` opens at
`crates/bevy_render/src/camera.rs:558` and closes at `:703` with no `else`
(<https://github.com/bevyengine/bevy/blob/b9182578165b6a7d9a2bcf62c727d616c7ccc96a/crates/bevy_render/src/camera.rs#L558>).

## Relevant system information

Windows 11 Pro (26200), Ryzen 5 2600, Vulkan (also DX12); `AdapterInfo` in
[`validation-2026-08-18.md`](validation-2026-08-18.md).

## What you did

Re-inserted the `Camera` component on a live camera entity — an ordinary
way to change `order`, `is_active`, `clear_color`, … in one statement:

```rust
commands.entity(camera_entity).insert(Camera {
    order: 1,
    ..default()
});
```

Deterministic reproduction, in this repo: `cargo run -- --frozen-view`
(the re-insert happens at frame 100).

## What went wrong

Expected: the camera keeps rendering with the new settings. Actual: the
app is dead by ~frame 102, 100% of runs, from a wgpu validation error.

Mechanism (0.19.1 references; unchanged on `main`):

1. Re-inserting `Camera` resets `computed` to default, so
   `computed.target_info` becomes `None`, and `physical_target_size()` is
   just that field mapped (`bevy_camera/src/camera.rs:515-517`).
2. `camera_system`'s recompute is gated on window/image events,
   `Camera::is_added` (false when overwriting an existing component),
   `Projection` changes and viewport changes (`camera.rs:387-392`) — none
   fire here, so `target_info` stays `None`.
3. In `extract_cameras`, the big
   `if let (Some(..), Some(..), Some(target_size)) = (...)` has **no
   `else`** (0.19.1 `bevy_render/src/camera.rs:555-696`): the view is
   neither updated nor removed — it stays frozen at its last good value
   while the main world moves on. (The repro's `probe_view` confirms:
   `Ref<ExtractedCamera>::is_changed()` is false on that frame, and the
   view is still present.)
4. The stale `ExtractedView` keeps `prepare_cluster_dummy_textures`
   (`bevy_pbr/src/cluster/gpu.rs:1428-1447`) running while the freshly
   extracted cluster config is zero-sized — and a 0-dimension texture is a
   hard validation error.

Observed (full text in
[`../evidence/logs/frozen-view.log`](../evidence/logs/frozen-view.log)):
root cause `In Device::create_texture, label = 'clustering dummy texture'`
/ `Dimension X is zero`, three cascading invalid-texture-view errors, then
`Quitting the application due to Validation RenderError` and a trail of
`CommandQueue has un-applied commands` warnings. Note for anyone scripting
around this: bevy exits through its error handler with **exit code 0** —
process status alone looks like a clean run.

## Additional information

Suggested fix directions:

- Give the `if let` an `else` that removes the extracted view, exactly like
  the zero-size branch right above (`camera.rs:570` on `main`) — a view
  whose target size is unknown should not keep rendering with stale
  parameters. (One caution: removing the view interacts with retained-bin
  bookkeeping — see
  [`bugs-b-c-retained-bin-entries.md`](bugs-b-c-retained-bin-entries.md) —
  so the removal should go through the same path the zero-size branch
  uses.)
- And/or make `camera_system` recompute `computed.target_info` when it is
  `None`, so a camera whose computed state was reset self-heals instead of
  waiting for a window event that may never come. This is the same
  recompute gap as [#23615](https://github.com/bevyengine/bevy/issues/23615)
  (open, `S-Needs-Design`), which hits it from the `RenderTarget`-change
  side; this report is the crash side.
  [#20301](https://github.com/bevyengine/bevy/issues/20301) (open) is
  another camera-extraction crash neighbour.

Severity argument: deterministic process-down from safe, public, idiomatic
API use; nothing in `Camera`'s docs warns against re-inserting it.
