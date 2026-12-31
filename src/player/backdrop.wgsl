@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

struct Point {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
};

/// How much light the sides keep, so the video itself stands out.
const LIGHT = 0.6;
const REACH = 8;
const SPREAD = 3.0;

// One triangle that covers everything.
@vertex
fn vertex(@builtin(vertex_index) i: u32) -> Point {
    let at = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Point(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

// The average of 64 places in the part of the picture that becomes one pixel.
@fragment
fn shrink(p: Point) -> @location(0) vec4f {
    let part = vec2f(dpdx(p.at.x), dpdy(p.at.y));
    var sum = vec3f(0.0);
    for (var y = 0; y < 8; y++) {
        for (var x = 0; x < 8; x++) {
            let at = p.at + part * ((vec2f(f32(x), f32(y)) + 0.5) / 8.0 - 0.5);
            sum += textureSampleLevel(picture, smooth_sampler, at, 0.0).rgb;
        }
    }
    return vec4f(sum / 64.0, 1.0);
}

fn blur(at: vec2f, step: vec2f) -> vec3f {
    let pixel = step / vec2f(textureDimensions(picture));
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var i = -REACH; i <= REACH; i++) {
        let share = exp(-f32(i * i) / (2.0 * SPREAD * SPREAD));
        sum += share * textureSampleLevel(picture, smooth_sampler, at + pixel * f32(i), 0.0).rgb;
        total += share;
    }
    return sum / total;
}

@fragment
fn across(p: Point) -> @location(0) vec4f {
    return vec4f(blur(p.at, vec2f(1.0, 0.0)), 1.0);
}

@fragment
fn down(p: Point) -> @location(0) vec4f {
    return vec4f(blur(p.at, vec2f(0.0, 1.0)) * LIGHT, 1.0);
}
