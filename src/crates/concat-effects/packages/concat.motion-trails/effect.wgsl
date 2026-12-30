struct Params {
    strength: f32,
    angle: f32,
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let base = sample(uv);
    let s = params.strength / 100.0;
    if (s <= 0.001) {
        return base;
    }
    let rad = params.angle * 0.01745329;
    let dir = vec2<f32>(cos(rad), sin(rad)) * (0.045 * s);
    var acc = base.rgb * 0.44;
    acc = acc + sample(clamp(uv - dir * 0.25, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.24;
    acc = acc + sample(clamp(uv - dir * 0.50, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.16;
    acc = acc + sample(clamp(uv - dir * 0.75, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.10;
    acc = acc + sample(clamp(uv - dir * 1.00, vec2<f32>(0.0), vec2<f32>(1.0))).rgb * 0.06;
    return vec4<f32>(mix(base.rgb, acc, s), base.a);
}
