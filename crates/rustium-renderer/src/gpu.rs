//! The GPU compositor (ADR-0010): a `wgpu` compute shader that paints a
//! display list onto an `rgba8uint` canvas with **exactly** the software
//! raster's integer math, plus a presentation blit for live windows.
//!
//! The GPU path consumes the same [`DisplayList`] contract as the
//! software [`Raster`](crate::Raster) (ADR-0005) and produces
//! byte-identical pixels for the same input — pinned by the GPU parity
//! tests. Hardware fixed-function blending is deliberately not used: its
//! float rounding and missing `max(dst, src)` alpha semantics cannot
//! reproduce the software formulas. See ADR-0010 for the full rationale.

// Canvas dimensions are validated against the adapter's texture-dimension
// limit (≤ 65536 on every supported backend) before any geometry is
// converted, so u32 → i32 conversions in this module cannot wrap; the
// same bound guarantees glyph spans intersecting the canvas fit i32.
#![allow(clippy::cast_possible_wrap)]

use std::collections::HashMap;
use std::time::Duration;

use rustium_core::{Error, Result};
use rustium_layout::{Color, DisplayItem, DisplayList, Rect, Size};
use rustium_platform::WindowHost;
use rustium_text::{advance, font};

/// Version of the `rustium-renderer` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The compute shader that composites one frame (exact software math).
const COMPOSITE_WGSL: &str = include_str!("gpu/composite.wgsl");
/// The presentation blit (composite canvas → surface).
const BLIT_WGSL: &str = include_str!("gpu/blit.wgsl");

/// The composite compute shader's entry point.
const COMPOSITE_ENTRY: &str = "composite";
/// The blit vertex shader's entry point.
const BLIT_VS_ENTRY: &str = "vs_main";
/// The blit fragment shader's entry point.
const BLIT_FS_ENTRY: &str = "fs_main";

/// Size of one [`Instance`] record in the GPU storage buffer (12 × u32).
const INSTANCE_BYTES: u64 = 48;
/// Instance kind: a filled rectangle.
const KIND_RECT: u32 = 0;
/// Instance kind: a glyph blit from the atlas.
const KIND_GLYPH: u32 = 1;
/// Minimum storage-buffer size (a zero-sized buffer is not bindable).
const MIN_BUFFER_BYTES: u64 = 4;
/// The composited canvas texture format.
const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Uint;
/// The glyph coverage atlas texture format.
const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;
/// The image atlas texture format (Phase 9, ADR-0017).
const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Uint;
/// Instance kind: a decoded image blit from the image atlas.
const KIND_IMAGE: u32 = 2;
/// Initial glyph atlas side length in pixels (grows by doubling).
const ATLAS_INITIAL_SIZE: u32 = 1024;
/// Maximum timeout when waiting for a readback map (fail loudly after).
const READBACK_TIMEOUT: Duration = Duration::from_secs(30);
/// Readback staging-buffer rows are aligned to this many bytes (a
/// `copy_texture_to_buffer` requirement).
const READBACK_ROW_ALIGNMENT: u32 = 256;
/// Compute dispatch workgroup side.
const WORKGROUP: u32 = 16;

/// The instance descriptor: every native backend enabled, defaults
/// otherwise (the struct has no `Default` impl in wgpu 30).
fn instance_descriptor() -> wgpu::InstanceDescriptor {
    wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: None,
    }
}

/// Prefers the un-sRGB `Rgba8Unorm` surface format (the blit shader
/// writes linear values converted /255; sRGB formats would re-encode
/// them and darken the output); otherwise falls back to the first
/// supported format.
fn surface_format(capabilities: &wgpu::SurfaceCapabilities) -> wgpu::TextureFormat {
    capabilities
        .formats
        .iter()
        .copied()
        .find(|format| *format == wgpu::TextureFormat::Rgba8Unorm)
        .unwrap_or_else(|| {
            capabilities
                .formats
                .first()
                .copied()
                .unwrap_or(wgpu::TextureFormat::Bgra8Unorm)
        })
}

/// One paint operation record consumed by the composite shader
/// (`struct Instance` in `composite.wgsl`; the field order must match).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Instance {
    /// Bounding box: left edge (inclusive, screen pixels).
    x0: i32,
    /// Bounding box: top edge (inclusive, screen pixels).
    y0: i32,
    /// Bounding box: right edge (exclusive, screen pixels).
    x1: i32,
    /// Bounding box: bottom edge (exclusive, screen pixels).
    y1: i32,
    /// Glyph atlas slot origin x (rects: 0).
    ax: u32,
    /// Glyph atlas slot origin y (rects: 0).
    ay: u32,
    /// Source color, red.
    r: u32,
    /// Source color, green.
    g: u32,
    /// Source color, blue.
    b: u32,
    /// Source color, alpha (rects: fill alpha; glyphs: text alpha).
    a: u32,
    /// [`KIND_RECT`] or [`KIND_GLYPH`].
    kind: u32,
    /// Padding to 48 bytes (alignment by construction).
    pad: u32,
}

/// A finished GPU frame: the composited canvas, read back to host memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuFrame {
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// RGBA bytes, row-major, top-left origin (same layout as
    /// [`crate::Raster::pixels`]).
    pub pixels: Vec<u8>,
}

/// One atlas slot: where a glyph's coverage lives in the atlas texture
/// and where it sits on screen relative to its origin.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    /// Atlas texture x of the slot's left edge.
    x: u32,
    /// Atlas texture y of the slot's top edge.
    y: u32,
    /// Slot width in pixels (the glyph's coverage width).
    w: u32,
    /// Slot height in pixels (the glyph's coverage height).
    h: u32,
    /// Horizontal offset of the coverage grid's left edge relative to
    /// the pen position (verbatim from `rustium-text`).
    off_x: f32,
    /// Vertical offset of the coverage grid's top edge relative to the
    /// baseline (verbatim from `rustium-text`).
    off_y: f32,
}

/// A slot plus the coverage bytes it was uploaded from (needed to refill
/// a larger atlas after growth).
#[derive(Debug)]
struct SlotData {
    /// Placement and offsets.
    slot: Slot,
    /// The glyph coverage that was uploaded (row-major, `w × h`).
    coverage: Vec<u8>,
}

