// Bounce light's probes traced on the card, for Direct3D 12 (shader model
// 6.5, DXR 1.1 inline ray queries; gpu12/bounce_rays.rs). One group of 64
// threads per probe: its rays (the processor's fixed directions) go through
// the scene's top-level structure, each lit at its end as render/bounce/
// trace.rs lights it (the sky from its nine harmonics; a front face's glow
// and its diffuse color times the sun with a shadow ray, the lamps in reach
// with shadow rays for those that cast shadows, and the volume as it was or
// the plain sky light); then the probe's harmonics and distance map are
// summed in a fixed order and written to the next copy of the volume. The
// lit shading reads the other copy (t80, t81), which also lights the rays'
// ends here; the processor copies the slice over after this pass.

cbuffer BounceRays : register(b0) {
    float4 sky_sh[9];       // render::ambient::SkyLight::sh (irradiance over pi), xyz
    float4 sh_factor[9];    // x: each ray's share of the sphere times the basis constant squared and band factor
    float3 sun_dir;   float sun_shadows;  // 1: the sun's light is shadowed
    float3 sun_color; float intensity;
    float3 ambient;   float reach;        // the distance maps' farthest distance
    float3 origin;    uint first;         // the first probe's place; the first probe of this pass
    float3 step;      uint total;         // the cell's size; how many probes the volume holds
    uint3 counts;     uint rays;
    uint lamp_count;  uint bounce_again;  uint2 pad;
};

RaytracingAccelerationStructure scene : register(t0);
Buffer<float4> ray_dirs : register(t1);
Buffer<float4> objects : register(t2);      // per object: diffuse color, first triangle (as bits); glow, 0
Buffer<float4> tri_normals : register(t3);  // per triangle, in its mesh's space, by its winding
Buffer<float4> lamps : register(t4);        // gpu::lights::rows: four per lamp; .x of the fourth >= 0: shadowed
Buffer<float4> bounce_light : register(t80);
Buffer<float2> bounce_depth : register(t81);
RWBuffer<float4> out_light : register(u0);
RWBuffer<float2> out_depth : register(u1);

#define FAR 10000.0
#define NEAREST 1e-4  // world.rs's NEAREST: a ray starting on a surface doesn't meet it
#define MAX_RAYS 1024
#define SHADOW_RAYS 1  // accel.rs: objects with a full shadow, the ones bounce light sees

// Each ray's light (rgb) and distance (w; below zero: it met a back face).
groupshared float4 ray_out[MAX_RAYS];

float sh_poly(uint k, float3 d) {
    float x = d.x, y = d.y, z = d.z;
    float p[9] = { 1.0, y, z, x, x * y, y * z, 3.0 * z * z - 1.0, x * z, x * x - y * y };
    return p[k];
}

// The sky light at a surface facing n (ambient.rs's irradiance4), before the ambient brightness.
float3 sky_irradiance(float3 n) {
    float3 e = 0.0;
    [unroll] for (uint k = 0; k < 9; k++) {
        e += sky_sh[k].xyz * sh_poly(k, n);
    }
    return max(e, 0.0);
}

// trace.rs's sky_radiance: the sky along d from its nine harmonics, band factors taken out.
float3 sky_radiance(float3 d) {
    const float band[9] = { 1.0, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25 };
    float3 e = 0.0;
    [unroll] for (uint k = 0; k < 9; k++) {
        e += sky_sh[k].xyz * (sh_poly(k, d) / band[k]);
    }
    return max(e, 0.0);
}

bool blocked(float3 o, float3 d, float tmax) {
    RayDesc ray;
    ray.Origin = o;
    ray.Direction = d;
    ray.TMin = NEAREST;
    ray.TMax = tmax;
    RayQuery<RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES | RAY_FLAG_FORCE_OPAQUE> q;
    q.TraceRayInline(scene, RAY_FLAG_NONE, SHADOW_RAYS, ray);
    q.Proceed();
    return q.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
}

