struct Params {
    height: f32,
    feather: f32,
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    let h = params.height / 100.0;
    let f = max(params.feather / 100.0, 0.0005);
    if (h <= 0.0001) {
        return c;
    }
    let edge = min(uv.y, 1.0 - uv.y);
    let keep = smoothstep(h - f * 0.5, h + f * 0.5, edge);
    return vec4<f32>(c.rgb * keep, c.a);
}