/// The glyph coverage atlas (ADR-0010): an `R8Uint` texture with slots
/// keyed by `(char, font_size)`. Integer `textureLoad`s cannot bleed
/// across slot boundaries, so slots need no padding. Shelf packing only
/// appends, so growth (doubling) never moves a slot — the texture is
/// recreated and every slot re-uploaded at unchanged coordinates.
/// Rendered output depends only on slot *contents* at the coordinates
/// instances reference, so packing never affects determinism.
#[derive(Debug)]
struct GlyphAtlas {
    /// Slots by (char, `f32::to_bits(font_size)`).
    slots: HashMap<(char, u32), SlotData>,
    /// The texture and its view; created lazily at `wanted` on first
    /// upload, recreated (with a full refill) whenever `wanted` grew.
    texture: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// Side length the packer currently plans against.
    wanted: u32,
    /// Largest atlas side length the adapter supports.
    max_size: u32,
    /// Shelf-packing cursor x.
    cursor_x: u32,
    /// Shelf-packing cursor y.
    cursor_y: u32,
    /// Height of the shelf currently being packed.
    shelf_h: u32,
}

impl GlyphAtlas {
    /// Creates an empty atlas bounded by the adapter's texture limit.
    fn new(max_size: u32) -> Self {
        Self {
            slots: HashMap::new(),
            texture: None,
            wanted: ATLAS_INITIAL_SIZE,
            max_size,
            cursor_x: 0,
            cursor_y: 0,
            shelf_h: 0,
        }
    }

    /// Returns the slot for a character, rasterizing and uploading it on
    /// first use. Returns `None` for characters without ink — identical
    /// to [`rustium_text::Font::rasterize`] returning `None` (which the
    /// software `draw_text` also treats as "paint nothing").
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when a glyph cannot fit the atlas even at
    /// the adapter's maximum texture size.
    fn slot(
        &mut self,
        character: char,
        font_size: f32,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Option<Slot>, Error> {
        let key = (character, font_size.to_bits());
        if let Some(data) = self.slots.get(&key) {
            return Ok(Some(data.slot));
        }
        let Some(glyph) = font().rasterize(character, font_size) else {
            return Ok(None);
        };
        let (w, h) = (glyph.width.max(1), glyph.height.max(1));
        let mut slot = self.place(w, h)?;
        slot.off_x = glyph.offset_x;
        slot.off_y = glyph.offset_y;
        self.ensure_texture(device, queue);
        GlyphAtlas::write(
            queue,
            &self.texture.as_ref().expect("texture ensured").0,
            &slot,
            &glyph.coverage,
        );
        self.slots.insert(
            key,
            SlotData {
                slot,
                coverage: glyph.coverage,
            },
        );
        Ok(Some(slot))
    }

    /// Packs a `w × h` slot, growing [`GlyphAtlas::wanted`] when the
    /// current size cannot fit it. Packing only appends (shelf cursor),
    /// so existing coordinates stay valid across growth.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when even the adapter-maximum atlas
    /// cannot hold the glyph.
    fn place(&mut self, w: u32, h: u32) -> Result<Slot, Error> {
        loop {
            if w > self.wanted || h > self.wanted {
                self.plan_growth(w.max(h))?;
                continue;
            }
            if self.cursor_x + w > self.wanted {
                // Advance to the next shelf.
                self.cursor_y += self.shelf_h;
                self.cursor_x = 0;
                self.shelf_h = h;
            }
            self.shelf_h = self.shelf_h.max(h);
            if self.cursor_y + h > self.wanted {
                self.plan_growth(self.wanted.saturating_add(1))?;
                continue;
            }
            let slot = Slot {
                x: self.cursor_x,
                y: self.cursor_y,
                w,
                h,
                off_x: 0.0,
                off_y: 0.0,
            };
            self.cursor_x += w;
            return Ok(slot);
        }
    }

    /// Plans a larger atlas (doubling until `required` fits, bounded by
    /// the adapter maximum). The texture itself is recreated lazily by
    /// [`GlyphAtlas::ensure_texture`].
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when the adapter maximum is exceeded.
    fn plan_growth(&mut self, required: u32) -> Result<(), Error> {
        let mut next = self.wanted.max(1);
        while next < required {
            next = next.checked_mul(2).ok_or_else(|| {
                Error::Gpu(format!(
                    "glyph atlas growth past u32 range for {required}px glyph"
                ))
            })?;
        }
        if next > self.max_size {
            return Err(Error::Gpu(format!(
                "glyph {required}px exceeds the adapter's maximum atlas size {max}",
                max = self.max_size
            )));
        }
        self.wanted = next;
        Ok(())
    }

    /// Creates the atlas texture at [`GlyphAtlas::wanted`] if missing or
    /// stale, refilling every existing slot at unchanged coordinates.
    /// (Infallible today: `write_texture` reports errors through the
    /// device's error handler, not a `Result`.)
    fn ensure_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self
            .texture
            .as_ref()
            .is_some_and(|(texture, _)| texture.size().width == self.wanted)
        {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rustium-glyph-atlas"),
            size: wgpu::Extent3d {
                width: self.wanted,
                height: self.wanted,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ATLAS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.texture = Some((texture, view));
        // Refill every slot at its unchanged coordinates.
        for data in self.slots.values() {
            GlyphAtlas::write(
                queue,
                &self.texture.as_ref().expect("just created").0,
                &data.slot,
                &data.coverage,
            );
        }
    }

    /// Writes one slot's coverage bytes into the atlas texture.
    fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, slot: &Slot, coverage: &[u8]) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: slot.x,
                    y: slot.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            coverage,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(slot.w),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: slot.w,
                height: slot.h,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// The GPU renderer (ADR-0010). Consumes display lists and either reads
/// the composited canvas back to host memory ([`GpuRenderer::paint`],
/// the parity/test path) or presents it on a window surface
/// ([`GpuRenderer::present`]).
///
/// Construction fails loudly (`Error::Gpu`) without a usable GPU
/// adapter; there is no silent fallback to the software raster — the
/// caller chooses the backend (ADR-0005).
pub struct GpuRenderer<'window> {
    /// The wgpu instance (created per renderer; cheap relative to a
    /// frame).
    #[allow(dead_code)] // kept alive: surfaces borrow from it
    instance: wgpu::Instance,
    /// The selected adapter.
    adapter: wgpu::Adapter,
    /// The logical device.
    device: wgpu::Device,
    /// The command/upload queue.
    queue: wgpu::Queue,
    /// The composite compute pipeline.
    composite_pipeline: wgpu::ComputePipeline,
    /// The composite bind group layout (bind groups are rebuilt when
    /// resources change).
    composite_bgl: wgpu::BindGroupLayout,
    /// The presentation blit pipeline (`None` for headless renderers).
    blit_pipeline: Option<wgpu::RenderPipeline>,
    /// The blit bind group layout.
    blit_bgl: wgpu::BindGroupLayout,
    /// The glyph coverage atlas.
    atlas: GlyphAtlas,
    /// The RGBA8 image atlas (rebuilt per frame from `<img>` data).
    image_atlas: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The composited canvas texture (recreated when the canvas size
    /// changes) and its binding view.
    canvas: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The size the canvas texture was created for.
    canvas_size: (u32, u32),
    /// Per-frame storage buffers and the bind group built from them.
    buffers: FrameBuffers,
    /// The presentation surface (window path only).
    surface: Option<wgpu::Surface<'window>>,
    /// The surface configuration (format/size) currently applied.
    surface_config: Option<wgpu::SurfaceConfiguration>,
}

/// Per-frame GPU storage buffers (instances, scanline buckets), the
/// bind group that wires them to the composite shader, and the readback
/// staging buffer.
#[derive(Debug)]
struct FrameBuffers {
    /// Instance bytes buffer (`None` until first use).
    instances: Option<wgpu::Buffer>,
    /// Capacity of the instances buffer in bytes.
    instance_cap: u64,
    /// Row-bucket items buffer (`u32` instance indices).
    row_items: Option<wgpu::Buffer>,
    /// Capacity of the row-items buffer in bytes.
    row_item_cap: u64,
    /// Row offsets buffer (CSR prefix sums, `canvas_h + 1` entries).
    row_offsets: Option<wgpu::Buffer>,
    /// Capacity of the row-offsets buffer in bytes.
    row_offset_cap: u64,
    /// The last composite bind group built, tagged with the resource
    /// generation it references (rebuilt when any resource is replaced).
    bind_group: Option<(u64, wgpu::BindGroup)>,
    /// Monotonic resource-generation counter.
    generation: u64,
    /// The readback staging buffer, tagged with its capacity in bytes.
    readback: Option<(u64, wgpu::Buffer)>,
}

impl FrameBuffers {
    /// Empty state for a fresh renderer.
    fn new() -> Self {
        Self {
            instances: None,
            instance_cap: 0,
            row_items: None,
            row_item_cap: 0,
            row_offsets: None,
            row_offset_cap: 0,
            bind_group: None,
            generation: 0,
            readback: None,
        }
    }
}

/// Returns the buffer from `slot` if it holds at least `needed` bytes;
/// otherwise creates a larger buffer (at least double the previous
/// capacity), records it, and bumps `generation` so bind groups rebuild.
fn ensure_buffer(
    slot: &mut Option<wgpu::Buffer>,
    cap: &mut u64,
    needed: u64,
    device: &wgpu::Device,
    label: &str,
    generation: &mut u64,
) -> wgpu::Buffer {
    if let Some(buffer) = slot
        && *cap >= needed
    {
        return buffer.clone();
    }
    let size = needed.max((*cap).saturating_mul(2)).max(MIN_BUFFER_BYTES);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    *slot = Some(buffer.clone());
    *cap = size;
    *generation += 1;
    buffer
}

impl<'window> GpuRenderer<'window> {
    /// Creates a headless renderer (no window surface): the adapter and
    /// device are requested without a `compatible_surface`, so a
    /// fallback (software or display-less) adapter is acceptable for
    /// parity tests.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when no adapter/device is available.
    pub fn headless() -> Result<Self, Error> {
        let instance = wgpu::Instance::new(instance_descriptor());
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .map_err(|err| Error::Gpu(format!("no usable GPU adapter: {err}")))?;
        GpuRenderer::from_adapter(instance, adapter, None)
    }

    /// Creates a renderer attached to a window surface described by
    /// `host` (ADR-0010: the only OS boundary the GPU path crosses).
    /// The adapter is required to present on `host`'s surface.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when the surface, adapter or device
    /// cannot be created.
    pub fn for_window<W>(host: &'window W) -> Result<Self, Error>
    where
        W: WindowHost + ?Sized,
    {
        let instance = wgpu::Instance::new(instance_descriptor());
        let surface = instance
            .create_surface(host)
            .map_err(|err| Error::Gpu(format!("creating window surface: {err}")))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|err| Error::Gpu(format!("no GPU adapter for the window surface: {err}")))?;
        GpuRenderer::from_adapter(instance, adapter, Some(surface))
    }

    /// Shared construction: device, pipelines and atlas from an adapter.
    ///
    /// The length is one linear construction sequence (device →
    /// composite pipeline → blit pipeline → atlas); splitting it would
    /// scatter the construction context without clarifying anything.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] on device acquisition or shader/pipeline
    /// creation failure.
    #[allow(clippy::too_many_lines)]
    fn from_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        surface: Option<wgpu::Surface<'window>>,
    ) -> Result<Self, Error> {
        // Request the adapter's full 2D texture-dimension limit so tall
        // documents (canvas height = document height) are representable;
        // larger canvases fail loudly at paint time.
        let max_dimension = adapter.limits().max_texture_dimension_2d;
        let limits = wgpu::Limits {
            max_texture_dimension_2d: max_dimension,
            ..wgpu::Limits::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rustium"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            ..wgpu::DeviceDescriptor::default()
        }))
        .map_err(|err| Error::Gpu(format!("GPU device request failed: {err}")))?;

