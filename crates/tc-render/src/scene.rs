use crate::anchor_pass::{render_anchor_layers, AnchorAssets};
use crate::gpu::{read_texture_rgba, GpuContext, RenderError};
use crate::overlay_pass::render_overlay2d_layers;
use crate::postfx_pass::{render_vignette_and_grain_pass, render_watermark_pass};
use crate::subtitle_pass::render_subtitles_pass;
use crate::terrain::{is_3d_relief_active, ElevationField};
use crate::tiles_pass::{frustum_for_camera, render_tiles_pass, BackgroundCache};
use crate::vector_pass::{render_graticule, render_vector_layers};
use rayon::prelude::*;
use std::sync::Arc;
use tc_anim::camera::{CameraState, ProjectionBlend};
use tc_core::project::{
    GlobeAtmosphere, GraticuleSettings, MapBackground, MapStyle, PostFxSettings, Scene,
    SubtitleCue, SubtitleStyle, TerrainSettings,
};
use tc_tiles::basemap::BasemapSpec;
use tc_tiles::fetcher::TileManager;
use tiny_skia::Pixmap;

#[derive(Debug, Clone, Copy)]
pub struct RenderConfig {
    pub width: u32,
    pub height: u32,
    pub draft: bool,
}

const FULLSCREEN_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    return vec4<f32>(pos[idx], 0.0, 1.0);
}

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var frame_samp: sampler;

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(frame_tex));
    let uv = pos.xy / dims;
    return textureSample(frame_tex, frame_samp, uv);
}
"#;

/// Linearly blend `src` over `dst` in-place using Rayon across RGBA bytes.
/// Safe for premultiplied RGBA pixmaps returned by `tiny_skia`.
pub fn blend_pixmaps_rgba(dst: &mut Pixmap, src: &Pixmap, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 1e-6 {
        return;
    }
    let dst_data = dst.data_mut();
    let src_data = src.data();
    let len = dst_data.len().min(src_data.len());
    if a >= 1.0 - 1e-6 {
        dst_data[..len].copy_from_slice(&src_data[..len]);
        return;
    }
    let inv = 1.0 - a;
    dst_data[..len]
        .par_chunks_mut(4096)
        .zip(src_data[..len].par_chunks(4096))
        .for_each(|(dc, sc)| {
            for (d, s) in dc.iter_mut().zip(sc.iter()) {
                *d = (*d as f32 * inv + *s as f32 * a).round().clamp(0.0, 255.0) as u8;
            }
        });
}

pub struct CpuFrameRenderer {
    assets: AnchorAssets,
    bg_cache: BackgroundCache,
    scratch_pixmap: Option<Pixmap>,
    last_elevation: Option<Arc<ElevationField>>,
}

impl Default for CpuFrameRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuFrameRenderer {
    pub fn new() -> Self {
        Self {
            assets: AnchorAssets::new(),
            bg_cache: BackgroundCache::default(),
            scratch_pixmap: None,
            last_elevation: None,
        }
    }

