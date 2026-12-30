struct Params { amount: f32 }

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let a = params.amount / 100.0;
    let step_t = floor(frame.time * 12.0) * 0.17;
    let weave_x = (hash(vec2<f32>(1.0, 2.0), step_t) - 0.5) * 0.0025 * a;
    let c = sample(clamp(uv + vec2<f32>(weave_x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)));
    if (a <= 0.001) {
        return c;
    }
    // Exposure flicker.
    let flicker = 1.0 + (hash(vec2<f32>(3.0, 4.0), step_t) - 0.5) * 0.12 * a;
    // Two drifting vertical scratches.
    let sx1 = hash(vec2<f32>(7.0, 1.0), floor(frame.time * 5.0) * 0.29);
    let sx2 = hash(vec2<f32>(9.0, 2.0), floor(frame.time * 3.0) * 0.41);
    let scratch = (1.0 - smoothstep(0.0, 0.0022, abs(uv.x - sx1))) * 0.55
                + (1.0 - smoothstep(0.0, 0.0016, abs(uv.x - sx2))) * 0.35;
    // Sparse dust specks.
    let cell = floor(uv * vec2<f32>(140.0, 90.0));
    let dust_n = hash(cell, step_t + 0.31);
    let dust = step(0.9965, dust_n) * 0.45;
    let dmg = clamp((scratch + dust) * a, 0.0, 0.75);
    let out_rgb = c.rgb * flicker * (1.0 - dmg * 0.55) + vec3<f32>(scratch * a * 0.22);
    return vec4<f32>(max(out_rgb, vec3<f32>(0.0)), c.a);
}
