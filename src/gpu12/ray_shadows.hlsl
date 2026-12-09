// The sun's shadow traced, for Direct3D 12 (shader model 6.5, DXR 1.1 inline
// ray queries; gpu12/ray_shadows.rs). One thread per pixel: the point the
// depth prepass left there, moved a hair toward the eye so depth rounding
// can't put it under its own surface, sends one ray toward the sun through
// the scene's top-level structure; any hit at all means shadow. Writes the
// sun's share (0 or 1) into the same R8 mask ps_shadow_mask writes, so the
// lit pass reads it unchanged. The CPU reference (ray_reference.rs) follows
// these steps exactly.

cbuffer RayShadow : register(b0) {
    row_major float4x4 clip_to_world;  // the inverse of the pane's view_proj
    float3 eye;     float lift;        // the share of the way toward the eye a point moves
    float3 to_sun;  float reach;       // the farthest a ray looks
    float2 origin;  float2 size;       // the pane in pixels
};

RaytracingAccelerationStructure scene : register(t0);
Texture2D<float> depth : register(t1);
RWTexture2D<unorm float> mask : register(u0);

// ---- alpha cutout (render/surface.rs's Cut::keeps_at; gpu12/ray_cutout.rs) ----
// A cutout's instances are non-opaque (FORCE_NON_OPAQUE, with their mesh's
// first triangle in cut_corners as the hit group contribution); every
// other instance stays opaque, so its hits cost nothing more.

SamplerState image_sampler : register(s0);
Texture2DArray<float4> image0 : register(t2);
Texture2DArray<float4> image1 : register(t3);
Texture2DArray<float4> image2 : register(t4);
Texture2DArray<float4> image3 : register(t5);
Texture2DArray<float4> image4 : register(t6);
Texture2DArray<float4> image5 : register(t7);
Texture2DArray<float4> image6 : register(t8);
Texture2DArray<float4> image7 : register(t9);
Texture2DArray<float4> image8 : register(t10);
Texture2DArray<float4> image9 : register(t11);
Texture2DArray<float4> image10 : register(t12);
Texture2DArray<float4> image11 : register(t13);
Texture2DArray<float4> image12 : register(t14);
Texture2DArray<float4> image13 : register(t15);
Texture2DArray<float4> image14 : register(t16);
Texture2DArray<float4> image15 : register(t17);
Buffer<float4> materials : register(t40);    // render/materials.rs: six float4s an object, row 3.w the threshold
Buffer<float4> object_rows : register(t96);  // gpu/objects.rs: eleven float4s an object
Buffer<float4> cut_corners : register(t98);  // per triangle and corner: (place, U), (object-frame normal, V)

// The image's alpha at its full size (shadows have no screen steps).
float alpha_at(int g, float3 at) {
    switch (g) {
    case 0: return image0.SampleLevel(image_sampler, at, 0.0).a;
    case 1: return image1.SampleLevel(image_sampler, at, 0.0).a;
    case 2: return image2.SampleLevel(image_sampler, at, 0.0).a;
    case 3: return image3.SampleLevel(image_sampler, at, 0.0).a;
    case 4: return image4.SampleLevel(image_sampler, at, 0.0).a;
    case 5: return image5.SampleLevel(image_sampler, at, 0.0).a;
    case 6: return image6.SampleLevel(image_sampler, at, 0.0).a;
    case 7: return image7.SampleLevel(image_sampler, at, 0.0).a;
    case 8: return image8.SampleLevel(image_sampler, at, 0.0).a;
    case 9: return image9.SampleLevel(image_sampler, at, 0.0).a;
    case 10: return image10.SampleLevel(image_sampler, at, 0.0).a;
    case 11: return image11.SampleLevel(image_sampler, at, 0.0).a;
    case 12: return image12.SampleLevel(image_sampler, at, 0.0).a;
    case 13: return image13.SampleLevel(image_sampler, at, 0.0).a;
    case 14: return image14.SampleLevel(image_sampler, at, 0.0).a;
    default: return image15.SampleLevel(image_sampler, at, 0.0).a;
    }
}

