// Motion blur on the card: render/blur.rs's velocity, tiles and gather, and
// render/blur_apply.rs's passes, written again (Direct3D 12 draws them:
// gpu12/blur.rs). Change one side, change the other; BlurConstants in
// gpu12/blur.rs match this cbuffer byte for byte. Every read is a
// whole-texel Load. The pane's own pictures (velocity, tiles) start at their
// corner; the light, the depth and the objects' motion are read from `origin`.

cbuffer Blur : register(b11) {
    row_major float4x4 reproject;      // clip now -> clip the frame before (the scene)
    row_major float4x4 reproject_sky;  // the same for the sky: the turn alone
    float2 origin;      float2 size;
    float2 tile_count;  float2 blur_pad;
    float scale;        float radius;       float samples;     float reach;
    float near_z;       float far_z;        float has_camera;  float source;
    float has_objects;  float3 blur_pad2;
};

Texture2D<float4> light : register(t0);
Texture2D<float> depth : register(t2);
Texture2D<float4> first : register(t3);   // a pass's first input: the objects' motion, the velocity, the tiles, the gather's velocity
Texture2D<float4> second : register(t4);  // the gather's tile vectors

static const float TILE = 16.0;
static const float MIN_SMEAR = 0.5;
static const float FLOOR = 0.25;
static const float CENTRE = 40.0;

float distance_of(float d) {
    precise float z = min(d, 1.0) * 2.0 - 1.0;
    precise float v = 2.0 * far_z * near_z / (far_z + near_z - z * (far_z - near_z));
    return v;
}

float2 pixels_of(float4 c) {
    return float2((c.x / c.w + 1.0) * 0.5 * size.x, (1.0 - c.y / c.w) * 0.5 * size.y);
}

bool longer(float2 a, float2 b) {
    return a.x * a.x + a.y * a.y > b.x * b.x + b.y * b.y;
}

// Step 1: the half vector of the smear and the linear depth.
float4 ps_blur_velocity(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float d = depth.Load(int3(p + int2(origin), 0));
    bool sky = !(d < 1.0);
    float2 obj = has_objects > 0.5 ? first.Load(int3(p + int2(origin), 0)).xy : float2(0.0, 0.0);
    float2 cam = float2(0.0, 0.0);
    if (has_camera > 0.5) {
        float2 ndc = float2((p.x + 0.5) / size.x * 2.0 - 1.0, 1.0 - (p.y + 0.5) / size.y * 2.0);
        float z = sky ? 1.0 : d * 2.0 - 1.0;
        float4 c = sky ? mul(reproject_sky, float4(ndc, z, 1.0)) : mul(reproject, float4(ndc, z, 1.0));
        if (c.w > 0.0) {
            float2 q = pixels_of(c);
            cam = float2(q.x - (p.x + 0.5), q.y - (p.y + 0.5));
        }
    }
    float2 v = source < 0.5 ? cam + obj : (source < 1.5 ? cam : obj);
    precise float2 h = v * scale;
    precise float len = sqrt(h.x * h.x + h.y * h.y);
    float k = len > radius ? radius / len : 1.0;
    return float4(h * k, distance_of(d), 0.0);
}

// Step 2: the longest vector of each tile, across, down, then around.
float4 ps_blur_tile_x(float4 pos : SV_Position) : SV_Target {
    int2 t = int2(pos.xy);
    float2 best = float2(0.0, 0.0);
    for (int x = t.x * 16; x < min((t.x + 1) * 16, (int)size.x); x++) {
        float2 v = first.Load(int3(x, t.y, 0)).xy;
        if (longer(v, best)) {
            best = v;
        }
    }
    return float4(best, 0.0, 0.0);
}

float4 ps_blur_tile_y(float4 pos : SV_Position) : SV_Target {
    int2 t = int2(pos.xy);
    float2 best = float2(0.0, 0.0);
    for (int y = t.y * 16; y < min((t.y + 1) * 16, (int)size.y); y++) {
        float2 v = first.Load(int3(t.x, y, 0)).xy;
        if (longer(v, best)) {
            best = v;
        }
    }
    return float4(best, 0.0, 0.0);
}