// A triangle's normal by its winding, in the world: the cofactor matrix keeps it at right angles
// and turns it round with a mirroring placement, as the winding turns.
float3 world_normal(float3x4 m, float3 n) {
    float3 r0 = m[0].xyz, r1 = m[1].xyz, r2 = m[2].xyz;
    return normalize(float3(dot(cross(r1, r2), n), dot(cross(r2, r0), n), dot(cross(r0, r1), n)));
}

// ---- the same lookup as shaders.hlsl's (a test holds the two texts equal) ----

// volume::oct_encode: y up, the lower half folded out to the corners.
float2 bounce_oct(float3 d) {
    float s = 1.0 / max(abs(d.x) + abs(d.y) + abs(d.z), 1e-20);
    float2 e = float2(d.x * s, d.z * s);
    if (d.y < 0.0) {
        float2 sign_e = float2(e.x >= 0.0 ? 1.0 : -1.0, e.y >= 0.0 ? 1.0 : -1.0);
        e = float2((1.0 - abs(e.y)) * sign_e.x, (1.0 - abs(e.x)) * sign_e.y);
    }
    return e;
}

// Volume::distance: probe `probe`'s map between texels along unit d.
float2 bounce_distance(uint probe, float3 d) {
    float2 e = bounce_oct(d);
    float u = clamp((e.x * 0.5 + 0.5) * 8.0 - 0.5, 0.0, 7.0);
    float v = clamp((e.y * 0.5 + 0.5) * 8.0 - 0.5, 0.0, 7.0);
    float x0 = min(floor(u), 6.0), y0 = min(floor(v), 6.0);
    float fx = u - x0, fy = v - y0;
    uint at = probe * 64 + (uint)y0 * 8 + (uint)x0;
    float2 p = bounce_depth[at], q = bounce_depth[at + 1], r = bounce_depth[at + 8], s = bounce_depth[at + 9];
    float2 top = p + (q - p) * fx;
    float2 bottom = r + (s - r) * fx;
    return top + (bottom - top) * fy;
}