// Whether object `o`'s triangle `first + prim` is there where the ray met it
// (bary: the weights of its second and third corners).
bool cut_keeps(uint o, uint first, uint prim, float2 bary) {
    uint r = o * 11;
    float4 m0 = object_rows[r], m1 = object_rows[r + 1], m2 = object_rows[r + 2];
    float4 albedo = object_rows[r + 6], image = object_rows[r + 7], pick = object_rows[r + 8];
    float threshold = materials[o * 6 + 3].w;
    if (threshold <= 0.0 || albedo.w != -2.0) {
        return true;  // no image (or the missing checker): whole
    }
    uint t = (first + prim) * 6;
    float3 w = float3(1.0 - bary.x - bary.y, bary.x, bary.y);
    float4 pu = cut_corners[t] * w.x + cut_corners[t + 2] * w.y + cut_corners[t + 4] * w.z;
    float4 nv = cut_corners[t + 1] * w.x + cut_corners[t + 3] * w.y + cut_corners[t + 5] * w.z;
    float3 c = pu.xyz, n = nv.xyz;
    float2 tile = image.xy;
    int g = (int)image.w;
    if (pick.w > 0.5) {
        return alpha_at(g, float3(float2(pu.w, nv.w) * tile, image.z)) >= threshold;
    }
    float3 size = float3(length(float3(m0.x, m1.x, m2.x)), length(float3(m0.y, m1.y, m2.y)), length(float3(m0.z, m1.z, m2.z)));
    c = c * size;
    n = n * float3(size.y * size.z, size.x * size.z, size.x * size.y);
    float3 sw = n * n;
    sw = sw * sw;
    float sum = sw.x + sw.y + sw.z;
    sw = sum > 0.0 ? sw / sum : 1.0 / 3.0;
    float a = 0.0;
    if (sw.x > 0.0) {
        float s = n.x >= 0.0 ? 1.0 : -1.0;
        a += alpha_at(g, float3(float2(-s * c.z, -c.y) * tile, image.z)) * sw.x;
    }
    if (sw.y > 0.0) {
        float s = n.y >= 0.0 ? 1.0 : -1.0;
        a += alpha_at(g, float3(float2(c.x, s * c.z) * tile, image.z)) * sw.y;
    }
    if (sw.z > 0.0) {
        float s = n.z >= 0.0 ? 1.0 : -1.0;
        a += alpha_at(g, float3(float2(s * c.x, -c.y) * tile, image.z)) * sw.z;
    }
    return a >= threshold;
}

[numthreads(8, 8, 1)]
void cs_ray_shadow(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= (uint2)size)) return;
    uint2 px = (uint2)origin + id.xy;
    float d = depth.Load(int3(px, 0));
    if (d >= 1.0) {
        mask[px] = 1.0;  // nothing drawn here
        return;
    }
    float2 ndc = float2((id.x + 0.5) / size.x * 2.0 - 1.0, 1.0 - (id.y + 0.5) / size.y * 2.0);
    // view_proj gives OpenGL-style clip depth (-1..1); the depth buffer holds (z + 1) / 2.
    float4 w = mul(clip_to_world, float4(ndc, d * 2.0 - 1.0, 1.0));
    float3 p = w.xyz / w.w;
    RayDesc ray;
    ray.Origin = p + (eye - p) * lift;
    ray.Direction = to_sun;
    ray.TMin = 0.0;
    ray.TMax = reach;
    RayQuery<RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
    q.TraceRayInline(scene, RAY_FLAG_NONE, 1, ray);  // accel.rs SHADOW_RAYS: full shadow casters only
    // Opaque hits end the search inside Proceed; a cutout's (non-opaque) come
    // back here and count only where its alpha test keeps them.
    while (q.Proceed()) {
        if (cut_keeps(q.CandidateInstanceID(), q.CandidateInstanceContributionToHitGroupIndex(),
                q.CandidatePrimitiveIndex(), q.CandidateTriangleBarycentrics())) {
            q.CommitNonOpaqueTriangleHit();
        }
    }
    mask[px] = q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 0.0 : 1.0;
}

// The top level's instance descriptions (D3D12_RAYTRACING_INSTANCE_DESC, 64
// bytes), one per object, from the object rows on the card (gpu12/accel_card.rs):
// the transform is the row's first three float4s (the model matrix's top rows);
// the rest (the bottom level's address, the ID and the mask) comes per object
// from the processor. A zero address leaves the instance inactive.
// (object_rows, t96, is declared above.)
Buffer<uint4> instance_parts : register(t97);  // blas low, blas high, id | mask << 24, cut offset | flags << 24
RWBuffer<uint4> instance_descs : register(u1);
cbuffer RayInstances : register(b11) {
    uint instance_count;
    uint row_float4s;
    uint2 instances_pad;
};

[numthreads(64, 1, 1)]
void cs_ray_instances(uint3 id : SV_DispatchThreadID) {
    uint i = id.x;
    if (i >= instance_count) return;
    uint r = i * row_float4s;
    uint4 part = instance_parts[i];
    instance_descs[i * 4 + 0] = asuint(object_rows[r + 0]);
    instance_descs[i * 4 + 1] = asuint(object_rows[r + 1]);
    instance_descs[i * 4 + 2] = asuint(object_rows[r + 2]);
    // ID and mask; the cut-corner offset and flags (0 unless a cutout); the bottom level's address.
    instance_descs[i * 4 + 3] = uint4(part.z, part.w, part.x, part.y);
}