    /// Last rendered `ElevationField` (present only when `terrain.enabled == true`).
    pub fn last_elevation(&self) -> Option<Arc<ElevationField>> {
        self.last_elevation.clone()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compose_pixmap(
        &mut self,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        counter_time_s: Option<f64>,
    ) -> Pixmap {
        self.compose_pixmap_tile_draft(
            scene,
            time_s,
            cam,
            basemap,
            tiles,
            rt,
            background,
            map_style,
            post_fx,
            frame_seed,
            subtitles,
            subtitle_style,
            subtitle_time_s,
            projection,
            atmosphere,
            terrain,
            graticule,
            cfg,
            cfg.draft,
            counter_time_s,
        )
    }

    /// Same as `compose_pixmap`, but allows using `stride = 2` (`tile_draft = true`) strictly on
    /// the tile passes (e.g. during live playback crossfades or dragging) while keeping `vignette`,
    /// `grain`, `subtitles`, and `watermark` matched to `cfg.draft` so overlays never flicker.
    #[allow(clippy::too_many_arguments)]
    pub fn compose_pixmap_tile_draft(
        &mut self,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        tile_draft: bool,
        counter_time_s: Option<f64>,
    ) -> Pixmap {
        let w = cfg.width.max(1);
        let h = cfg.height.max(1);
        let mut pixmap = Pixmap::new(w, h).expect("pixmap");
        let a = projection.blend.clamp(0.0, 1.0);
        let blending = projection.from != projection.to && a > 1e-4 && a < 1.0 - 1e-4;

        let elev_arc = if terrain.enabled {
            let frustums = if blending {
                vec![
                    frustum_for_camera(cam, w, h, basemap.max_zoom, projection.from),
                    frustum_for_camera(cam, w, h, basemap.max_zoom, projection.to),
                ]
            } else {
                let mode = if a >= 1.0 - 1e-4 {
                    projection.to
                } else {
                    projection.from
                };
                vec![frustum_for_camera(cam, w, h, basemap.max_zoom, mode)]
            };
            let field = Arc::new(ElevationField::load_for_frustums(
                &frustums,
                tiles,
                rt,
                terrain.exaggeration,
            ));
            self.last_elevation = Some(field.clone());
            Some(field)
        } else {
            self.last_elevation = None;
            None
        };
        let elev_ref = elev_arc.as_deref();
        let relief_active =
            is_3d_relief_active(terrain, cam, cfg.draft) && elev_ref.is_some_and(|e| !e.is_empty());
        let drape_elev = relief_active.then_some(elev_ref).flatten();

        if !blending {
            let mode = if a >= 1.0 - 1e-4 {
                projection.to
            } else {
                projection.from
            };
            render_tiles_pass(
                &mut pixmap,
                cam,
                basemap,
                tiles,
                rt,
                tile_draft,
                background,
                map_style,
                post_fx,
                cfg.draft,
                mode,
                atmosphere,
                terrain,
                elev_ref,
                relief_active,
                &mut self.bg_cache,
            );
            render_graticule(&mut pixmap, cam, graticule, mode);
            render_vector_layers(
                &mut pixmap,
                cam,
                scene,
                time_s,
                mode,
                drape_elev,
                &mut self.assets,
                Some(tiles.flags()),
                rt,
            );
            render_anchor_layers(
                &mut pixmap,
                cam,
                scene,
                time_s,
                &mut self.assets,
                mode,
                drape_elev,
                counter_time_s,
                Some(tiles.flags()),
                rt,
            );
        } else {
            render_tiles_pass(
                &mut pixmap,
                cam,
                basemap,
                tiles,
                rt,
                tile_draft,
                background,
                map_style,
                post_fx,
                cfg.draft,
                projection.from,
                atmosphere,
                terrain,
                elev_ref,
                relief_active,
                &mut self.bg_cache,
            );
            render_graticule(&mut pixmap, cam, graticule, projection.from);
            render_vector_layers(
                &mut pixmap,
                cam,
                scene,
                time_s,
                projection.from,
                drape_elev,
                &mut self.assets,
                Some(tiles.flags()),
                rt,
            );
            render_anchor_layers(
                &mut pixmap,
                cam,
                scene,
                time_s,
                &mut self.assets,
                projection.from,
                drape_elev,
                counter_time_s,
                Some(tiles.flags()),
                rt,
            );

            let mut pixmap_to = self
                .scratch_pixmap
                .take()
                .filter(|p| p.width() == w && p.height() == h)
                .unwrap_or_else(|| Pixmap::new(w, h).expect("pixmap_to"));
            render_tiles_pass(
                &mut pixmap_to,
                cam,
                basemap,
                tiles,
                rt,
                tile_draft,
                background,
                map_style,
                post_fx,
                cfg.draft,
                projection.to,
                atmosphere,
                terrain,
                elev_ref,
                relief_active,
                &mut self.bg_cache,
            );
            render_graticule(&mut pixmap_to, cam, graticule, projection.to);
            render_vector_layers(
                &mut pixmap_to,
                cam,
                scene,
                time_s,
                projection.to,
                drape_elev,
                &mut self.assets,
                Some(tiles.flags()),
                rt,
            );
            render_anchor_layers(
                &mut pixmap_to,
                cam,
                scene,
                time_s,
                &mut self.assets,
                projection.to,
                drape_elev,
                counter_time_s,
                Some(tiles.flags()),
                rt,
            );

            blend_pixmaps_rgba(&mut pixmap, &pixmap_to, a);
            self.scratch_pixmap = Some(pixmap_to);
        }
        render_vignette_and_grain_pass(&mut pixmap, post_fx, frame_seed, cfg.draft);
        render_overlay2d_layers(&mut pixmap, scene, time_s, &mut self.assets, Some(tiles.flags()), rt);
        render_subtitles_pass(&mut pixmap, subtitles, subtitle_style, subtitle_time_s);
        render_watermark_pass(&mut pixmap, post_fx, &mut self.assets);
        pixmap
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_rgba_bytes(
        &mut self,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        counter_time_s: Option<f64>,
    ) -> Vec<u8> {
        let pixmap = self.compose_pixmap(
            scene,
            time_s,
            cam,
            basemap,
            tiles,
            None,
            background,
            map_style,
            post_fx,
            frame_seed,
            subtitles,
            subtitle_style,
            subtitle_time_s,
            projection,
            atmosphere,
            terrain,
            graticule,
            cfg,
            counter_time_s,
        );
        pixmap.data().to_vec()
    }
}

pub struct SceneRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    cpu: CpuFrameRenderer,
    upload_tex: Option<(wgpu::Texture, u32, u32)>,
}

impl SceneRenderer {
    pub fn new(device: &wgpu::Device, _queue: &wgpu::Queue, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("TerraCraft Fullscreen Shader"),
            source: wgpu::ShaderSource::Wgsl(FULLSCREEN_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Frame Bind Group Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Frame Pipeline Layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Frame Pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            pipeline,
            bind_group_layout,
            sampler,
            cpu: CpuFrameRenderer::new(),
            upload_tex: None,
        }
    }