        let composite_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rustium-composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE_WGSL.into()),
        });
        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rustium-composite-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: CANVAS_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(INSTANCE_BYTES),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(4),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(4),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let composite_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rustium-composite-pipeline"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("rustium-composite-layout"),
                    bind_group_layouts: &[Some(&composite_bgl)],
                    immediate_size: 0,
                }),
            ),
            module: &composite_module,
            entry_point: Some(COMPOSITE_ENTRY),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        // The blit pipeline needs the surface format; build it only on
        // the window path.
        let (blit_pipeline, blit_bgl) = match &surface {
            Some(surface) => {
                let capabilities = surface.get_capabilities(&adapter);
                let format = surface_format(&capabilities);
                let blit_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("rustium-blit"),
                    source: wgpu::ShaderSource::Wgsl(BLIT_WGSL.into()),
                });
                let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("rustium-blit-bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Uint,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    }],
                });
                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("rustium-blit-pipeline"),
                    layout: Some(
                        &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                            label: Some("rustium-blit-layout"),
                            bind_group_layouts: &[Some(&blit_bgl)],
                            immediate_size: 0,
                        }),
                    ),
                    vertex: wgpu::VertexState {
                        module: &blit_module,
                        entry_point: Some(BLIT_VS_ENTRY),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &blit_module,
                        entry_point: Some(BLIT_FS_ENTRY),
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                });
                (Some(pipeline), blit_bgl)
            }
            None => (
                None,
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("rustium-blit-bgl-headless"),
                    entries: &[],
                }),
            ),
        };

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            composite_pipeline,
            composite_bgl,
            blit_pipeline,
            blit_bgl,
            atlas: GlyphAtlas::new(max_dimension),
            image_atlas: None,
            canvas: None,
            canvas_size: (0, 0),
            buffers: FrameBuffers::new(),
            surface,
            surface_config: None,
        })
    }

    /// Composites the display list onto the GPU canvas (batched
    /// instances + scanline buckets + one compute dispatch). Shared by
    /// [`GpuRenderer::paint`] and [`GpuRenderer::present`]; returns the
    /// canvas size.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when the canvas exceeds the adapter's
    /// texture limits or a GPU resource cannot be created.
    fn composite(&mut self, list: &DisplayList, viewport: Size) -> Result<(u32, u32), Error> {
        // Canvas dimensions: identical expressions to `Raster::paint`.
        let canvas_w = viewport.width.max(0.0) as u32;
        let canvas_h = viewport.height.max(list.size.height).max(0.0) as u32;
        if canvas_w == 0 || canvas_h == 0 {
            return Ok((canvas_w, canvas_h));
        }
        let max_dimension = self.adapter.limits().max_texture_dimension_2d;
        if canvas_w > max_dimension || canvas_h > max_dimension {
            return Err(Error::Gpu(format!(
                "canvas {canvas_w}x{canvas_h} exceeds the adapter's maximum texture dimension {max_dimension}"
            )));
        }

        // Build instances in document order (rects, per-character glyphs
        // and image blits; the atlases fill in here).
        let mut instances = Vec::new();
        let mut spans = Vec::new(); // (first_row, last_row) per instance
        // Image-like items in document order. Decoded images are
        // cloned into the owned list; vector items are rasterized on
        // the CPU with the shared `rustium-svg` rasterizer (ADR-0051)
        // — the same rasterize-then-blit pattern glyphs use — so both
        // backends produce byte-identical pixels for SVG content.
        let image_items: Vec<rustium_image::ImageData> = list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Image { image, .. } => Some(image.clone()),
                DisplayItem::Vector { rect, paths } => Some(crate::vector_image(*rect, paths)),
                _ => None,
            })
            .collect();
        let image_refs: Vec<&rustium_image::ImageData> = image_items.iter().collect();
        let placements = self.ensure_image_atlas(&image_refs)?;
        let mut image_index = 0usize;
        for item in &list.items {
            match item {
                DisplayItem::Rect { rect, color } => {
                    rect_instance(rect, *color, canvas_w, canvas_h, &mut instances, &mut spans);
                }
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    color,
                    font_size,
                } => {
                    self.text_instances(
                        *x,
                        *y,
                        text,
                        *color,
                        *font_size,
                        canvas_w,
                        canvas_h,
                        &mut instances,
                        &mut spans,
                    )?;
                }
                DisplayItem::Image { rect, .. } | DisplayItem::Vector { rect, .. } => {
                    let (ax, ay) = placements[image_index];
                    image_index += 1;
                    Self::image_instance(
                        rect,
                        &image_items[image_index - 1],
                        ax,
                        ay,
                        canvas_w,
                        canvas_h,
                        &mut instances,
                        &mut spans,
                    );
                }
            }
        }
        // Scanline buckets: document order is preserved by construction
        // (instances are appended to each row's list in document order).
        let (row_items, row_offsets) = bucket_rows(&spans, canvas_h);

        // The atlas texture must exist even when no glyph was drawn
        // (the shader always binds it).
        self.atlas.ensure_texture(&self.device, &self.queue);
        self.ensure_canvas(canvas_w, canvas_h);

        // Upload the frame's buffers (grown only when needed).
        let instance_bytes = instance_bytes(&instances);
        let row_item_bytes = u32_bytes(&row_items);
        let row_offset_bytes = u32_bytes(&row_offsets);
        let (instances_buffer, row_items_buffer, row_offsets_buffer) =
            self.upload_frame(&instance_bytes, &row_item_bytes, &row_offset_bytes);
        let bind_group =
            self.ensure_bind_group(&instances_buffer, &row_items_buffer, &row_offsets_buffer);

        // One dispatch over the whole canvas; every thread stores its
        // final color, so no clear pass exists.
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustium-composite"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("rustium-composite-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(
                canvas_w.div_ceil(WORKGROUP),
                canvas_h.div_ceil(WORKGROUP),
                1,
            );
        }
        self.queue.submit([encoder.finish()]);
        Ok((canvas_w, canvas_h))
    }

    /// Creates the canvas texture when the size changed (every pixel is
    /// written by the dispatch, so no clear pass is needed).
    fn ensure_canvas(&mut self, canvas_w: u32, canvas_h: u32) {
        if self.canvas_size == (canvas_w, canvas_h) {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rustium-canvas"),
            size: wgpu::Extent3d {
                width: canvas_w,
                height: canvas_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.canvas = Some((texture, view));
        self.canvas_size = (canvas_w, canvas_h);
        self.buffers.generation += 1;
    }

    /// Uploads the frame's serialized buffers, growing (and replacing)
    /// them only when the frame outgrows the current capacity. The
    /// upload itself is a queue operation (no encoder needed).
    fn upload_frame(
        &mut self,
        instance_bytes: &[u8],
        row_item_bytes: &[u8],
        row_offset_bytes: &[u8],
    ) -> (wgpu::Buffer, wgpu::Buffer, wgpu::Buffer) {
        let FrameBuffers {
            instances: instances_slot,
            instance_cap,
            row_items: row_items_slot,
            row_item_cap,
            row_offsets: row_offsets_slot,
            row_offset_cap,
            generation,
            ..
        } = &mut self.buffers;
        let instances_buffer = ensure_buffer(
            instances_slot,
            instance_cap,
            instance_bytes.len() as u64,
            &self.device,
            "rustium-instances",
            generation,
        );
        let row_items_buffer = ensure_buffer(
            row_items_slot,
            row_item_cap,
            row_item_bytes.len() as u64,
            &self.device,
            "rustium-row-items",
            generation,
        );
        let row_offsets_buffer = ensure_buffer(
            row_offsets_slot,
            row_offset_cap,
            row_offset_bytes.len() as u64,
            &self.device,
            "rustium-row-offsets",
            generation,
        );
        self.queue
            .write_buffer(&instances_buffer, 0, instance_bytes);
        self.queue
            .write_buffer(&row_items_buffer, 0, row_item_bytes);
        self.queue
            .write_buffer(&row_offsets_buffer, 0, row_offset_bytes);
        (instances_buffer, row_items_buffer, row_offsets_buffer)
    }

    /// Returns the composite bind group, rebuilding it when any bound
    /// resource was replaced since the last frame (canvas, atlas or a
    /// grown buffer).
    fn ensure_bind_group(
        &mut self,
        instances_buffer: &wgpu::Buffer,
        row_items_buffer: &wgpu::Buffer,
        row_offsets_buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let generation = self.buffers.generation;
        if let Some((version, group)) = &self.buffers.bind_group
            && *version == generation
        {
            return group.clone();
        }
        let (_, canvas_view) = self.canvas.as_ref().expect("canvas ensured");
        let (_, atlas_view) = self.atlas.texture.as_ref().expect("atlas ensured");
        let (_, image_view) = self.image_atlas.as_ref().expect("image atlas ensured");
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rustium-composite-bind-group"),
            layout: &self.composite_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(canvas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: instances_buffer,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: row_items_buffer,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: row_offsets_buffer,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(image_view),
                },
            ],
        });
        self.buffers.bind_group = Some((generation, group.clone()));
        group
    }

    /// Rebuilds the RGBA8 image atlas from this frame's images and
    /// returns each image's slot origin (parallel to `images`). The
    /// atlas is created once with a 1×1 placeholder when no images are
    /// present so the bind group always has a valid view.
    #[allow(clippy::too_many_lines)]
    fn ensure_image_atlas(
        &mut self,
        images: &[&rustium_image::ImageData],
    ) -> Result<Vec<(u32, u32)>, Error> {
        if images.is_empty() {
            if self.image_atlas.is_none() {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("rustium-image-atlas-empty"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: IMAGE_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &[0, 0, 0, 0],
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4),
                        rows_per_image: Some(1),
                    },
                    wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                self.image_atlas = Some((texture, view));
            }
            return Ok(Vec::new());
        }

        // Shelf packing, rebuilt every frame: correct first, and the
        // number of images in a document is small. The starting square
        // side comes from the total area and the widest image; if the
        // shelf layout still does not fit, the side doubles and the
        // (pure) placement computation retries. Uploads happen only
        // after a fitting layout is known, so a failed layout can
        // never half-fill a texture.
        let total: u64 = images
            .iter()
            .map(|image| u64::from(image.width) * u64::from(image.height))
            .sum();
        let widest = images.iter().map(|image| image.width).max().unwrap_or(0);
        let mut side = ((total as f64).sqrt().ceil() as u32 + 4).max(widest).max(1);
        let max_dimension = self.adapter.limits().max_texture_dimension_2d;
        let placements = loop {
            if side > max_dimension {
                return Err(Error::Gpu(format!(
                    "image atlas {side}x{side} exceeds adapter limit {max_dimension}"
                )));
            }
            match pack_shelf(images, side) {
                Some(placements) => break placements,
                None => side = side.saturating_mul(2),
            }
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rustium-image-atlas"),
            size: wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IMAGE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (image, &(shelf_x, shelf_y)) in images.iter().zip(&placements) {
            // `write_texture` requires rows aligned to 256 bytes; pad
            // each row explicitly (never feed uninitialized bytes).
            let row_bytes = image.width as usize * 4;
            let padded = row_bytes.div_ceil(256) * 256;
            let mut upload = vec![0u8; padded * image.height as usize];
            for row in 0..image.height as usize {
                upload[row * padded..row * padded + row_bytes]
                    .copy_from_slice(&image.pixels[row * row_bytes..(row + 1) * row_bytes]);
            }
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: shelf_x,
                        y: shelf_y,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &upload,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(image.height),
                },
                wgpu::Extent3d {
                    width: image.width,
                    height: image.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.image_atlas = Some((texture, view));
        self.buffers.generation += 1;
        Ok(placements)
    }

    /// Adds one image instance with the same floor/ceil bounds and
    /// per-pixel source mapping as [`Raster::draw_image`].
    #[allow(clippy::too_many_arguments)]
    fn image_instance(
        rect: &Rect,
        image: &rustium_image::ImageData,
        ax: u32,
        ay: u32,
        canvas_w: u32,
        canvas_h: u32,
        instances: &mut Vec<Instance>,
        spans: &mut Vec<(u32, u32)>,
    ) {
        let left = rect.x.floor().max(0.0) as u32;
        let top = rect.y.floor().max(0.0) as u32;
        let right = (rect.x + rect.w).ceil().min(canvas_w as f32) as u32;
        let bottom = (rect.y + rect.h).ceil().min(canvas_h as f32) as u32;
        if left >= right || top >= bottom {
            return;
        }
        instances.push(Instance {
            x0: left as i32,
            y0: top as i32,
            x1: right as i32,
            y1: bottom as i32,
            ax,
            ay,
            // The shader reads the source RGBA from the image atlas and
            // uses `r`/`g` as the image's intrinsic bounds.
            r: image.width,
            g: image.height,
            b: 0,
            a: 0,
            kind: KIND_IMAGE,
            pad: 0,
        });
        spans.push((top, bottom));
    }

    /// Builds one glyph instance per character with ink, walking the pen
    /// exactly like [`crate::Raster::draw_text`]: glyphs whose screen
    /// span cannot touch the canvas are skipped (they paint nothing on
    /// the software path either), and the pen advances for every
    /// character — including missing ones.
    ///
    /// The screen mapping is the software path's *per-pixel* rounding,
    /// emulated exactly (see [`first_painted_index`]): the instance
    /// starts at the first coverage column/row whose rounded pixel is
    /// non-negative, so its affine 1:1 coverage blit reproduces
    /// `(base + index).round()` for every on-screen pixel — including
    /// the half-fraction crossing at pixel 0 that plain "round the
    /// origin once" gets wrong.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when the atlas cannot hold a glyph.
    #[allow(clippy::too_many_arguments)]
    fn text_instances(
        &mut self,
        x: f32,
        baseline_y: f32,
        text: &str,
        color: Color,
        font_size: f32,
        canvas_w: u32,
        canvas_h: u32,
        instances: &mut Vec<Instance>,
        spans: &mut Vec<(u32, u32)>,
    ) -> Result<(), Error> {
        let mut pen_x = x;
        for character in text.chars() {
            if let Some(slot) = self
                .atlas
                .slot(character, font_size, &self.device, &self.queue)?
            {
                let base_x = pen_x + slot.off_x;
                let base_y = baseline_y + slot.off_y;
                // First coverage index the software actually paints:
                // pixels rounding to negative coordinates are clipped
                // by `blend_pixel`.
                let Some(c0) = first_painted_index(base_x, slot.w) else {
                    pen_x += advance(character, font_size);
                    continue;
                };
                let Some(r0) = first_painted_index(base_y, slot.h) else {
                    pen_x += advance(character, font_size);
                    continue;
                };
                // The first painted pixel's rounded screen position; the
                // mapping stays affine from here on (pinned by unit
                // tests against the per-pixel formula).
                let gx0 = (base_x + f32_from(c0)).round() as i32;
                let gy0 = (base_y + f32_from(r0)).round() as i32;
                let gx1 = gx0 + (slot.w - c0) as i32;
                let gy1 = gy0 + (slot.h - r0) as i32;
                // Skip glyphs that cannot touch the canvas (span test in
                // i64 so no overflow is possible).
                if i64::from(gx1) <= 0
                    || i64::from(gx0) >= i64::from(canvas_w)
                    || i64::from(gy1) <= 0
                    || i64::from(gy0) >= i64::from(canvas_h)
                {
                    pen_x += advance(character, font_size);
                    continue;
                }
                instances.push(Instance {
                    x0: gx0,
                    y0: gy0,
                    x1: gx1,
                    y1: gy1,
                    ax: slot.x + c0,
                    ay: slot.y + r0,
                    r: u32::from(color.r),
                    g: u32::from(color.g),
                    b: u32::from(color.b),
                    a: u32::from(color.a),
                    kind: KIND_GLYPH,
                    pad: 0,
                });
                // Rows this glyph covers, clipped to the canvas.
                let first = gy0.max(0) as u32;
                let last = gy1.min(canvas_h as i32).max(0) as u32;
                spans.push((first, last));
            }
            // Missing glyphs advance their measured advance (zero), so
            // the pen always matches the layout's measurement.
            pen_x += advance(character, font_size);
        }
        Ok(())
    }

    /// Paints the display list and reads the canvas back to host memory
    /// (the parity/test path). The result is byte-identical to
    /// [`crate::Raster::paint`] output — pinned by tests, not assumed.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] on any GPU resource or synchronization
    /// failure.
    ///
    /// # Panics
    /// Panics only on an internal invariant violation (the canvas must
    /// exist after `composite` succeeded); display-list-driven
    /// conditions are reported as [`Error::Gpu`] instead.
    pub fn paint(&mut self, list: &DisplayList, viewport: Size) -> Result<GpuFrame, Error> {
        let (canvas_w, canvas_h) = self.composite(list, viewport)?;
        if canvas_w == 0 || canvas_h == 0 {
            return Ok(GpuFrame {
                width: canvas_w,
                height: canvas_h,
                pixels: Vec::new(),
            });
        }
        let row_bytes = (canvas_w * 4).div_ceil(READBACK_ROW_ALIGNMENT) * READBACK_ROW_ALIGNMENT;
        let needed = u64::from(row_bytes) * u64::from(canvas_h);
        // `take` keeps borrow checker happy about the conditional
        // replacement below.
        let taken = self.buffers.readback.take();
        let buffer = match taken {
            Some((cap, buffer)) if cap >= needed => {
                self.buffers.readback = Some((cap, buffer.clone()));
                buffer
            }
            _ => {
                let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("rustium-readback"),
                    size: needed,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
                self.buffers.readback = Some((needed, buffer.clone()));
                buffer
            }
        };
        let canvas_texture = &self.canvas.as_ref().expect("canvas created").0;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustium-readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: canvas_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::default(),
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: canvas_w,
                height: canvas_h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        // Map and copy out, de-padding the 256-aligned rows.
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|err| Error::Gpu(format!("waiting for the readback: {err}")))?;
        receiver
            .recv_timeout(READBACK_TIMEOUT)
            .map_err(|err| Error::Gpu(format!("readback map callback did not run: {err}")))?
            .map_err(|err| Error::Gpu(format!("mapping the readback buffer: {err}")))?;
        let data = slice
            .get_mapped_range()
            .map_err(|err| Error::Gpu(format!("reading the mapped readback: {err}")))?;
        let pixel_count = usize::try_from(u64::from(canvas_w) * u64::from(canvas_h) * 4)
            .expect("canvas pixel bytes fit usize");
        let mut pixels = Vec::with_capacity(pixel_count);
        for row in 0..canvas_h {
            let start = (row * row_bytes) as usize;
            pixels.extend_from_slice(&data[start..start + (canvas_w * 4) as usize]);
        }
        drop(data);
        buffer.unmap();
        Ok(GpuFrame {
            width: canvas_w,
            height: canvas_h,
            pixels,
        })
    }

    /// Composites and presents the display list on the window surface
    /// (the live-window path; ADR-0010). The surface is reconfigured
    /// when `host`'s size changed. Content beyond the composited canvas
    /// shows the canvas background; scrolling does not exist yet
    /// anywhere in the engine.
    ///
    /// # Errors
    /// Returns [`Error::Gpu`] when the renderer is headless, the
    /// surface cannot be (re)configured, or a frame cannot be acquired.
    ///
    /// # Panics
    /// Panics only on an internal invariant violation (the canvas must
    /// exist after `composite` succeeded); surface-driven conditions
    /// are reported as [`Error::Gpu`] instead.
    pub fn present(
        &mut self,
        host: &dyn WindowHost,
        list: &DisplayList,
        viewport: Size,
    ) -> Result<(), Error> {
        let (surface_w, surface_h) = host.inner_size();
        if surface_w == 0 || surface_h == 0 {
            // Minimized window: nothing to present.
            return Ok(());
        }
        // Configure the surface when needed (borrow of `self.surface`
        // ends here, before the mutable composite call below).
        let needs_configure = match &self.surface_config {
            Some(config) => config.width != surface_w || config.height != surface_h,
            None => true,
        };
        if needs_configure {
            let surface = self.surface.as_ref().ok_or_else(|| {
                Error::Gpu(
                    "present requested from a headless renderer (no window surface)".to_string(),
                )
            })?;
            let capabilities = surface.get_capabilities(&self.adapter);
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: surface_format(&capabilities),
                color_space: wgpu::SurfaceColorSpace::Auto,
                width: surface_w,
                height: surface_h,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: *capabilities.alpha_modes.first().ok_or_else(|| {
                    Error::Gpu("surface reports no supported alpha mode".to_string())
                })?,
                view_formats: Vec::new(),
            };
            surface.configure(&self.device, &config);
            self.surface_config = Some(config);
        }

        let (canvas_w, canvas_h) = self.composite(list, viewport)?;
        if canvas_w == 0 || canvas_h == 0 {
            return Ok(());
        }

        let surface = self.surface.as_ref().ok_or_else(|| {
            Error::Gpu("present requested from a headless renderer (no window surface)".to_string())
        })?;
        // `get_current_texture` reports acquisition outcomes directly
        // (wgpu 30): proceed on success, skip on transient statuses,
        // fail loudly on lost/validation errors.
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                // Transient: nothing to present this frame.
                return Ok(());
            }
            status => {
                return Err(Error::Gpu(format!(
                    "acquiring surface texture: {status:?} (reconfigure the surface and retry)"
                )));
            }
        };
        let frame_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let blit_pipeline = self.blit_pipeline.as_ref().ok_or_else(|| {
            Error::Gpu("blit pipeline missing on a windowed renderer (internal error)".to_string())
        })?;
        let canvas_view = &self
            .canvas
            .as_ref()
            .map(|(_, view)| view)
            .expect("canvas created by composite");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rustium-present"),
            });
        // Blit the composited canvas onto the surface: integer loads, no
        // filtering; texels beyond the canvas show the canvas background.
        {
            let blit_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rustium-blit-bind-group"),
                layout: &self.blit_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(canvas_view),
                }],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rustium-blit-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(blit_pipeline);
            pass.set_bind_group(0, &blit_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(())
    }
}

