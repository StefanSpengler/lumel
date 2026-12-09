// Temporal anti-aliasing on the card: render/taa.rs's resolve_pixel and
// sharpen_pixel, written again. Change one side, change the other; the
// TaaConstants in src/gpu/taa.rs match this cbuffer byte for byte. Pixels are
// counted from the pane's corner and reads kept inside it, as the CPU does
// for a picture of the pane's size. Light is read with Load only (no
// hardware filtering), so both sides read the same numbers.

cbuffer Taa : register(b9) {
    row_major float4x4 reproject; // clip now -> clip the frame before
    float4 weights[3];            // the 3x3 weights, row by row; [2].y.. unused
    float2 origin;      float2 size;
    float alpha;        float still;   float sharpen;  float last_weight;
};

Texture2D<float4> now_light : register(t0);  // this frame's light (pre-exposed)
Texture2D<float4> kept : register(t1);       // the history (squashed)
Texture2D<float> depth : register(t2);       // this frame's depth (1: nothing drawn)

int2 inside(int2 p) {
    return clamp(p, int2(0, 0), int2(size) - 1) + int2(origin);
}

float luma(float3 c) {
    precise float l = c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722;
    return l;
}

float3 squash(float3 c) {
    precise float k = 1.0 / (1.0 + luma(c));
    return c * k;
}

float3 unsquash(float3 c) {
    precise float k = 1.0 / max(1.0 - luma(c), 1.0 / 65504.0);
    return c * k;
}

float3 ycocg(float3 c) {
    precise float co = c.r - c.b;
    precise float t = c.b + co * 0.5;
    precise float cg = c.g - t;
    return float3(t + cg * 0.5, co, cg);
}

float3 rgb_of(float3 c) {
    precise float t = c.x - c.z * 0.5;
    precise float g = c.z + t;
    precise float b = t - c.y * 0.5;
    return float3(b + c.y, g, b);
}

float3 clip_box(float3 h, float3 lo, float3 hi) {
    precise float3 mid = (hi + lo) * 0.5;
    precise float3 ext = (hi - lo) * 0.5 + 1e-6;
    precise float3 v = h - mid;
    float3 u = abs(v / ext);
    float most = max(u.x, max(u.y, u.z));
    return most > 1.0 ? mid + v / most : h;
}

float4 catmull_rom(float t) {
    precise float4 w = float4(
        t * (-0.5 + t * (1.0 - 0.5 * t)),
        1.0 + t * t * (-2.5 + 1.5 * t),
        t * (0.5 + t * (2.0 - 1.5 * t)),
        t * t * (-0.5 + 0.5 * t));
    return w;
}

float weight(int k) {
    return weights[k / 4][k % 4];
}

float4 ps_taa_resolve(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) - int2(origin);
    precise float3 sum = 0.0, m1 = 0.0, m2 = 0.0;
    float3 lo = 3.4e38, hi = -3.4e38;
    float d = 3.4e38;
    [unroll] for (int k = 0; k < 9; k++) {
        int2 at = inside(p + int2(k % 3 - 1, k / 3 - 1));
        float3 c = squash(now_light.Load(int3(at, 0)).rgb);
        float3 q = ycocg(c);
        sum += c * weight(k);
        m1 += q;
        m2 += q * q;
        lo = min(lo, q);
        hi = max(hi, q);
        d = min(d, depth.Load(int3(at, 0)));
    }
    if (alpha >= 1.0) {
        return float4(sum, 0.0);
    }
    float3 history;
    if (still > 0.5) {
        history = kept.Load(int3(inside(p), 0)).rgb;
    } else {
        float2 ndc = float2((p.x + 0.5) / size.x * 2.0 - 1.0, 1.0 - (p.y + 0.5) / size.y * 2.0);
        float4 c = mul(reproject, float4(ndc, min(d, 1.0) * 2.0 - 1.0, 1.0));
        float2 at = float2((c.x / c.w + 1.0) * 0.5 * size.x, (1.0 - c.y / c.w) * 0.5 * size.y);
        if (!(c.w > 0.0 && at.x >= 0.0 && at.y >= 0.0 && at.x <= size.x && at.y <= size.y)) {
            return float4(sum, 0.0);
        }
        float2 f = at - 0.5;
        float2 base = floor(f);
        float4 wx = catmull_rom(f.x - base.x), wy = catmull_rom(f.y - base.y);
        precise float3 acc = 0.0;
        [unroll] for (int j = 0; j < 4; j++) {
            precise float3 row = 0.0;
            [unroll] for (int i = 0; i < 4; i++) {
                row += kept.Load(int3(inside(int2(base) + int2(i - 1, j - 1)), 0)).rgb * wx[i];
            }
            acc += row * wy[j];
        }
        history = max(acc, 0.0);
    }
    precise float3 mean = m1 / 9.0;
    float3 sd = sqrt(max(m2 / 9.0 - mean * mean, 0.0));
    float3 box_lo = max(mean - sd, lo), box_hi = min(mean + sd, hi);
    float3 h = rgb_of(clip_box(ycocg(history), box_lo, box_hi));
    precise float3 out_c = h + (sum - h) * alpha;
    return float4(out_c, 0.0);
}

float3 resolved(int2 p) {
    return kept.Load(int3(inside(p), 0)).rgb;
}

float4 ps_taa_sharpen(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) - int2(origin);
    float3 m = resolved(p);
    if (sharpen > 0.0) {
        float3 n = resolved(p + int2(0, -1)), s = resolved(p + int2(0, 1));
        float3 e = resolved(p + int2(1, 0)), w = resolved(p + int2(-1, 0));
        float3 lo = min(m, min(min(n, s), min(e, w))), hi = max(m, max(max(n, s), max(e, w)));
        precise float3 sharp = m + (m - (n + s + e + w) * 0.25) * sharpen;
        m = clamp(sharp, lo, hi);
    }
    return float4(unsquash(m), 0.0);
}
