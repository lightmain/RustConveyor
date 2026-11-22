#import bevy_sprite::mesh2d_vertex_output::VertexOutput
@group(#{MATERIAL_BIND_GROUP}) @binding(0) var atlas: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var atlas_sampler: sampler;

fn gamma_from_linear(rgb: vec3<f32>) -> vec3<f32> {
    return select(
        1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055,
        rgb * 12.92,
        rgb < vec3<f32>(0.0031308),
    );
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let sample = textureSample(atlas, atlas_sampler, in.uv);
    let gamma = vec4<f32>(gamma_from_linear(sample.rgb) * sample.a, sample.a) * in.color;
    return gamma;
}
