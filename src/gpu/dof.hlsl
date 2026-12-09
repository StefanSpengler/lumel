// Depth of field on the card: render/dof.rs's setup_pixel, the tiles,
// gather_pixel and combine, written again (Direct3D 12 draws them:
// gpu12/dof.rs). Change one side, change the other; DofConstants in
// gpu12/dof.rs match this cbuffer byte for byte. Every read is a whole-texel
// Load, clamped inside the pane (full resolution, from `origin`) or inside
// the pane's half-resolution pictures and tiles (from their corner).

cbuffer Dof : register(b11) {
    float4 taps[121];       // per sample: offset (x, y) and distance per unit of reach
    float2 origin;          float2 size;        // the pane in full-resolution pixels
    float2 half_size;       float2 tile_count;
    float af;               float focal;        float scale;      float focus;
    float near_z;           float far_z;        float max_r;      float tap_count;
    float2 focus_px;        float autofocus;    float dof_pad;
};

Texture2D<float4> light : register(t0);
Texture2D<float> depth : register(t2);
Texture2D<float4> halves : register(t3);   // the setup: colour, CoC (half pixels)
Texture2D<float4> tiles : register(t4);    // the largest CoC of each 8x8 (x)
Texture2D<float4> rest : register(t5);
Texture2D<float4> near : register(t6);
Texture2D<float> focus_now : register(t7);  // ps_dof_focus's one texel: this frame's focus distance

float distance_of(float d) {
    precise float z = min(d, 1.0) * 2.0 - 1.0;
    precise float v = 2.0 * far_z * near_z / (far_z + near_z - z * (far_z - near_z));
    return v;
}

float coc_of(float z, float f) {
    precise float p = max(f, focal * 1.001);
    precise float c = af * (z - p) / (z * (p - focal)) * scale;
    return clamp(c, -max_r, max_r);
}

int2 full_at(int2 p) {
    return clamp(p, int2(0, 0), int2(size) - 1) + int2(origin);
}

float4 half_at(Texture2D<float4> t, int2 p) {
    return t.Load(int3(clamp(p, int2(0, 0), int2(half_size) - 1), 0));
}

// render/dof.rs's focus, once a frame into a one-texel target: `focus-distance`,
// or the nearest depth of the 5x5 pixels around the autofocus point (AUTOFOCUS_REACH).
float ps_dof_focus(float4 pos : SV_Position) : SV_Target {
    if (autofocus < 0.5) {
        return focus;
    }
    float nearest = 1e30;
    [unroll] for (int k = 0; k < 25; k++) {
        nearest = min(nearest, depth.Load(int3(full_at(int2(focus_px) + int2(k % 5 - 2, k / 5 - 2)), 0)).x);
    }
    return distance_of(nearest);
}

float the_focus() {
    return focus_now.Load(int3(0, 0, 0));
}

float4 ps_dof_setup(float4 pos : SV_Position) : SV_Target {
    int2 ij = int2(pos.xy);
    float f = the_focus();
    float cocs[4];
    [unroll] for (int k = 0; k < 4; k++) {
        cocs[k] = coc_of(distance_of(depth.Load(int3(full_at(2 * ij + int2(k % 2, k / 2)), 0))), f);
    }
    float keep = cocs[0];
    [unroll] for (int k = 1; k < 4; k++) {
        keep = abs(cocs[k]) > abs(keep) ? cocs[k] : keep;
    }
    precise float3 sum = 0.0;
    precise float weight = 0.0;
    [unroll] for (int k = 0; k < 4; k++) {
        precise float w = clamp(1.0 - abs(cocs[k] - keep) * 0.5, 0.0, 1.0);
        sum += light.Load(int3(full_at(2 * ij + int2(k % 2, k / 2)), 0)).rgb * w;
        weight += w;
    }
    return float4(sum / weight, keep * 0.5);
}

float4 ps_dof_tiles(float4 pos : SV_Position) : SV_Target {
    int2 t = int2(pos.xy);
    float most = 0.0;
    for (int y = t.y * 8; y < min((t.y + 1) * 8, (int)half_size.y); y++) {
        for (int x = t.x * 8; x < min((t.x + 1) * 8, (int)half_size.x); x++) {
            most = max(most, abs(halves.Load(int3(x, y, 0)).a));
        }
    }
    return float4(most, 0.0, 0.0, 0.0);
}

struct Layers {
    float4 rest : SV_Target0;
    float4 near : SV_Target1;
};

Layers ps_dof_gather(float4 pos : SV_Position) {
    int2 ij = int2(pos.xy);
    int2 tile = ij / 8;
    float reach = 0.0;
    [unroll] for (int k = 0; k < 9; k++) {
        int2 t = clamp(tile + int2(k % 3 - 1, k / 3 - 1), int2(0, 0), int2(tile_count) - 1);
        reach = max(reach, tiles.Load(int3(t, 0)).x);
    }
    float4 centre = half_at(halves, ij);
    Layers o;
    if (reach < 0.5) {
        o.rest = float4(centre.rgb, 0.0);
        o.near = 0.0;
        return o;
    }
    float cc = centre.a;
    precise float3 rest_c = 0.0, near_c = 0.0;
    precise float rest_w = 0.0, near_w = 0.0, cover = 0.0;
    precise float area = reach * reach / tap_count;
    for (int s = 0; s < (int)tap_count; s++) {
        float4 tap = taps[s];
        float4 at = half_at(halves, ij + int2((int)floor(tap.x * reach + 0.5), (int)floor(tap.y * reach + 0.5)));
        precise float c = at.a;
        precise float dist = tap.z * reach;
        if (c < -0.5) {
            precise float cov = clamp(-c - dist + 1.0, 0.0, 1.0);
            precise float w = cov / max(c * c, 1.0);
            near_c += at.rgb * w;
            near_w += w;
            cover += w * area;
        } else {
            precise float e = c > cc ? min(c, max(cc, 0.0)) : abs(c);
            precise float cov = clamp(e - dist + 1.0, 0.0, 1.0);
            precise float w = cov / max(e * e, 1.0);
            rest_c += at.rgb * w;
            rest_w += w;
        }
    }
    float alpha = min(cover, 1.0);
    o.rest = float4(rest_w > 0.0 ? rest_c / rest_w : centre.rgb, 0.0);
    o.near = float4(near_w > 0.0 ? near_c / near_w * alpha : 0.0, alpha);
    return o;
}

float4 upsample(Texture2D<float4> t, int2 p) {
    float2 f = (float2(p) + 0.5) * 0.5 - 0.5;
    float2 f0 = floor(f);
    float2 w = f - f0;
    int2 i = int2(f0);
    precise float4 top = half_at(t, i) + (half_at(t, i + int2(1, 0)) - half_at(t, i)) * w.x;
    precise float4 bottom = half_at(t, i + int2(0, 1)) + (half_at(t, i + int2(1, 1)) - half_at(t, i + int2(0, 1))) * w.x;
    precise float4 v = top + (bottom - top) * w.y;
    return v;
}

// Blended into the light as `light * a + rgb` (ONE, SRC_ALPHA).
float4 ps_dof_combine(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) - int2(origin);
    float c = coc_of(distance_of(depth.Load(int3(full_at(p), 0))), the_focus());
    float4 r = upsample(rest, p), n = upsample(near, p);
    precise float t = clamp((abs(c) - 0.5) * 0.5, 0.0, 1.0);
    precise float keep = 1.0 - n.a;
    return float4(r.rgb * t * keep + n.rgb, (1.0 - t) * keep);
}
