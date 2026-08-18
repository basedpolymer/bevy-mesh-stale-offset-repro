//! Bug D (bevy 0.19.1) — the `SlabAllocator` large-object path creates its
//! dedicated buffer with a **raw, unaligned** `size: len` under
//! `mapped_at_creation: true`, so any mesh that lands on that path with an
//! index-data byte length that is not a multiple of `COPY_BUFFER_ALIGNMENT`
//! (4) kills the process with a wgpu validation error.
//!
//! # The two sides of `SlabAllocator::copy_element_data`
//!
//! `bevy_render-0.19.1/src/slab_allocator.rs`:
//!
//! * general slab (`:992-1006`) — rounds the write up:
//!   `BufferSize::new((len as u64).next_multiple_of(slot_size))`, with a
//!   comment saying it does so "to satisfy wgpu alignment requirements";
//! * large-object slab (`:1014-1037`) — does **not**:
//!
//! ```ignore
//! let buffer = render_device.create_buffer(&BufferDescriptor {
//!     label: ...,
//!     size: len as u64,                // <- raw, never rounded
//!     usage: buffer_usages | BufferUsages::COPY_DST,
//!     mapped_at_creation: true,        // <- forces the 4-byte rule
//! });
//! ```
//!
//! wgpu rejects that outright
//! (`wgpu-core-29.0.4/src/device/resource.rs:1063-1066` →
//! `CreateBufferError::UnalignedSize`, "Buffers that are mapped at creation
//! have to be aligned to `COPY_BUFFER_ALIGNMENT`").
//!
//! # Why only U16 indices can trip it
//!
//! `ElementLayout::new` (`bevy_render-0.19.1/src/mesh/allocator.rs:531-545`)
//! picks `elements_per_slot = [1, 4, 2, 4][size & 3]`, i.e. a **slot** is
//! always 4 bytes. Vertex and U32-index data therefore always have a byte
//! length that is a multiple of 4 already. U16 index data does not: its byte
//! length is `2 × index_count`, which is `≡ 2 (mod 4)` for every **odd** index
//! count — and a triangle list has an odd index count exactly when it has an
//! odd triangle count (`3n` odd ⟺ `n` odd). The general slab hides this by
//! rounding; the large-object slab does not.
//!
//! `len` is the exact byte length of the index data, with no padding anywhere:
//! `MeshAllocator::copy_mesh_index_data` passes `index_data.len()` straight
//! through (`allocator.rs:462-471`) and `Mesh::get_index_buffer_bytes` is a
//! plain `cast_slice` of the `Vec<u16>` (`bevy_mesh-0.19.1/src/mesh.rs:848`).
//!
//! # Modes
//!
//! | invocation | settings | mesh | index bytes |
//! | --- | --- | --- | --- |
//! | `cargo run --bin unaligned` | **stock** `MeshAllocatorSettings` | 44 739 243 triangles (odd), 3 vertices | 268 435 458 (`≡ 2 mod 4`) |
//! | `cargo run --bin unaligned -- --zero-threshold` | `large_threshold: 0` | 1 triangle, 3 vertices | 6 (`≡ 2 mod 4`) |
//!
//! The default mode uses the **shipped defaults** — nothing is tuned — and is
//! there to prove the path is reachable without touching any setting:
//! `SlabAllocatorSettings::large_threshold` defaults to 256 MiB
//! (`slab_allocator.rs:187`) and the test is
//! `data_slot_count * slot_size >= large_threshold.min(max_slab_size)`
//! (`:659-663`), so `ceil(index_count / 2) * 4 >= 256 MiB` with an odd
//! `index_count` is the whole recipe. The index values only cycle `0,1,2`, so
//! three vertices are enough — index buffers are unbounded in a way vertex
//! buffers are not.
//!
//! `--zero-threshold` is the cheap variant (it is how we bisected this in a
//! shipping game, and it is also the `--dedicated` "workaround" mode of the
//! main repro binary — which stays clean only because that quad uses
//! `Indices::U32`).
//!
//! # Expected result
//!
//! A wgpu validation error within the first few frames, at mesh upload time,
//! long before anything is drawn:
//!
//! ```text
//! wgpu error: Validation Error
//!   In Device::create_buffer
//!     Buffers that are mapped at creation have to be aligned to `COPY_BUFFER_ALIGNMENT`
//! ```

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocatorSettings;
use bevy::render::renderer::RenderDevice;
use bevy::render::slab_allocator::SlabAllocatorSettings;
use bevy::render::{RenderApp, RenderStartup};
use bevy::window::WindowResolution;

/// `wgpu::COPY_BUFFER_ALIGNMENT`.
const COPY_BUFFER_ALIGNMENT: usize = 4;

/// Default `SlabAllocatorSettings::large_threshold`, in bytes (256 MiB).
const DEFAULT_LARGE_THRESHOLD: usize = 1024 * 1024 * 256;

