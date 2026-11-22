//! The canvas uses a single ordered Bevy Mesh2d batch on an offscreen camera.
//! egui lays out text; its atlas is sampled by the same native ordered batch.
use bevy::{
    asset::{RenderAssetUsages, uuid_handle},
    camera::{RenderTarget, ScalingMode, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    mesh::{Indices, MeshVertexBufferLayoutRef},
    prelude::*,
    reflect::TypePath,
    render::render_resource::{
        AsBindGroup, BlendState, Extent3d, PrimitiveTopology, RenderPipelineDescriptor,
        SpecializedMeshPipelineError, TextureDimension, TextureFormat, TextureUsages,
    },
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPlugin},
};
use bevy_egui::{
    EguiGlobalSettings, EguiTextureHandle, EguiUserTextures, PrimaryEguiContext, egui,
};
use conveyor_viewer_shared::canvas::CanvasFrame;

const SHADER: Handle<Shader> = uuid_handle!("b2ec1fd8-30ed-450f-88d7-51a6b3c4072d");
const RESOLVE_SHADER: Handle<Shader> = uuid_handle!("27468361-2f3b-401a-96d5-4c93164859e1");

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct ResolveMaterial {
    #[texture(0)]
    #[sampler(1)]
    image: Handle<Image>,
}

impl Material2d for ResolveMaterial {
    fn fragment_shader() -> ShaderRef {
        RESOLVE_SHADER.into()
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub struct CanvasMaterial {
    #[texture(0)]
    #[sampler(1)]
    atlas: Option<Handle<Image>>,
}

impl Material2d for CanvasMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
    fn specialize(
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if let Some(fragment) = &mut descriptor.fragment {
            for target in fragment.targets.iter_mut().flatten() {
                target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
            }
        }
        Ok(())
    }
}

pub struct NativeCanvasPlugin;
impl Plugin for NativeCanvasPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            Material2dPlugin::<CanvasMaterial>::default(),
            Material2dPlugin::<ResolveMaterial>::default(),
        ));
        app.world_mut()
            .resource_mut::<Assets<Shader>>()
            .insert(
                SHADER.id(),
                Shader::from_wgsl(
                    include_str!("canvas.wgsl"),
                    "embedded://conveyor/canvas.wgsl",
                ),
            )
            .expect("fixed canvas shader asset");
        app.world_mut()
            .resource_mut::<Assets<Shader>>()
            .insert(
                RESOLVE_SHADER.id(),
                Shader::from_wgsl(
                    include_str!("resolve.wgsl"),
                    "embedded://conveyor/resolve.wgsl",
                ),
            )
            .expect("fixed resolve shader asset");
    }
}

#[derive(Resource)]
pub struct NativeCanvas {
    pub texture_id: egui::TextureId,
    image: Handle<Image>,
    display: Handle<Image>,
    mesh: Handle<Mesh>,
    material: Handle<CanvasMaterial>,
    resolve_material: Handle<ResolveMaterial>,
    camera: Entity,
    size: UVec2,
    logical_size: egui::Vec2,
    atlas_size: [usize; 2],
    previous: Vec<egui::epaint::ClippedShape>,
    pub tessellation_ns: u64,
    pub upload_prepare_ns: u64,
    pub vertices: usize,
}

pub fn setup(
    mut commands: Commands,
    mut settings: ResMut<EguiGlobalSettings>,
    mut textures: ResMut<EguiUserTextures>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CanvasMaterial>>,
    mut resolve_materials: ResMut<Assets<ResolveMaterial>>,
) {
    settings.auto_create_primary_context = false;
    commands.spawn((
        Camera2d,
        PrimaryEguiContext,
        Msaa::Off,
        Tonemapping::None,
        DebandDither::Disabled,
    ));
    let mut image = Image::new_fill(
        Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 255],
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image.sampler = bevy::image::ImageSampler::nearest();
    let mut display = image.clone();
    display.texture_descriptor.format = TextureFormat::Bgra8UnormSrgb;
    let display = images.add(display);
    let image = images.add(image);
    let texture_id = textures.add_image(EguiTextureHandle::Strong(display.clone()));
    // Blend premultiplied gamma values in a float attachment. This matches
    // the eframe GL canvas; a second pass resolves gamma to sRGB explicitly.
    let resolve_material = resolve_materials.add(ResolveMaterial {
        image: image.clone(),
    });
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(2.0, 2.0))),
        MeshMaterial2d(resolve_material.clone()),
        RenderLayers::layer(2),
        Transform::default(),
    ));
    commands.spawn((
        Camera2d,
        Camera {
            order: -1,
            target: RenderTarget::Image(display.clone().into()),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::Fixed {
                width: 2.0,
                height: 2.0,
            },
            ..OrthographicProjection::default_2d()
        }),
        RenderLayers::layer(2),
        Msaa::Off,
        Tonemapping::None,
        DebandDither::Disabled,
    ));
    let mesh = meshes.add(empty_mesh());
    let material = materials.add(CanvasMaterial { atlas: None });
    commands.spawn((
        Mesh2d(mesh.clone()),
        MeshMaterial2d(material.clone()),
        RenderLayers::layer(1),
        Transform::default(),
    ));
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: -2,
                target: RenderTarget::Image(image.clone().into()),
                clear_color: ClearColorConfig::Custom(Color::srgb_u8(17, 23, 29)),
                ..default()
            },
            RenderLayers::layer(1),
            bevy::render::view::Hdr,
            Msaa::Off,
            Tonemapping::None,
            DebandDither::Disabled,
        ))
        .id();
    commands.insert_resource(NativeCanvas {
        texture_id,
        image,
        display,
        mesh,
        material,
        resolve_material,
        camera,
        size: UVec2::new(2, 2),
        logical_size: egui::Vec2::ZERO,
        atlas_size: [0; 2],
        previous: Vec::new(),
        tessellation_ns: 0,
        upload_prepare_ns: 0,
        vertices: 0,
    });
}