float4 ps_blur_near(float4 pos : SV_Position) : SV_Target {
    int2 t = int2(pos.xy);
    int r = (int)reach;
    float2 best = float2(0.0, 0.0);
    for (int dy = -r; dy <= r; dy++) {
        for (int dx = -r; dx <= r; dx++) {
            int2 u = t + int2(dx, dy);
            if (u.x < 0 || u.y < 0 || u.x >= (int)tile_count.x || u.y >= (int)tile_count.y) {
                continue;
            }
            float2 v = first.Load(int3(u, 0)).xy;
            if (longer(v, best)) {
                best = v;
            }
        }
    }
    return float4(best, 0.0, 0.0);
}

// A number from 0 up to 1 (not reaching it) that is a fixed function of the pixel.
float jitter_of(uint x, uint y) {
    uint h = (x * 0x9E3779B1u) ^ (y * 0x85EBCA77u);
    h ^= h >> 15;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12;
    h *= 0x297A2D39u;
    h ^= h >> 15;
    return float(h >> 8) * (1.0 / 16777216.0);
}

float smooth_of(float a, float b, float x) {
    float t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// The vector the taps follow: the tile's, turned into the pixel's own where that is nearly as long and goes the same way.
float2 blend_of(float2 near, float2 own) {
    float ln = sqrt(near.x * near.x + near.y * near.y);
    float lo = sqrt(own.x * own.x + own.y * own.y);
    if (ln <= 0.0 || lo <= 0.0) {
        return near;
    }
    float c = max((near.x * own.x + near.y * own.y) / (ln * lo), 0.0);
    float s = smooth_of(0.5, 0.9, lo / ln) * c * c;
    return near + (own - near) * s;
}

float weight_of(float d, float lx, float zx, float ly, float zy) {
    lx = max(lx, FLOOR);
    ly = max(ly, FLOOR);
    float soft = 0.1 + 0.05 * min(zx, zy);
    float front = clamp(1.0 - (zy - zx) / soft, 0.0, 1.0);
    float back = clamp(1.0 - (zx - zy) / soft, 0.0, 1.0);
    float cone_y = clamp(1.0 - d / ly, 0.0, 1.0);
    float cone_x = clamp(1.0 - d / lx, 0.0, 1.0);
    float cyl_y = 1.0 - smooth_of(0.95 * ly, 1.05 * ly, d);
    float cyl_x = 1.0 - smooth_of(0.95 * lx, 1.05 * lx, d);
    return (front * cone_y + back * cone_x + 2.0 * cyl_y * cyl_x) / ly;
}

// Step 3: the taps along the tile's vector.
float4 ps_blur_gather(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float4 centre = light.Load(int3(p + int2(origin), 0));
    float2 jt = float2(jitter_of((uint)p.x ^ 0x5A5Au, (uint)p.y + 0x1234u), jitter_of((uint)p.y ^ 0x3C3Cu, (uint)p.x + 0x4321u));
    int2 tc = int2(tile_count);
    int2 tile = min(int2(max(float2(p) + 0.5 + (jt - 0.5) * TILE, float2(0.0, 0.0))) / 16, tc - 1);
    float2 near = second.Load(int3(tile, 0)).xy;
    if (sqrt(near.x * near.x + near.y * near.y) < MIN_SMEAR) {
        return centre;
    }
    float3 v0 = first.Load(int3(p, 0)).xyz;
    float own = sqrt(v0.x * v0.x + v0.y * v0.y);
    near = blend_of(near, v0.xy);
    int s = (int)samples;
    float j = jitter_of((uint)p.x, (uint)p.y);
    precise float total = (float)s / (CENTRE * max(own, 1.0));
    precise float3 sum = centre.rgb * total;
    int2 last = int2(size) - 1;
    for (int i = 0; i < s; i++) {
        if (i == (s - 1) / 2) {
            continue;
        }
        float t = -1.0 + 2.0 * ((float)i + j) / (float)s;
        int2 q = int2(clamp(floor(float2(p) + 0.5 + near * t), float2(0.0, 0.0), float2(last)));
        float3 vy = first.Load(int3(q, 0)).xyz;
        float2 dq = float2(q - p);
        float d = sqrt(dq.x * dq.x + dq.y * dq.y);
        float k = weight_of(d, own, v0.z, sqrt(vy.x * vy.x + vy.y * vy.y), vy.z);
        sum += light.Load(int3(q + int2(origin), 0)).rgb * k;
        total += k;
    }
    return float4(sum / total, 0.0);
}

// The gather's picture (the pane's corner) back into the light.
float4 ps_blur_copy(float4 pos : SV_Position) : SV_Target {
    return first.Load(int3(int2(pos.xy) - int2(origin), 0));
}
