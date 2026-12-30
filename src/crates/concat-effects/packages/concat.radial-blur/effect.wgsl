struct Params { strength: f32 }

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let base = sample(uv);
    let s = params.strength / 100.0;
    if (s <= 0.001) {
        return base;
    }
    let dir = (uv - vec2<f32>(0.5)) * (s * 0.14);
    var acc = base.rgb;
    acc = acc + sample(clamp(uv - dir * 0.2, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    acc = acc + sample(clamp(uv - dir * 0.4, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    acc = acc + sample(clamp(uv - dir * 0.6, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    acc = acc + sample(clamp(uv - dir * 0.8, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    acc = acc + sample(clamp(uv - dir * 1.0, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    return vec4<f32>(acc / 6.0, base.a);
}