/// Pure shelf packing of images into a `side` x `side` square:
/// returns the `(x, y)` origin of every image in order, or `None`
/// when the layout does not fit (the caller then doubles `side`).
/// Keeping this side-effect free guarantees a failed layout never
/// uploads anything.
fn pack_shelf(images: &[&rustium_image::ImageData], side: u32) -> Option<Vec<(u32, u32)>> {
    let mut placements = Vec::with_capacity(images.len());
    let (mut shelf_x, mut shelf_y, mut shelf_h) = (0u32, 0u32, 0u32);
    for image in images {
        if image.width > side || image.height > side {
            return None;
        }
        if shelf_x + image.width > side {
            shelf_x = 0;
            shelf_y += shelf_h;
            shelf_h = 0;
        }
        if shelf_y + image.height > side {
            return None;
        }
        placements.push((shelf_x, shelf_y));
        shelf_x += image.width;
        shelf_h = shelf_h.max(image.height);
    }
    Some(placements)
}

/// Builds one rect instance with bounds copied verbatim from
/// [`crate::Raster::fill_rect`] (rounding outward via floor/ceil, clip
/// to canvas, saturating `as u32`). Instances whose span cannot touch
/// the canvas are skipped — such rects paint nothing on the software
/// path either.
fn rect_instance(
    rect: &Rect,
    color: Color,
    canvas_w: u32,
    canvas_h: u32,
    instances: &mut Vec<Instance>,
    spans: &mut Vec<(u32, u32)>,
) {
    // Identical expressions to `Raster::fill_rect`.
    let left = rect.x.floor().max(0.0) as u32;
    let top = rect.y.floor().max(0.0) as u32;
    let right = (rect.x + rect.w).ceil().min(canvas_w as f32) as u32;
    let bottom = (rect.y + rect.h).ceil().min(canvas_h as f32) as u32;
    if left >= right || top >= bottom {
        return;
    }
    instances.push(Instance {
        x0: left as i32,
        y0: top as i32,
        x1: right as i32,
        y1: bottom as i32,
        ax: 0,
        ay: 0,
        r: u32::from(color.r),
        g: u32::from(color.g),
        b: u32::from(color.b),
        a: u32::from(color.a),
        kind: KIND_RECT,
        pad: 0,
    });
    spans.push((top, bottom));
}

