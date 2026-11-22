#import bevy_sprite::mesh2d_vertex_output::VertexOutput
@group(#{MATERIAL_BIND_GROUP}) @binding(0) var canvas: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var canvas_sampler: sampler;

fn linear_from_gamma(srgb: vec3<f32>) -> vec3<f32> {
    return select(
        pow((srgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)),
        srgb / 12.92, srgb < vec3<f32>(0.04045),
    );
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let gamma = textureSample(canvas, canvas_sampler, in.uv);
    return vec4<f32>(linear_from_gamma(gamma.rgb), gamma.a);
}
