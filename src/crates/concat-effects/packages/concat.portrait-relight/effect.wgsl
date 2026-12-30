struct Params {
    strength: f32,
    direction: f32,
    warmth: f32,
    rim: f32,
    shadows: f32,
}

fn effect(uv: vec2<f32>) -> vec4<f32> {
    let c = sample(uv);
    let amt = params.strength / 100.0;
    if (amt <= 0.001) {
        return c;
    }
    let dir = params.direction / 100.0;
    let warm = params.warmth / 100.0;
    let rim = params.rim / 100.0;
    let sh_lift = params.shadows / 100.0;

    // Softbox key light centered near upper-mid portrait position shifted by direction.
    let key_center = vec2<f32>(0.5 + dir * 0.28, 0.36);
    let key_d = length((uv - key_center) * vec2<f32>(1.15, 0.95));
    let key_mask = 1.0 - smoothstep(0.10, 0.92, key_d);

    // Subtle rim glow from opposite side edge of the subject silhouette zone.
    let rim_center = vec2<f32>(0.5 - dir * 0.36, 0.42);
    let rim_d = length((uv - rim_center) * vec2<f32>(1.3, 1.0));
    let rim_ring = smoothstep(0.24, 0.48, rim_d) * (1.0 - smoothstep(0.48, 0.72, rim_d));

    let luma = dot(c.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let shadow_weight = clamp(1.0 - luma * 1.4, 0.0, 1.0);
    let highlight_guard = clamp(1.0 / (1.0 + max(luma - 0.8, 0.0) * 1.2), 0.25, 1.0);

    let tint = vec3<f32>(1.0 + warm * 0.14, 1.0 + warm * 0.04, 1.0 - warm * 0.14);
    let lift_gain = 1.0 + amt * (0.42 * key_mask * highlight_guard + 0.38 * sh_lift * shadow_weight);
    var lit = c.rgb * mix(vec3<f32>(1.0), tint, amt * key_mask * 0.65) * lift_gain;
    // Soft rim glow additive lift.
    lit = lit + tint * (rim * rim_ring * amt * 0.16 * (0.3 + shadow_weight * 0.7));
    return vec4<f32>(max(lit, vec3<f32>(0.0)), c.a);
}
