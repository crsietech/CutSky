struct Params {
    strength: f32,
    density: f32,
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    let s = params.strength / 100.0;
    if (s <= 0.001) {
        return c;
    }
    let p = (uv - vec2<f32>(0.5)) * vec2<f32>(2.0);
    let r = length(p);
    let angle = atan2(p.y, p.x);
    let spoke = floor((angle + 3.14159265) / 6.2831853 * params.density);
    let rnd = hash(vec2<f32>(spoke, 1.0), floor(frame.time * 18.0) * 0.13);
    let start_r = 0.52 + rnd * 0.32;
    let line = smoothstep(start_r, start_r + 0.22, r) * step(0.58, rnd);
    let out_rgb = c.rgb + vec3<f32>(line * s * 0.9);
    return vec4<f32>(out_rgb, c.a);
}
