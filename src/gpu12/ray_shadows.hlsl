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
    RayQuery<RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES | RAY_FLAG_FORCE_OPAQUE> q;
    q.TraceRayInline(scene, RAY_FLAG_NONE, 1, ray);  // accel.rs SHADOW_RAYS: full shadow casters only
    q.Proceed();
    mask[px] = q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 0.0 : 1.0;
}