/// Converts a bounded `u32` to `f32`. Every converted value in this
/// module is canvas-bounded (≤ 65536, far inside f32's exact-integer
/// range of 2²⁴), so the conversion is exact.
#[allow(clippy::cast_precision_loss)]
fn f32_from(value: u32) -> f32 {
    value as f32
}

/// Returns the smallest coverage index `c` in `[0, count)` whose
/// software pixel `(base + c).round()` is non-negative — the first
/// index the software `blend_pixel` actually paints (it clips pixels
/// with negative coordinates) — or `None` when the whole run maps
/// off-screen.
///
/// `round(x) ≥ 0 ⟺ x > -0.5` (round-half-away sends -0.5 to -1), so
/// the threshold index is the smallest integer strictly greater than
/// `-0.5 - base`. From that index on, the software's per-pixel
/// `round(base + c)` is affine in `c` — including the half-fraction
/// case where a run crosses pixel 0 (`round(-2.5 + 3) = 1` while
/// `round(-2.5) + 3 = 0`), which is exactly why the glyph origin is
/// *not* simply rounded once. Pinned by unit tests against the
/// per-pixel formula.
fn first_painted_index(base: f32, count: u32) -> Option<u32> {
    let threshold = -0.5 - base; // smallest painted index must be > threshold
    let index = if threshold < 0.0 {
        0.0
    } else {
        threshold.floor() + 1.0
    };
    if index >= f32_from(count) {
        None
    } else {
        // `index` is an exact small non-negative integer (every `base`
        // is bounded by the canvas, well inside f32's exact range), so
        // the conversion is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(index as u32)
    }
}