    pub fn last_elevation(&self) -> Option<Arc<ElevationField>> {
        self.cpu.last_elevation()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compose_pixmap(
        &mut self,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        counter_time_s: Option<f64>,
    ) -> Pixmap {
        self.cpu.compose_pixmap(
            scene,
            time_s,
            cam,
            basemap,
            tiles,
            rt,
            background,
            map_style,
            post_fx,
            frame_seed,
            subtitles,
            subtitle_style,
            subtitle_time_s,
            projection,
            atmosphere,
            terrain,
            graticule,
            cfg,
            counter_time_s,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compose_pixmap_tile_draft(
        &mut self,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        tile_draft: bool,
        counter_time_s: Option<f64>,
    ) -> Pixmap {
        self.cpu.compose_pixmap_tile_draft(
            scene,
            time_s,
            cam,
            basemap,
            tiles,
            rt,
            background,
            map_style,
            post_fx,
            frame_seed,
            subtitles,
            subtitle_style,
            subtitle_time_s,
            projection,
            atmosphere,
            terrain,
            graticule,
            cfg,
            tile_draft,
            counter_time_s,
        )
    }

    pub fn render_to_view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        pixmap: &Pixmap,
    ) {
        let w = pixmap.width();
        let h = pixmap.height();
        let needs_new = self
            .upload_tex
            .as_ref()
            .map(|(_, tw, th)| *tw != w || *th != h)
            .unwrap_or(true);
        if needs_new {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Frame Upload Texture"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.upload_tex = Some((tex, w, h));
        }

        let (tex, _, _) = self.upload_tex.as_ref().unwrap();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixmap.data(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Frame Bind Group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Frame Composite Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_rgba_bytes(
        &mut self,
        ctx: &GpuContext,
        scene: &Scene,
        time_s: f64,
        cam: &CameraState,
        basemap: &'static BasemapSpec,
        tiles: &TileManager,
        background: &MapBackground,
        map_style: &MapStyle,
        post_fx: &PostFxSettings,
        frame_seed: u32,
        subtitles: &[SubtitleCue],
        subtitle_style: &SubtitleStyle,
        subtitle_time_s: f64,
        projection: ProjectionBlend,
        atmosphere: &GlobeAtmosphere,
        terrain: &TerrainSettings,
        graticule: &GraticuleSettings,
        cfg: RenderConfig,
        counter_time_s: Option<f64>,
    ) -> Result<Vec<u8>, RenderError> {
        let pixmap = self.compose_pixmap(
            scene,
            time_s,
            cam,
            basemap,
            tiles,
            None,
            background,
            map_style,
            post_fx,
            frame_seed,
            subtitles,
            subtitle_style,
            subtitle_time_s,
            projection,
            atmosphere,
            terrain,
            graticule,
            cfg,
            counter_time_s,
        );
        let out_tex = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Offscreen Export Texture"),
            size: wgpu::Extent3d {
                width: cfg.width,
                height: cfg.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Export Render Encoder"),
        });
        self.render_to_view(&ctx.device, &ctx.queue, &mut encoder, &out_view, &pixmap);
        ctx.queue.submit(Some(encoder.finish()));
        read_texture_rgba(&ctx.device, &ctx.queue, &out_tex, cfg.width, cfg.height)
    }
}