/// The smallest **odd** index count that also is a multiple of 3 (triangle
/// list) and pushes the allocation over the stock `large_threshold`.
///
/// `data_slot_count = ceil(index_count / 2)` and `slot_size = 4`, so the
/// allocator takes the large-object path as soon as
/// `ceil(index_count / 2) * 4 >= 256 MiB`, i.e. `index_count >= 134 217 727`.
/// 134 217 729 = 3 × 44 739 243 is the first value at or above that which is
/// both odd and divisible by 3.
const HUGE_INDEX_COUNT: usize = 134_217_729;

/// Give up if the run somehow survives — an unpatched 0.19.1 never gets here.
const EXIT_FRAME: u32 = 240;

#[derive(Resource, Clone, Copy)]
struct Config {
    zero_threshold: bool,
    index_count: usize,
}

#[derive(Resource, Default)]
struct FrameNo(u32);

fn main() {
    let zero_threshold = std::env::args().any(|arg| arg == "--zero-threshold");

    // 3 indices = one triangle = 6 bytes; the point is only that the count is
    // odd. With `large_threshold: 0` every mesh gets its own buffer, so a
    // single triangle is enough.
    let index_count = if zero_threshold { 3 } else { HUGE_INDEX_COUNT };
    let byte_len = index_count * 2;

    let tag = if zero_threshold {
        "zero-threshold"
    } else {
        "default-threshold"
    };

    println!("mode: {tag}");
    println!(
        "  index count      : {index_count} (odd: {}, triangles: {})",
        index_count % 2 == 1,
        index_count / 3
    );
    println!(
        "  index byte length: {byte_len} (mod {COPY_BUFFER_ALIGNMENT} = {})",
        byte_len % COPY_BUFFER_ALIGNMENT
    );
    println!(
        "  large_threshold  : {}",
        if zero_threshold {
            "0 (overridden)".to_string()
        } else {
            format!("{DEFAULT_LARGE_THRESHOLD} (stock default, untouched)")
        }
    );
    // `allocate()` compares `data_slot_count * slot_size`, not the raw byte
    // length: `data_slot_count = ceil(index_count / 2)`, `slot_size = 4`.
    println!(
        "  slot bytes       : {} (>= threshold: {})",
        index_count.div_ceil(2) * 4,
        if zero_threshold {
            true
        } else {
            index_count.div_ceil(2) * 4 >= DEFAULT_LARGE_THRESHOLD
        }
    );
    println!("expected: wgpu validation error in Device::create_buffer (UnalignedSize)");

    let mut app = App::new();
    app.insert_resource(Config {
        zero_threshold,
        index_count,
    })
    .init_resource::<FrameNo>()
    .add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: format!("unaligned dedicated buffer [{tag}]"),
            resolution: WindowResolution::new(640, 480),
            ..default()
        }),
        ..default()
    }))
    .add_systems(Startup, setup)
    .add_systems(Update, (tick, maybe_exit).chain());

    if zero_threshold {
        // `MeshAllocatorSettings` is initialized inside the render sub-app by
        // `MeshAllocatorPlugin::build`, so override it after `add_plugins`.
        app.sub_app_mut(RenderApp)
            .insert_resource(MeshAllocatorSettings {
                slab_allocator_settings: SlabAllocatorSettings {
                    large_threshold: 0,
                    ..default()
                },
                ..default()
            });
    }

    // Print the device's real buffer ceiling, so a `MaxBufferSize` failure can
    // never be mistaken for the alignment one.
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, report_limits);

    app.run();
}

fn report_limits(render_device: Res<RenderDevice>) {
    let limits = render_device.limits();
    println!(
        "device limits: max_buffer_size={} max_storage_buffer_binding_size={}",
        limits.max_buffer_size, limits.max_storage_buffer_binding_size
    );
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    config: Res<Config>,
) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    // Three vertices, and nothing else. Index *values* may repeat freely, which
    // is why an index buffer can be arbitrarily long on a three-vertex mesh.
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.2, 0.9, 0.3, 1.0]; 3]);

    let indices: Vec<u16> = (0..config.index_count).map(|i| (i % 3) as u16).collect();
    mesh.insert_indices(Indices::U16(indices));

    let material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        ..default()
    });

    let mut entity = commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        NoFrustumCulling,
    ));

    // The crash happens in `MeshAllocator`, at asset-upload time, before any
    // draw — the entity only exists so the scene is an ordinary one. In the
    // huge-index mode hide it anyway: a hypothetically-patched build would
    // otherwise be asked to submit 44.7 M triangles per frame.
    if !config.zero_threshold {
        entity.insert(Visibility::Hidden);
    }
}

fn tick(mut frame: ResMut<FrameNo>) {
    frame.0 += 1;
    if frame.0 <= 10 || frame.0 % 60 == 0 {
        println!("frame {}", frame.0);
    }
}

fn maybe_exit(frame: Res<FrameNo>, mut exit: MessageWriter<AppExit>) {
    if frame.0 >= EXIT_FRAME {
        println!(
            "SUMMARY: survived {EXIT_FRAME} frames without a wgpu error \
             (this build is NOT affected, or the mesh never reached the \
             large-object path)"
        );
        exit.write(AppExit::Success);
    }
}