/// Serializes instances into the GPU storage-buffer byte layout: 12
/// native-`u32` slots per instance, exactly matching `struct Instance`
/// in `composite.wgsl` (alignment 4, size 48).
fn instance_bytes(instances: &[Instance]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(instances.len() * INSTANCE_BYTES as usize);
    for instance in instances {
        bytes.extend_from_slice(&instance.x0.to_ne_bytes());
        bytes.extend_from_slice(&instance.y0.to_ne_bytes());
        bytes.extend_from_slice(&instance.x1.to_ne_bytes());
        bytes.extend_from_slice(&instance.y1.to_ne_bytes());
        bytes.extend_from_slice(&instance.ax.to_ne_bytes());
        bytes.extend_from_slice(&instance.ay.to_ne_bytes());
        bytes.extend_from_slice(&instance.r.to_ne_bytes());
        bytes.extend_from_slice(&instance.g.to_ne_bytes());
        bytes.extend_from_slice(&instance.b.to_ne_bytes());
        bytes.extend_from_slice(&instance.a.to_ne_bytes());
        bytes.extend_from_slice(&instance.kind.to_ne_bytes());
        bytes.extend_from_slice(&instance.pad.to_ne_bytes());
    }
    bytes
}

/// Serializes `u32`s natively (the GPU reads the same endianness as the
/// CPU on every supported target).
fn u32_bytes(values: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for value in values {
        bytes.extend_from_slice(&value.to_ne_bytes());
    }
    bytes
}

