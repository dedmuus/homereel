struct View {
    // Horizontal scale, vertical scale, camera height, camera distance.
    camera: vec4f,
    background: vec4f,
};
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var smooth_sampler: sampler;
@group(1) @binding(0) var cover: texture_2d<f32>;

struct Cover {
    // Center x, depth, cosine and sine of the turn. The cover's bottom edge stands on the floor.
    @location(0) place: vec4f,
    // Half width, height, brightness, and 1 for the reflection.
    @location(1) shape: vec4f,
};

struct Point {
    @builtin(position) position: vec4f,
    // Across from the center, and up from the floor (or down, for the reflection).
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) shape: vec4f,
};

const MARGIN = 0.01;
const CORNER = 0.018;
const REFLECTION_HEIGHT = 0.25;
const REFLECTION_STRENGTH = 0.30;

@vertex
fn vertex(@builtin(vertex_index) i: u32, c: Cover) -> Point {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u));
    let top = c.shape.y * mix(1.0, REFLECTION_HEIGHT, c.shape.w);
    let across = mix(-c.shape.x - MARGIN, c.shape.x + MARGIN, corner.x);
    let up = mix(-MARGIN * (1.0 - c.shape.w), top + MARGIN * (1.0 - c.shape.w), corner.y);
    let world = vec3f(
        c.place.x + across * c.place.z,
        mix(up, -up, c.shape.w),
        c.place.y + across * c.place.w,
    );
    let away = view.camera.w - world.z;
    var out: Point;
    out.position = vec4f(
        world.x * view.camera.x,
        (world.y - view.camera.z) * view.camera.y,
        0.5 * away,
        away,
    );
    out.at = vec2f(across, up);
    out.shape = c.shape;
    return out;
}

@fragment
fn fragment(p: Point) -> @location(0) vec4f {
    let half_size = vec2f(p.shape.x, p.shape.y * 0.5);
    let image = textureSample(cover, smooth_sampler, vec2f(
        p.at.x / p.shape.x * 0.5 + 0.5,
        1.0 - p.at.y / p.shape.y,
    )).rgb;
    let q = abs(p.at - vec2f(0.0, half_size.y)) - half_size + CORNER;
    let outside = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - CORNER;
    let alpha = clamp(0.5 - outside / max(fwidth(outside), 1e-6), 0.0, 1.0);

    let fade = REFLECTION_STRENGTH * (1.0 - p.at.y / (p.shape.y * REFLECTION_HEIGHT));
    let strength = p.shape.z * mix(1.0, clamp(fade, 0.0, 1.0), p.shape.w);
    return vec4f(mix(view.background.rgb, image, strength), alpha);
}
