struct Params {
    offset: f32,
    angle: f32,
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    if (params.offset <= 0.01) {
        return c;
    }
    let rad = params.angle * 0.01745329;
    let delta = vec2<f32>(cos(rad), sin(rad)) * (params.offset / max(frame.size.x, 1.0));
    let r = sample(clamp(uv + delta, vec2<f32>(0.0), vec2<f32>(1.0))).r;
    let b = sample(clamp(uv - delta, vec2<f32>(0.0), vec2<f32>(1.0))).b;
    return vec4<f32>(r, c.g, b, c.a);
}