/// Builds the scanline buckets (CSR): `row_offsets[y]..row_offsets[y+1]`
/// indexes `row_items`, holding instance indices in document order for
/// every row whose span covers it. `spans` holds `(first, last)` rows
/// (exclusive end) per instance, in document order.
fn bucket_rows(spans: &[(u32, u32)], canvas_h: u32) -> (Vec<u32>, Vec<u32>) {
    let mut counts = vec![0u32; canvas_h as usize];
    for &(first, last) in spans {
        for row in first..last.min(canvas_h) {
            counts[row as usize] += 1;
        }
    }
    let mut row_offsets = Vec::with_capacity(canvas_h as usize + 1);
    let mut total = 0u32;
    for count in &counts {
        row_offsets.push(total);
        total += *count;
    }
    row_offsets.push(total);
    let mut row_items = vec![0u32; total as usize];
    let mut cursor = row_offsets[..canvas_h as usize].to_vec();
    for (index, &(first, last)) in spans.iter().enumerate() {
        for row in first..last.min(canvas_h) {
            let slot = &mut cursor[row as usize];
            row_items[*slot as usize] = index as u32;
            *slot += 1;
        }
    }
    (row_items, row_offsets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_rows_preserves_document_order_per_row() {
        // Instance 0 covers rows 0..2, instance 1 covers rows 1..3,
        // instance 2 covers row 2..3. Within each row, indices must
        // appear in document order.
        let (items, offsets) = bucket_rows(&[(0, 2), (1, 3), (2, 3)], 4);
        assert_eq!(offsets, [0, 1, 3, 5, 5]);
        assert_eq!(items, [0, 0, 1, 1, 2]);
    }

    #[test]
    fn bucket_rows_clips_and_handles_empty_spans() {
        // A span past the canvas and an empty span contribute nothing;
        // the last instance still buckets in document order.
        let (items, offsets) = bucket_rows(&[(3, 9), (2, 2), (1, 3)], 3);
        assert_eq!(offsets, [0, 0, 1, 2]);
        assert_eq!(items, [2, 2]);
    }

    #[test]
    fn bucket_rows_empty_canvas() {
        let (items, offsets) = bucket_rows(&[], 0);
        assert_eq!(items.len(), 0);
        assert_eq!(offsets, [0]);
    }

    #[test]
    fn pack_shelf_rejects_oversized_and_overflowing_layouts() {
        // Regression: an image wider than the square side must fail
        // packing (the caller doubles the side) instead of uploading
        // past the texture edge.
        let wide =
            rustium_image::ImageData::from_rgba(120, 80, vec![0; 120 * 80 * 4]).expect("image");
        let images = [&wide];
        assert_eq!(pack_shelf(&images, 102), None);
        assert_eq!(pack_shelf(&images, 120), Some(vec![(0, 0)]));
        let tall =
            rustium_image::ImageData::from_rgba(10, 30, vec![0; 10 * 30 * 4]).expect("image");
        let stack = [&tall, &tall, &tall];
        // Three 10-wide images fit one 30-wide shelf; at side 29 the
        // third wraps to a second shelf that does not fit vertically.
        assert_eq!(pack_shelf(&stack, 29), None);
        assert_eq!(pack_shelf(&stack, 30), Some(vec![(0, 0), (10, 0), (20, 0)]));
    }

    #[test]
    fn instance_bytes_layout_matches_wgsl() {
        let instance = Instance {
            x0: -3,
            y0: 7,
            x1: 10,
            y1: 20,
            ax: 100,
            ay: 200,
            r: 1,
            g: 2,
            b: 3,
            a: 4,
            kind: KIND_GLYPH,
            pad: 0,
        };
        let bytes = instance_bytes(&[instance]);
        assert_eq!(bytes.len(), 48);
        // Read back natively: field order must match the WGSL struct.
        let u32s: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_ne_bytes(*chunk))
            .collect();
        let expected_i32s = [-3i32, 7, 10, 20];
        for (index, expected) in expected_i32s.iter().enumerate() {
            assert_eq!(u32s[index], *expected as u32, "field {index}");
        }
        assert_eq!(u32s[4], 100);
        assert_eq!(u32s[5], 200);
        assert_eq!(&u32s[6..10], &[1, 2, 3, 4]);
        assert_eq!(u32s[10], KIND_GLYPH);
        assert_eq!(u32s[11], 0);
    }

    #[test]
    fn glyph_instance_mapping_matches_per_pixel_software_rounding() {
        // The GPU instance maps screen pixel `x0 + (c - c0)` to atlas
        // column `c` for the indices the software paints. The software
        // path paints exactly `(base + c).round()` per pixel and clips
        // negative pixels. These must agree for every sampled base —
        // including the half-fraction crossing at pixel 0
        // (`round(-2.5 + 3) = 1` but `round(-2.5) + 3 = 0`), which is
        // why the origin is not rounded once.
        for &base in &[
            -4.5f32, -2.5, -1.5, -0.5, -0.3, 0.0, 0.5, 1.5, 2.5, 3.25, 10.75, 100.5,
        ] {
            let count = 8u32;
            let first = first_painted_index(base, count);
            match first {
                None => {
                    // Every index maps off-screen.
                    for c in 0..count {
                        assert!(
                            (base + f32_from(c)).round() < 0.0,
                            "base {base}, index {c} painted but run reported off-screen"
                        );
                    }
                }
                Some(c0) => {
                    let origin = (base + f32_from(c0)).round() as i64;
                    // Indices before c0 paint nothing (negative pixels).
                    for c in 0..c0 {
                        assert!(
                            (base + f32_from(c)).round() < 0.0,
                            "base {base}: index {c} < c0 paints on the software path"
                        );
                    }
                    // Indices from c0 on are affine in the instance.
                    for c in c0..count {
                        let software = (base + f32_from(c)).round() as i64;
                        assert_eq!(
                            software,
                            origin + i64::from(c - c0),
                            "base {base}: index {c} diverges"
                        );
                    }
                }
            }
        }
    }
}