fn empty_mesh() -> Mesh {
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, Vec::<[f32; 3]>::new())
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, Vec::<[f32; 4]>::new())
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, Vec::<[f32; 2]>::new())
    .with_inserted_indices(Indices::U32(Vec::new()))
}

impl NativeCanvas {
    pub fn submit(
        &mut self,
        frame: CanvasFrame,
        ctx: &egui::Context,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
        projections: &mut Query<&mut Projection>,
    ) {
        let dpr = ctx.pixels_per_point();
        let size = UVec2::new(
            (frame.rect.width() * dpr).round().max(1.0) as u32,
            (frame.rect.height() * dpr).round().max(1.0) as u32,
        );
        self.tessellation_ns = 0;
        self.upload_prepare_ns = 0;
        let changed = size != self.size || frame.rect.size() != self.logical_size;
        if changed {
            images
                .get_mut(&self.image)
                .expect("canvas image")
                .resize(Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                });
            images
                .get_mut(&self.display)
                .expect("display canvas image")
                .resize(Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: 1,
                });
            if let Ok(mut projection) = projections.get_mut(self.camera)
                && let Projection::Orthographic(projection) = &mut *projection
            {
                projection.scaling_mode = ScalingMode::Fixed {
                    width: frame.rect.width(),
                    height: frame.rect.height(),
                };
            }
            self.size = size;
            self.logical_size = frame.rect.size();
        }
        if !changed && frame.shapes == self.previous {
            return;
        }
        self.previous.clone_from(&frame.shapes);
        let start = std::time::Instant::now();
        let jobs = ctx.tessellate(frame.shapes, dpr);
        self.tessellation_ns = start.elapsed().as_nanos() as u64;
        let start = std::time::Instant::now();
        let mut positions = Vec::new();
        let mut colors = Vec::new();
        let mut uv = Vec::new();
        let mut indices = Vec::new();
        for job in jobs {
            // All descriptions share the canvas clip; the render target clips
            // its edges. Geometry and glyphs share egui's font atlas.
            let egui::epaint::Primitive::Mesh(mesh) = job.primitive else {
                panic!("native canvas contains a non-geometric callback");
            };
            assert_eq!(mesh.texture_id, egui::TextureId::Managed(0));
            let base = positions.len() as u32;
            for vertex in mesh.vertices {
                positions.push([
                    vertex.pos.x - frame.rect.center().x,
                    frame.rect.center().y - vertex.pos.y,
                    0.0,
                ]);
                // Keep premultiplied gamma colors through interpolation, just
                // as bevy_egui does. The fragment shader converts to linear.
                colors.push(vertex.color.to_normalized_gamma_f32());
                uv.push([vertex.uv.x, vertex.uv.y]);
            }
            indices.extend(mesh.indices.into_iter().map(|i| base + i));
        }
        self.vertices = positions.len();
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
        .with_inserted_indices(Indices::U32(indices));
        meshes
            .insert(self.mesh.id(), mesh)
            .expect("canvas mesh asset");
        self.upload_prepare_ns = start.elapsed().as_nanos() as u64;
    }
}

#[allow(clippy::too_many_arguments)] // Independent Bevy ECS system parameters.
pub fn submit_frame(
    mut frontend: NonSendMut<crate::Frontend>,
    mut contexts: bevy_egui::EguiContexts,
    native: Option<ResMut<NativeCanvas>>,
    managed: Res<bevy_egui::EguiManagedTextures>,
    primary: Query<(Entity, &bevy_egui::EguiRenderOutput), With<PrimaryEguiContext>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CanvasMaterial>>,
    mut resolves: ResMut<Assets<ResolveMaterial>>,
    mut projections: Query<&mut Projection>,
) -> Result {
    let Some(mut native) = native else {
        return Ok(());
    };
    let (entity, output) = primary.single()?;
    if let Some(atlas) = managed.get(&(entity, 0)) {
        let atlas_updated = output
            .textures_delta
            .set
            .iter()
            .any(|(id, _)| *id == egui::TextureId::Managed(0));
        let atlas_changed = native.atlas_size != atlas.color_image.size;
        if atlas_changed {
            native.previous.clear();
            native.atlas_size = atlas.color_image.size;
        }
        let material = materials.get(&native.material).expect("canvas material");
        if atlas_updated || atlas_changed || material.atlas.as_ref() != Some(&atlas.handle) {
            // Partial updates also replace GpuImage's texture. Refresh the
            // binding without rebuilding geometry whose UVs remain valid.
            materials
                .get_mut(&native.material)
                .expect("canvas material")
                .atlas = Some(atlas.handle.clone());
        }
    }
    if let Some(frame) = frontend.viewer.take_canvas_frame() {
        let previous_size = native.size;
        native.submit(
            frame,
            contexts.ctx_mut()?,
            &mut images,
            &mut meshes,
            &mut projections,
        );
        if native.size != previous_size {
            // An Image resize replaces its GPU texture. Rebuild the material
            // bind group so it no longer samples the retired texture.
            resolves
                .get_mut(&native.resolve_material)
                .expect("resolve material")
                .image = native.image.clone();
        }
    }
    Ok(())
}