// The light from around at a surface (shade's fill before occlusion): the sky light `sky`, or inside
// the bounce volume what its 8 nearest probes hold (Volume::sample, same steps in the same order).
float3 bounce_fill(float3 sky, float3 p, float3 geo, float3 n, float3 v) {
    float4 h0 = bounce_light[0];
    if (h0.w <= 0.0) {
        return sky;
    }
    float4 h1 = bounce_light[1], h2 = bounce_light[2], h3 = bounce_light[3];
    float3 origin = h0.xyz, step = h3.xyz, counts = h2.xyz;
    float3 biased = p + (geo * 0.3 + v * 0.7) * h1.w;
    float3 g = (biased - origin) * h1.xyz;
    float outside = 0.0;
    [unroll] for (uint k = 0; k < 3; k++) {
        outside = max(max(outside, -0.5 - g[k]), g[k] - (counts[k] - 0.5));
    }
    float keep = min(1.0 - outside, 1.0);
    if (keep <= 0.0) {
        return sky;
    }
    float3 base = clamp(floor(g), 0.0, counts - 2.0);
    float3 t = saturate(g - base);
    float3 sum[9] = { (float3)0, (float3)0, (float3)0, (float3)0, (float3)0, (float3)0, (float3)0, (float3)0, (float3)0 };
    float total = 0.0;
    [loop] for (uint corner = 0; corner < 8; corner++) {
        float3 off = float3(corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
        float3 cell = base + off;
        uint index = (uint)cell.x + (uint)counts.x * ((uint)cell.y + (uint)counts.y * (uint)cell.z);
        uint at = 4 + index * 7;
        float4 q[7];
        [unroll] for (uint j = 0; j < 7; j++) {
            q[j] = bounce_light[at + j];
        }
        if (q[6].w <= 0.0) {
            continue;
        }
        float3 pos = origin + step * cell;
        float3 tw = lerp(1.0 - t, t, off);
        float trilinear = max(tw.x * tw.y * tw.z, 0.001);
        float wrap = (dot(normalize(pos - p), geo) + 1.0) * 0.5;
        float w = wrap * wrap + 0.2;
        float3 to = pos - biased;
        float dist = max(length(to), 1e-6);
        float2 m = bounce_distance(index, to * (-1.0 / dist));
        if (dist > m.x) {
            float variance = abs(m.x * m.x - m.y);
            float d = dist - m.x;
            float chebyshev = variance / (variance + d * d);
            w *= max(chebyshev * chebyshev * chebyshev, 0.05);
        }
        w = max(w, 1e-6);
        if (w < 0.2) {
            w *= w * w * 25.0;
        }
        w *= trilinear;
        float f[28] = { q[0].x, q[0].y, q[0].z, q[0].w, q[1].x, q[1].y, q[1].z, q[1].w, q[2].x, q[2].y,
                        q[2].z, q[2].w, q[3].x, q[3].y, q[3].z, q[3].w, q[4].x, q[4].y, q[4].z, q[4].w,
                        q[5].x, q[5].y, q[5].z, q[5].w, q[6].x, q[6].y, q[6].z, q[6].w };
        [unroll] for (uint c = 0; c < 9; c++) {
            sum[c] += float3(f[3 * c], f[3 * c + 1], f[3 * c + 2]) * w;
        }
        total += w;
    }
    if (total <= 0.0) {
        return sky;
    }
    float inv = 1.0 / total;
    float x = n.x, y = n.y, z = n.z;
    float3 e = sum[0] * inv + sum[1] * inv * y + sum[2] * inv * z + sum[3] * inv * x + sum[4] * inv * (x * y)
        + sum[5] * inv * (y * z) + sum[6] * inv * (3.0 * z * z - 1.0) + sum[7] * inv * (x * z)
        + sum[8] * inv * (x * x - y * y);
    return lerp(sky, max(e, 0.0), keep);
}

// ---- end of the shared lookup ----

// trace.rs's on_surface: the light on a surface at p facing n that its diffuse color sends back.
float3 on_surface(float3 p, float3 n) {
    float3 lift = p + n * (1e-3 + length(p) * 1e-5);
    float3 light = 0.0;
    float nol = dot(n, sun_dir);
    if (nol > 0.0 && any(sun_color != 0.0) && !(sun_shadows > 0.5 && blocked(lift, sun_dir, FAR))) {
        light += sun_color * nol;
    }
    for (uint i = 0; i < lamp_count; i++) {
        float4 a = lamps[i * 4], b = lamps[i * 4 + 1], c = lamps[i * 4 + 2];
        float3 to = a.xyz - p;
        float d2 = dot(to, to);
        float x = d2 * a.w;
        if (x >= 1.0) {
            continue;
        }
        float d = max(sqrt(d2), 1e-6);
        float3 l = to * (1.0 / d);
        float lnol = dot(n, l);
        if (lnol <= 0.0) {
            continue;
        }
        float w = saturate(1.0 - x * x);
        float cone = saturate(-dot(l, b.xyz) * b.w + c.w);
        float k = w * w / max(d2, 1e-4) * (cone * cone);
        if (k <= 0.0 || (lamps[i * 4 + 3].x >= 0.0 && blocked(lift, l, d - 2e-3))) {
            continue;
        }
        light += c.xyz * (k * lnol);
    }
    float3 sky = sky_irradiance(n) * ambient;
    return light + (bounce_again != 0 ? bounce_fill(sky, p, n, n, n) : sky);
}

// One ray from a probe at `at` along d: its light and distance (trace.rs's probe, per ray).
float4 trace_one(float3 at, float3 d) {
    RayDesc ray;
    ray.Origin = at;
    ray.Direction = d;
    ray.TMin = NEAREST;
    ray.TMax = FAR;
    // Every candidate seen, so a two-sided surface's front wins the tie with its back copy;
    // only front faces are committed (they shorten the search), the nearest back face is kept.
    RayQuery<RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
    q.TraceRayInline(scene, RAY_FLAG_NONE, SHADOW_RAYS, ray);
    float back = FAR + 1.0;
    while (q.Proceed()) {
        float3 n = tri_normals[asuint(objects[q.CandidateInstanceID() * 2].w) + q.CandidatePrimitiveIndex()].xyz;
        float3 wn = world_normal(q.CandidateObjectToWorld3x4(), n);
        if (dot(wn, d) < 0.0) {
            q.CommitNonOpaqueTriangleHit();
        } else {
            back = min(back, q.CandidateTriangleRayT());
        }
    }
    bool hit = q.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    float t = hit ? q.CommittedRayT() : FAR + 1.0;
    if (back < t * (1.0 - 1e-5) || (!hit && back <= FAR)) {
        return float4(0.0, 0.0, 0.0, -min(back * 0.2, reach));
    }
    if (!hit) {
        return float4(sky_radiance(d) * ambient, reach);
    }
    uint id = q.CommittedInstanceID();
    float4 look = objects[id * 2], glow = objects[id * 2 + 1];
    float3 n = world_normal(q.CommittedObjectToWorld3x4(), tri_normals[asuint(look.w) + q.CommittedPrimitiveIndex()].xyz);
    float3 p = at + d * t;
    return float4((glow.xyz + look.xyz * on_surface(p, n)) * intensity, min(t, reach));
}

// volume::texel_direction: the middle of distance texel i.
float3 texel_direction(uint i) {
    float a = ((i % 8) + 0.5) / 8.0 * 2.0 - 1.0;
    float b = ((i / 8) + 0.5) / 8.0 * 2.0 - 1.0;
    float y = 1.0 - abs(a) - abs(b);
    if (y < 0.0) {
        float sa = a >= 0.0 ? 1.0 : -1.0, sb = b >= 0.0 ? 1.0 : -1.0;
        float na = (1.0 - abs(b)) * sa, nb = (1.0 - abs(a)) * sb;
        a = na;
        b = nb;
    }
    return normalize(float3(a, y, b));
}

[numthreads(64, 1, 1)]
void cs_bounce_rays(uint3 group : SV_GroupID, uint tid : SV_GroupIndex) {
    uint index = (first + group.x) % total;
    uint3 cell = uint3(index % counts.x, (index / counts.x) % counts.y, index / (counts.x * counts.y));
    float3 at = origin + step * (float3)cell;
    uint n = min(rays, MAX_RAYS);
    for (uint r = tid; r < n; r += 64) {
        ray_out[r] = trace_one(at, ray_dirs[r].xyz);
    }
    GroupMemoryBarrierWithGroupSync();
    // The harmonics: thread j sums floats 4j..4j+3, ray by ray in order (float 27: whether it counts).
    if (tid < 7) {
        float4 o = 0.0;
        uint backs = 0;
        for (uint r = 0; r < n; r++) {
            float4 ro = ray_out[r];
            float3 d = ray_dirs[r].xyz;
            [unroll] for (uint c = 0; c < 4; c++) {
                uint f = tid * 4 + c;
                if (f < 27) {
                    o[c] += ro[f % 3] * sh_poly(f / 3, d);
                }
            }
            backs += ro.w < 0.0 ? 1 : 0;
        }
        [unroll] for (uint c = 0; c < 4; c++) {
            uint f = tid * 4 + c;
            o[c] = f < 27 ? o[c] * sh_factor[f / 3].x : ((float)backs < 0.25 * (float)n ? 1.0 : 0.0);
        }
        out_light[4 + index * 7 + tid] = o;
    }
    // The distance map: thread i its texel, rays weighted toward its middle.
    float3 c = texel_direction(tid);
    float w_sum = 0.0, m = 0.0, m2 = 0.0, best = -2.0, nearest = 0.0;
    for (uint r = 0; r < n; r++) {
        float t = abs(ray_out[r].w);
        float cosine = dot(c, ray_dirs[r].xyz);
        if (cosine > best) {
            best = cosine;
            nearest = t;
        }
        if (cosine > 0.0) {
            float w = cosine * cosine;
            w *= w;
            w *= w;
            w *= w;
            w_sum += w;
            m += w * t;
            m2 += w * t * t;
        }
    }
    out_depth[index * 64 + tid] = w_sum > 1e-6 ? float2(m / w_sum, m2 / w_sum) : float2(nearest, nearest * nearest);
}
