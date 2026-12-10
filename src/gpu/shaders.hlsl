// Lumel's graphics card shaders. The lighting, surface patterns and images,
// sky, shadow lookup, debug colors, tone map, auto exposure, bloom and
// anti-aliasing are the CPU renderer's, written again in HLSL:
// src/render/shading.rs, brdf.rs, ambient.rs, materials.rs (the table's
// layout), surface.rs, sample.rs, sky.rs, shadow.rs, lights.rs, clusters.rs,
// spot_shadows.rs, fog.rs, fog_volume.rs, debug.rs, tone.rs, curves.rs, meter.rs, bloom.rs and post.rs.
// Change one side, change the other; the gpu tests compare their pictures.
// The Frame constant buffer and the Instance rows match FrameConstants and
// Instance in src/gpu/constants.rs byte for byte. Objects are drawn instanced:
// each instance is an object's number, and its placement and material are
// that object's row, kept on the card (see Instance, gpu/objects.rs).

cbuffer Frame : register(b0) {
    row_major float4x4 view_proj;
    row_major float4x4 light_vp;   // what vs_shadow draws through: a sun zone's or a spot tile's
    float3 eye;            float mask_on;      // 1: the lit pass reads the sun's shadow from the mask (shadow_mask.rs)
    float3 sun_dir;        float pre_exposure; // the light is stored times this (a power of two)
    float3 sun_color;      float fog_density;
    float3 zenith;         float shadows_on;
    float3 horizon;        float view_mode;
    float3 ground_bounce;  float ground_pad;
    float3 ray_forward;    float width;
    float3 ray_right;      float height;
    float3 ray_up;         float parallel;   // 1: orthographic, every pixel looks along ray_forward
    float2 origin;         float2 frame_pad; // the viewport's top-left pixel; width and height are its size
    float4 depth_row;      // lights: a world point's depth along the view is dot(depth_row, (p, 1))
    float cluster_near;    float slice_scale;  float light_count;  float cluster_pad;
    float3 ambient;        float ao_on;        // the fill light per channel; 1: the lit pass reads ambient occlusion (gpu/ao.rs)
    float3 sky_reflect;    float reflect_pad;  // what mirrored sky is times
    float4 sky_light[9];   // ambient.rs's SkyLight::sh: the sky's light as harmonics (xyz)
    float3 fog_forward;    float fog_far;      // fog_volume.rs: the camera's unit forward; the volume's reach (0: none)
    float3 fog_scatter;    float fog_g;        // fog.rs's scatter (fog-light times fog-albedo times π); fog-anisotropy
    float3 fog_albedo;     float fog_falloff;
    float fog_height;      float fog_noise;    float fog_noise_size;  float fog_samples;
    float fog_cols;        float fog_rows;     float fog_slices;      float fog_sky_far;  // the sky's distance: the camera's far plane
};

// shading.rs's to_eye: the camera position, or for an orthographic camera
// the spot on its plane behind the surface.
float3 to_eye_of(float3 world) {
    float3 to_eye = eye - world;
    return parallel > 0.5 ? ray_forward * dot(to_eye, ray_forward) : to_eye;
}

// One drawn object: its row of nine float4s, read by its number.
struct Instance {
    float4 model0;      // the model matrix's top three rows
    float4 model1;
    float4 model2;
    float4 normal0;     // xyz: the normal matrix's rows; normal0.w: the object's number
    float4 normal1;
    float4 normal2;
    float4 albedo;      // w: the pattern: checker tile (above 0), 0 plain, MISSING or IMAGE
    float4 checker;     // the checker's second color, or an image's tile U, V, layer, group
    float4 pick;        // the objects debug view's color; w: 1 if images go by the mesh's UVs
};

Buffer<float4> object_rows : register(t96);  // gpu/objects.rs: every object's row

// Each object's row is 11 float4s: its Instance, then its culling sphere (gpu/culling.rs).
Instance instance_of(uint id) {
    uint r = id * 11;
    Instance o;
    o.model0 = object_rows[r];
    o.model1 = object_rows[r + 1];
    o.model2 = object_rows[r + 2];
    o.normal0 = object_rows[r + 3];
    o.normal1 = object_rows[r + 4];
    o.normal2 = object_rows[r + 5];
    o.albedo = object_rows[r + 6];
    o.checker = object_rows[r + 7];
    o.pick = object_rows[r + 8];
    return o;
}

// An object's surface: its pattern from the instance, its finish from its
// row of the material table (render/materials.rs: six float4s per object).
struct Material {
    float3 albedo;
    float3 checker_color;  float checker_tile;   // checker_tile is the pattern (see Instance)
    float3 object_color;
    float metallic;        float roughness;  float reflectance;
    float3 glow;                                 // the light it gives off
    float2 tile;           float layer;  int group;
    bool uv;
    float cutout;          // the alpha below which an image isn't there (0: none; materials.rs row 3.w)
};

Buffer<float4> materials : register(t40);
Buffer<float2> dfg_table : register(t41);   // brdf.rs's Dfg: 32 x 32 (A, B), row by roughness

Texture2DArray<float> shadow_maps : register(t0);  // a slice per sun zone
Texture2D<float4> scene_color : register(t1);

// ---- images: one texture array per size (src/gpu/textures.rs), read like sample.rs ----

cbuffer Images : register(b1) {
    float4 image_size[16];  // per group: width, height, mip count
};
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

static const float MISSING = -1.0;
static const float IMAGE = -2.0;

static const float SUN_DISC_COS = 0.99966;
static const float SUN_EDGE_COS = 0.99956;
static const float SUN_DISC_BRIGHTNESS = 30.0;
static const float DEPTH_HALF_GRAY = 10.0;
static const float3 FACING_AWAY = float3(26.0, 42.0, 85.0) / 255.0;
// debug.rs's ZONES and NO_ZONE: the cascades view's colors.
static const float3 ZONE_COLORS[4] = {
    float3(1.0, 0.3, 0.3), float3(0.3, 1.0, 0.3), float3(0.3, 0.45, 1.0), float3(1.0, 0.9, 0.25)
};
static const float3 NO_ZONE = float3(0.5, 0.5, 0.5);

static const float EDGE_THRESHOLD = 1.0 / 8.0;
static const float EDGE_THRESHOLD_MIN = 1.0 / 32.0;
static const float REDUCE_MUL = 1.0 / 8.0;
static const float REDUCE_MIN = 1.0 / 128.0;
static const float SPAN_MAX = 8.0;

// The engine's clip space is OpenGL style (z from -w to w); Direct3D wants 0 to w.
float4 to_d3d_clip(float4 c) {
    c.z = (c.z + c.w) * 0.5;
    return c;
}

// ---- atmosphere.rs, sky_view.rs: the physical sky (gpu/atmosphere.rs binds it) ----
// The tables are the CPU's texels (transmittance, multiple scattering,
// uploaded); cs_sky_view marches the sky-view table as sky_view.rs does;
// sky_lut blends four texels by hand as Lut::sample does.

cbuffer Sky : register(b10) {
    float sky_physical;  float sky_bottom;  float sky_top;  float sky_eye;  // eye: its radius, km
    float3 sky_scale;    float sky_mu_s;    // sun above the air times sky brightness; the views' sun height sine
    float3 sky_sun;      float sky_disc;    // sun above the air; disc brightness
    float3 sky_rayleigh; float sky_rayleigh_height;  // per km
    float3 sky_ozone;    float sky_mie_height;       // per km
    float3 sky_albedo;   float sky_mie_g;
    float sky_mie_scattering; float sky_mie_extinction; float sky_disc_radius; float sky_aerial;  // aerial: km of air per metre
    float3 sky_ground;   float sky_pad2;    // the ground's light from the sky per unit sun
};
Buffer<float4> sky_view : register(t70);
Buffer<float4> sky_transmittance : register(t71);
Buffer<float4> sky_multi : register(t72);
RWBuffer<float4> sky_view_out : register(u5);  // u0-u4: meter, bloom, scatter, culling
Buffer<float4> sky_aerial_table : register(t73);
RWBuffer<float4> sky_aerial_out : register(u6);

static const uint SKY_VIEW_W = 128;
static const uint SKY_VIEW_H = 73;
static const uint SKY_VIEW_STEPS = 30;
static const uint SKY_TRANS_W = 256;
static const uint SKY_TRANS_H = 64;
static const uint SKY_MULTI = 32;
static const float SKY_SEGMENT = 0.3;
static const float SKY_DISC_EDGE = 0.001745;
static const float SKY_PI = 3.14159265;
static const float SKY_HALF_PI = 1.57079633;

float4 sky_lut4(Buffer<float4> lut, uint w, uint h, float u, float v) {
    float lx = w - 1.0, ly = h - 1.0;
    float fx = min(max(u, 0.0), 1.0) * lx;
    float fy = min(max(v, 0.0), 1.0) * ly;
    float x0 = min(floor(fx), lx - 1.0);
    float y0 = min(floor(fy), ly - 1.0);
    float tx = fx - x0, ty = fy - y0;
    uint at = (uint)y0 * w + (uint)x0;
    float4 a = lut[at], b = lut[at + 1], c = lut[at + w], d = lut[at + w + 1];
    float4 top = a + (b - a) * tx;
    float4 bottom = c + (d - c) * tx;
    return top + (bottom - top) * ty;
}

float3 sky_lut(Buffer<float4> lut, uint w, uint h, float u, float v) {
    return sky_lut4(lut, w, h, u, v).xyz;
}

float sky_to_top(float r, float mu) {
    return max(-r * mu + sqrt(max(r * r * (mu * mu - 1.0) + sky_top * sky_top, 0.0)), 0.0);
}

bool sky_shadowed(float r, float mu) {
    return mu < 0.0 && r * r * (mu * mu - 1.0) + sky_bottom * sky_bottom >= 0.0;
}

float3 sky_sun_through(float r, float mu) {
    float h = sqrt(sky_top * sky_top - sky_bottom * sky_bottom);
    float rho = sqrt(max(r * r - sky_bottom * sky_bottom, 0.0));
    float d = sky_to_top(r, mu);
    float d_min = sky_top - r, d_max = rho + h;
    return sky_lut(sky_transmittance, SKY_TRANS_W, SKY_TRANS_H, (d - d_min) / max(d_max - d_min, 1e-6), rho / h);
}

float sky_acos(float x) {
    float a = abs(x);
    float r = sqrt(max(1.0 - a, 0.0)) * (SKY_HALF_PI + a * (-0.2121144 + a * (0.074261 - 0.0187293 * a)));
    return x < 0.0 ? SKY_PI - r : r;
}

float2 sky_view_uv(float3 dir, float3 sun) {
    float e = SKY_HALF_PI - sky_acos(min(max(dir.y, -1.0), 1.0));
    float k = sqrt(abs(e) * (1.0 / SKY_HALF_PI));
    float v = e >= 0.0 ? 0.5 - 0.5 * k : 0.5 + 0.5 * k;
    float along = dir.x * sun.x + dir.z * sun.z;
    float lengths = sqrt((dir.x * dir.x + dir.z * dir.z) * (sun.x * sun.x + sun.z * sun.z));
    float c = lengths > 1e-12 ? min(max(along / lengths, -1.0), 1.0) : 1.0;
    return float2(sqrt(max(0.5 - 0.5 * c, 0.0)), v);
}

float3 physical_haze(float3 dir) {
    float2 uv = sky_view_uv(dir, sun_dir);
    float4 t = sky_lut4(sky_view, SKY_VIEW_W, SKY_VIEW_H, uv.x, uv.y);
    float3 air = uv.y <= 0.5 ? t.xyz : t.xyz + sky_ground * t.w;  // PhysicalSky::haze_unit
    return air * sky_scale;
}

// PhysicalSky::disc, per unit sun.
float3 physical_disc(float3 dir) {
    float theta = length(dir - sun_dir);
    float fade = min(max((sky_disc_radius + SKY_DISC_EDGE - theta) * (1.0 / SKY_DISC_EDGE), 0.0), 1.0);
    if (fade <= 0.0 || sky_disc_radius <= 0.0 || sky_shadowed(sky_eye, dir.y)) return 0.0;
    float q = min(theta / sky_disc_radius, 1.0);
    float limb = 1.0 - 0.6 * (1.0 - sqrt(1.0 - q * q));
    return sky_sun_through(sky_eye, dir.y) * (fade * limb * sky_disc);
}

// atmosphere.rs's march with Phase::View, squared steps, the ground lit where it ends.
float4 sky_march(float r, float mu, float mu_s, float nu) {
    float disc_g = r * r * (mu * mu - 1.0) + sky_bottom * sky_bottom;
    bool ground = mu < 0.0 && disc_g >= 0.0;
    float t_max = ground ? max(-r * mu - sqrt(disc_g), 0.0) : sky_to_top(r, mu);
    float pr = 3.0 / (16.0 * SKY_PI) * (1.0 + nu * nu);
    float g = sky_mie_g;
    float k = 3.0 / (8.0 * SKY_PI) * (1.0 - g * g) / (2.0 + g * g);
    float dg = max(1.0 + g * g - 2.0 * g * nu, 1e-6);
    float pm = k * (1.0 + nu * nu) / (dg * sqrt(dg));
    float3 light = 0.0, through = 1.0;
    float n = SKY_VIEW_STEPS;
    for (uint s = 0; s < SKY_VIEW_STEPS; s++) {
        float a0 = s / n, a1 = (s + 1.0) / n;
        float t0 = a0 * a0 * t_max, t1 = a1 * a1 * t_max;
        float t = t0 + (t1 - t0) * SKY_SEGMENT;
        float dt = t1 - t0;
        float rt = max(sqrt(r * r + t * t + 2.0 * r * t * mu), sky_bottom);
        float mu_t = min(max((r * mu_s + t * nu) / rt, -1.0), 1.0);
        float h = rt - sky_bottom;
        float dr = exp(-h / sky_rayleigh_height);
        float dm = exp(-h / sky_mie_height);
        float ozone = max(1.0 - abs(h - 25.0) * (1.0 / 15.0), 0.0);
        float3 rayleigh = sky_rayleigh * dr;
        float mie = sky_mie_scattering * dm;
        float3 ext = max(rayleigh + sky_mie_extinction * dm + sky_ozone * ozone, 1e-7);
        float3 scattering = rayleigh + mie;
        float3 step_t = exp(-ext * dt);
        float3 sun = sky_shadowed(rt, mu_t) ? 0.0 : sky_sun_through(rt, mu_t);
        float3 multi = sky_lut(sky_multi, SKY_MULTI, SKY_MULTI, mu_t * 0.5 + 0.5, (rt - sky_bottom) / (sky_top - sky_bottom));
        float3 source = sun * (rayleigh * pr + mie * pm) + multi * scattering;
        float3 share = (1.0 - step_t) * (1.0 / ext);
        light += through * source * share;
        through = through * step_t;
    }
    if (ground) {
        float mu_g = min(max((r * mu_s + t_max * nu) / sky_bottom, -1.0), 1.0);
        light += through * sky_sun_through(sky_bottom, mu_g) * max(mu_g, 0.0) * sky_albedo * (1.0 / SKY_PI);
    }
    return float4(light, ground ? (through.x + through.y + through.z) * (1.0 / 3.0) : 0.0);
}

// sky_view.rs's build_view: one thread per texel, for the sun height sky_mu_s.
[numthreads(8, 8, 1)]
void cs_sky_view(uint3 id : SV_DispatchThreadID) {
    if (id.x >= SKY_VIEW_W || id.y >= SKY_VIEW_H) return;
    float u = id.x * (1.0 / (SKY_VIEW_W - 1.0)), v = id.y * (1.0 / (SKY_VIEW_H - 1.0));
    float mu_s = min(max(sky_mu_s, -1.0), 1.0);
    float sin_s = sqrt(max(1.0 - mu_s * mu_s, 0.0));
    float side = 1.0 - 2.0 * v;
    float e = side * abs(side) * SKY_HALF_PI;
    float mu = sin(e), cos_e = cos(e);
    float c = 1.0 - 2.0 * u * u;
    float nu = cos_e * c * sin_s + mu * mu_s;
    sky_view_out[id.y * SKY_VIEW_W + id.x] = sky_march(sky_eye, mu, mu_s, nu);
}

// ---- aerial.rs: the air between the eye and a surface ----

static const uint SKY_AERIAL_W = 32;
static const uint SKY_AERIAL_H = 33;
static const uint SKY_AERIAL_D = 32;
static const uint SKY_AERIAL_STEPS = 2;
static const float SKY_AERIAL_FAR = 32.0;

// aerial.rs's build_aerial and column: one thread per column, its slices in a row.
[numthreads(8, 8, 1)]
void cs_aerial(uint3 id : SV_DispatchThreadID) {
    if (id.x >= SKY_AERIAL_W || id.y >= SKY_AERIAL_H) return;
    float u = id.x * (1.0 / (SKY_AERIAL_W - 1.0)), v = id.y * (1.0 / (SKY_AERIAL_H - 1.0));
    float mu_s = min(max(sky_mu_s, -1.0), 1.0);
    float sin_s = sqrt(max(1.0 - mu_s * mu_s, 0.0));
    float side = 1.0 - 2.0 * v;
    float e = side * abs(side) * SKY_HALF_PI;
    float mu = sin(e), cos_e = cos(e);
    float c = 1.0 - 2.0 * u * u;
    float nu = cos_e * c * sin_s + mu * mu_s;
    float r = sky_eye;
    float pr = 3.0 / (16.0 * SKY_PI) * (1.0 + nu * nu);
    float g = sky_mie_g;
    float k_m = 3.0 / (8.0 * SKY_PI) * (1.0 - g * g) / (2.0 + g * g);
    float dg = max(1.0 + g * g - 2.0 * g * nu, 1e-6);
    float pm = k_m * (1.0 + nu * nu) / (dg * sqrt(dg));
    uint base = (id.y * SKY_AERIAL_W + id.x) * SKY_AERIAL_D;
    sky_aerial_out[base] = float4(0.0, 0.0, 0.0, 1.0);
    float3 light = 0.0, through = 1.0;
    float last = SKY_AERIAL_D - 1.0, n = SKY_AERIAL_STEPS;
    for (uint k = 1; k < SKY_AERIAL_D; k++) {
        float a0 = (k - 1.0) / last, a1 = k / last;
        float d0 = a0 * a0 * SKY_AERIAL_FAR, d1 = a1 * a1 * SKY_AERIAL_FAR;
        for (uint s = 0; s < SKY_AERIAL_STEPS; s++) {
            float t0 = d0 + (d1 - d0) * (s / n);
            float t1 = d0 + (d1 - d0) * ((s + 1.0) / n);
            float t = t0 + (t1 - t0) * SKY_SEGMENT;
            float dt = t1 - t0;
            float rt = max(sqrt(r * r + t * t + 2.0 * r * t * mu), sky_bottom);
            if (rt >= sky_top) continue;  // above the atmosphere: no air
            float mu_t = min(max((r * mu_s + t * nu) / rt, -1.0), 1.0);
            float h = rt - sky_bottom;
            float dr = exp(-h / sky_rayleigh_height);
            float dm = exp(-h / sky_mie_height);
            float ozone = max(1.0 - abs(h - 25.0) * (1.0 / 15.0), 0.0);
            float3 rayleigh = sky_rayleigh * dr;
            float mie = sky_mie_scattering * dm;
            float3 ext = max(rayleigh + sky_mie_extinction * dm + sky_ozone * ozone, 1e-7);
            float3 step_t = exp(-ext * dt);
            float3 sun = sky_shadowed(rt, mu_t) ? 0.0 : sky_sun_through(rt, mu_t);
            float3 multi = sky_lut(sky_multi, SKY_MULTI, SKY_MULTI, mu_t * 0.5 + 0.5, (rt - sky_bottom) / (sky_top - sky_bottom));
            float3 source = sun * (rayleigh * pr + mie * pm) + multi * (rayleigh + mie);
            float3 share = (1.0 - step_t) * (1.0 / ext);
            light += through * source * share;
            through = through * step_t;
        }
        sky_aerial_out[base + k] = float4(light, (through.x + through.y + through.z) * (1.0 / 3.0));
    }
}

// Aerial::sample: the eight texels around (u, v, w) blended by hand, along the slices first.
float4 sky_aerial_sample(float u, float v, float w) {
    float lx = SKY_AERIAL_W - 1.0, ly = SKY_AERIAL_H - 1.0, lz = SKY_AERIAL_D - 1.0;
    float fx = min(max(u, 0.0), 1.0) * lx;
    float fy = min(max(v, 0.0), 1.0) * ly;
    float fz = min(max(w, 0.0), 1.0) * lz;
    float x0 = min(floor(fx), lx - 1.0), y0 = min(floor(fy), ly - 1.0), z0 = min(floor(fz), lz - 1.0);
    float tx = fx - x0, ty = fy - y0, tz = fz - z0;
    uint column = (uint)y0 * SKY_AERIAL_W + (uint)x0;
    uint at[4] = { column, column + 1, column + SKY_AERIAL_W, column + SKY_AERIAL_W + 1 };
    float4 q[4];
    [unroll] for (uint i = 0; i < 4; i++) {
        float4 a = sky_aerial_table[at[i] * SKY_AERIAL_D + (uint)z0];
        float4 b = sky_aerial_table[at[i] * SKY_AERIAL_D + (uint)z0 + 1];
        q[i] = a + (b - a) * tz;
    }
    float4 top = q[0] + (q[1] - q[0]) * tx;
    float4 bottom = q[2] + (q[3] - q[2]) * tx;
    return top + (bottom - top) * ty;
}

// aerial.rs's apply: a surface dist metres away along dir (eye to it), seen through the air.
float3 aerial(float3 color, float3 dir, float dist) {
    if (sky_physical < 0.5) return color;
    float air = dist * sky_aerial;
    if (air <= 0.0) return color;
    float2 uv = sky_view_uv(dir, sun_dir);
    float4 s = sky_aerial_sample(uv.x, uv.y, sqrt(air * (1.0 / SKY_AERIAL_FAR)));
    return color * s.w + s.xyz * sky_scale;
}

// ---- sky.rs ----

float3 haze_color(float3 dir) {
    if (sky_physical > 0.5) return physical_haze(dir);
    float3 base = dir.y >= 0.0 ? lerp(horizon, zenith, sqrt(dir.y)) : lerp(horizon, ground_bounce, min(-dir.y * 4.0, 1.0));
    float toward_sun = max(dot(dir, sun_dir), 0.0);
    float t2 = toward_sun * toward_sun;
    float t8 = t2 * t2 * t2 * t2;
    float t64 = t8 * t8 * t8 * t8 * t8 * t8 * t8 * t8;
    return base + sun_color * (t8 * 0.06 + t64 * 0.25);
}

float3 sky_color(float3 dir) {
    if (sky_physical > 0.5) return physical_haze(dir) + physical_disc(dir) * sky_sun;
    float disc = saturate((dot(dir, sun_dir) - SUN_EDGE_COS) / (SUN_DISC_COS - SUN_EDGE_COS));
    return haze_color(dir) + sun_color * (disc * SUN_DISC_BRIGHTNESS);
}

// ---- brdf.rs: glTF's metal/roughness model, the same operations in the same order ----

static const float MIN_ROUGHNESS = 0.045;
static const float MIN_NOV = 1e-5;
static const uint DFG_SIZE = 32;

// What one light's highlight needs of a pixel (shading.rs's Spec).
struct Spec {
    float3 f0;
    float a;
    float a2;
    float nov;
};

float d_ggx_pi(float noh, float nxh2, float a) {
    float t = noh * a;
    float k = a / (nxh2 + t * t);
    return k * k;
}

float v_smith(float nov, float nol, float a2) {
    float gv = nol * sqrt(nov * nov * (1.0 - a2) + a2);
    float gl = nov * sqrt(nol * nol * (1.0 - a2) + a2);
    return 0.5 / (gv + gl);
}

float schlick_weight(float voh) {
    float x = max(1.0 - voh, 0.0);
    float x2 = x * x;
    return x2 * x2 * x;
}

float3 f0_of(float3 base, float metallic, float reflectance) {
    return 0.16 * reflectance * reflectance * (1.0 - metallic) + base * metallic;
}

// Dfg::lookup: Load the four cells around (n·v, roughness) and blend by hand.
float2 dfg_lookup(float nov, float r) {
    float last = DFG_SIZE - 1.0;
    float fx = min(max(nov, 0.0), 1.0) * last;
    float fy = min(max(r, 0.0), 1.0) * last;
    float x0 = min(floor(fx), last - 1.0);
    float y0 = min(floor(fy), last - 1.0);
    float tx = fx - x0, ty = fy - y0;
    uint at = (uint)y0 * DFG_SIZE + (uint)x0;
    float2 a = dfg_table[at], b = dfg_table[at + 1], c = dfg_table[at + DFG_SIZE], d = dfg_table[at + DFG_SIZE + 1];
    float2 top = a + (b - a) * tx;
    float2 bottom = c + (d - c) * tx;
    return top + (bottom - top) * ty;
}

float3 energy_compensation(float3 f0, float2 dfg) {
    return 1.0 + f0 * (1.0 / (dfg.x + dfg.y) - 1.0);
}

// ---- ambient.rs: the sky's light ----

float3 sky_irradiance(float3 n) {
    float x = n.x, y = n.y, z = n.z;
    float3 e = sky_light[0].xyz + sky_light[1].xyz * y + sky_light[2].xyz * z + sky_light[3].xyz * x
        + sky_light[4].xyz * (x * y) + sky_light[5].xyz * (y * z) + sky_light[6].xyz * (3.0 * z * z - 1.0)
        + sky_light[7].xyz * (x * z) + sky_light[8].xyz * (x * x - y * y);
    return max(e, 0.0);
}

// specular_sky4: the sky along the mirrored view bent toward n by a; r is the unbent one.
float3 specular_sky(float3 n, float3 v, float a, out float3 r) {
    float3 d = -v;
    r = d - n * (2.0 * dot(d, n));
    float3 bent = normalize(lerp(r, n, a));
    return lerp(haze_color(bent), sky_irradiance(bent), a);
}

// ---- render/bounce/volume.rs: bounce light's probes (gpu/bounce.rs uploads them) ----

Buffer<float4> bounce_head : register(t80);          // Volume::header's 5 float4s, then 7 per probe (its harmonics)
Texture2DArray<float4> bounce_light : register(t81); // atlas.rs: probe (x, y, z)'s light tile, 10x10 at (x, y) of layer z
Texture2DArray<float2> bounce_depth : register(t82); // and its distance tile: mean and mean squared (cs_bounce_atlas)
Buffer<float2> bounce_maps : register(t83);          // 64 per probe: the distance maps as traced (cs_bounce_atlas)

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

// The light from around at a surface (shade's fill before occlusion): the sky light `sky`, or inside
// the bounce volume what its 8 nearest probes hold (Volume::sample, same steps in the same order):
// per probe one filtered read of its light tile toward n and one of its distance tile toward p.
float3 bounce_fill(float3 sky, float3 p, float3 geo, float3 n, float3 v) {
    float4 h0 = bounce_head[0];
    if (h0.w <= 0.0) {
        return sky;
    }
    float4 h1 = bounce_head[1], h2 = bounce_head[2], h3 = bounce_head[3], h4 = bounce_head[4];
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
    // Where n falls in a light tile, from the tile's corner (texels): the same for every probe.
    float2 toward = 1.0 + (bounce_oct(n) * 0.5 + 0.5) * 8.0;
    float3 sum = 0.0;
    float total = 0.0;
    [unroll] for (uint corner = 0; corner < 8; corner++) {
        float3 off = float3(corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
        float3 cell = base + off;
        float2 tile = cell.xy * 10.0;
        float4 light = bounce_light.SampleLevel(image_sampler, float3((tile + toward) * h4.xy, cell.z), 0.0);
        float3 pos = origin + step * cell;
        float3 tw = lerp(1.0 - t, t, off);
        float trilinear = max(tw.x * tw.y * tw.z, 0.001);
        float3 to = pos - biased;
        float dist = max(length(to), 1e-6);
        float3 dir = to * (1.0 / dist);
        float wrap = (dot(dir, geo) + 1.0) * 0.5;
        float w = wrap * wrap + 0.2;
        float2 along = 1.0 + (bounce_oct(-dir) * 0.5 + 0.5) * 8.0;
        float2 m = bounce_depth.SampleLevel(image_sampler, float3((tile + along) * h4.xy, cell.z), 0.0);
        float variance = abs(m.x * m.x - m.y);
        float d = max(dist - m.x, 0.0);
        float chebyshev = variance / (variance + d * d);
        w *= dist > m.x ? max(chebyshev * chebyshev * chebyshev, 0.05) : 1.0;
        w = max(w, 1e-6);
        w = w < 0.2 ? w * w * w * 25.0 : w;
        w *= light.w > 0.5 ? trilinear : 0.0;
        sum += light.rgb * w;
        total += w;
    }
    if (total <= 0.0) {
        return sky;
    }
    return lerp(sky, max(sum * (1.0 / total), 0.0), keep);
}

// ---- atlas.rs's Tiles::of on the card: the probes updated, their tiles made from their numbers ----

cbuffer BounceAtlas : register(b9) {
    uint atlas_first;  // the first probe: group k makes probe first + k's tiles (wrapping round)
    uint3 atlas_pad;
};
RWTexture2DArray<float4> bounce_light_out : register(u1);  // bound only while this pass runs
RWTexture2DArray<float2> bounce_depth_out : register(u2);

// atlas::inner: the texel inside an n x n map (t counts from the border) border texel t stands for.
int2 bounce_inner(int2 t, int n) {
    int x = t.x - 1, y = t.y - 1;
    if (y < 0 || y >= n) {
        y = clamp(y, 0, n - 1);
        x = n - 1 - x;
    }
    if (x < 0 || x >= n) {
        x = clamp(x, 0, n - 1);
        y = n - 1 - y;
    }
    return int2(x, y);
}

[numthreads(64, 1, 1)]
void cs_bounce_atlas(uint3 group : SV_GroupID, uint tid : SV_GroupIndex) {
    float4 h2 = bounce_head[2];
    uint nx = (uint)h2.x, ny = (uint)h2.y, total = nx * ny * (uint)h2.z;
    uint probe = (atlas_first + group.x) % total;
    uint at = 5 + probe * 7;
    float4 q0 = bounce_head[at], q1 = bounce_head[at + 1], q2 = bounce_head[at + 2], q3 = bounce_head[at + 3];
    float4 q4 = bounce_head[at + 4], q5 = bounce_head[at + 5], q6 = bounce_head[at + 6];
    float counts = q6.w > 0.0 ? 1.0 : 0.0;
    // Layout::cell: x fastest, then y, then z (the layer).
    uint3 corner = uint3(probe % nx * 10, probe / nx % ny * 10, probe / (nx * ny));
    for (uint k = tid; k < 100; k += 64) {
        int2 t = int2(k % 10, k / 10);
        int2 i = bounce_inner(t, 8);
        // volume::oct_decode of the texel's middle.
        float2 e = (float2(i) + 0.5) / 8.0 * 2.0 - 1.0;
        float y = 1.0 - abs(e.x) - abs(e.y);
        if (y < 0.0) {
            float2 sign_e = float2(e.x >= 0.0 ? 1.0 : -1.0, e.y >= 0.0 ? 1.0 : -1.0);
            e = float2((1.0 - abs(e.y)) * sign_e.x, (1.0 - abs(e.x)) * sign_e.y);
        }
        float3 d = normalize(float3(e.x, y, e.y));
        float3 l = q0.xyz;
        l += float3(q0.w, q1.xy) * d.y;
        l += float3(q1.zw, q2.x) * d.z;
        l += q2.yzw * d.x;
        l += q3.xyz * (d.x * d.y);
        l += float3(q3.w, q4.xy) * (d.y * d.z);
        l += float3(q4.zw, q5.x) * (3.0 * d.z * d.z - 1.0);
        l += q5.yzw * (d.x * d.z);
        l += q6.xyz * (d.x * d.x - d.y * d.y);
        bounce_light_out[corner + uint3(t, 0)] = float4(max(l, 0.0), counts);
        bounce_depth_out[corner + uint3(t, 0)] = bounce_maps[probe * 64 + i.y * 8 + i.x];
    }
}

// ---- cascades.rs, sun_shadows.rs, shadow.rs: the sun's zones ----

cbuffer Sun : register(b5) {
    row_major float4x4 zone_vp[4];
    float4 zone[4];        // where it ends, where the next blends in, normal offset, depth bias
    float4 zone_widen[4];  // x: texels its 3-texel box filter is widened by, y: texels along its map's side
    float4 zone_fade;      // where the fade starts, the distance, how many zones, the array's size
};

// cascades.rs's Zones::pick: the zone at view depth `depth` and how much of
// the next blends in; false past the distance.
bool zone_pick(float depth, out uint i, out float t) {
    i = 0;
    t = 0.0;
    if (!(depth < zone_fade.y)) {
        return false;
    }
    uint count = (uint)zone_fade.z;
    [loop] while (i + 1 < count && depth >= zone[i].x) {
        i++;
    }
    if (i + 1 < count && depth > zone[i].y) {
        t = (depth - zone[i].y) / (zone[i].x - zone[i].y);
    }
    return true;
}

// shadow.rs's kernel_below: the share of a 3-texel box blurred by a
// `widen`-texel box left of x texels from its centre.
float kernel_below(float x, float widen) {
    float outer = (3.0 + widen) * 0.5, inner = (3.0 - widen) * 0.5;
    if (x <= -outer) return 0.0;
    if (x < -inner) return (x + outer) * (x + outer) / (2.0 * 3.0 * widen);
    if (x <= inner) return (x + 3.0 * 0.5) / 3.0;
    if (x < outer) return 1.0 - (outer - x) * (outer - x) / (2.0 * 3.0 * widen);
    return 1.0;
}

// Zone z's lookup (ShadowMap::sample, or sample_wide when its filter is widened).
float zone_lit(uint z, float3 world, float3 n) {
    float size = zone_widen[z].y;
    float4 p = mul(zone_vp[z], float4(world + n * zone[z].z, 1.0));
    float u = (p.x + 1.0) * 0.5 * size;
    float v = (1.0 - p.y) * 0.5 * size;
    float depth = p.z * 0.5 + 0.5;
    if (u < 0.0 || u >= size || v < 0.0 || v >= size || depth > 1.0) {
        return 1.0;
    }
    float test = depth - zone[z].w;
    float widen = zone_widen[z].x;
    int last = (int)size - 1;
    float lit = 0.0;
    if (widen == 0.0) {
        // 4x4 texels weighted like a 3x3 box.
        float fx = u - 0.5, fy = v - 0.5;
        float tx = fx - floor(fx), ty = fy - floor(fy);
        float wx[4] = { 1.0 - tx, 1.0, 1.0, tx };
        float wy[4] = { 1.0 - ty, 1.0, 1.0, ty };
        int x0 = (int)floor(fx) - 1, y0 = (int)floor(fy) - 1;
        [unroll] for (int j = 0; j < 4; j++) {
            int y = clamp(y0 + j, 0, last);
            [unroll] for (int i = 0; i < 4; i++) {
                int x = clamp(x0 + i, 0, last);
                if (test <= shadow_maps.Load(int4(x, y, z, 0))) {
                    lit += wx[i] * wy[j];
                }
            }
        }
        return lit / 9.0;
    }
    float half_width = (3.0 + widen) * 0.5;
    float first_x = floor(u - half_width), first_y = floor(v - half_width);
    int nx = min((int)(floor(u + half_width) - first_x) + 1, 7);
    int ny = min((int)(floor(v + half_width) - first_y) + 1, 7);
    float wx[7], wy[7];
    [unroll] for (int k = 0; k < 7; k++) {
        float ex = first_x + (float)k - u, ey = first_y + (float)k - v;
        wx[k] = kernel_below(ex + 1.0, widen) - kernel_below(ex, widen);
        wy[k] = kernel_below(ey + 1.0, widen) - kernel_below(ey, widen);
    }
    int x0 = (int)first_x, y0 = (int)first_y;
    [loop] for (int j = 0; j < ny; j++) {
        int y = clamp(y0 + j, 0, last);
        [loop] for (int i = 0; i < nx; i++) {
            int x = clamp(x0 + i, 0, last);
            if (test <= shadow_maps.Load(int4(x, y, z, 0))) {
                lit += wx[i] * wy[j];
            }
        }
    }
    return lit;
}

// sun_shadows.rs's SunShadows::sample: the zone, the band, the fade.
float shadow_lit(float3 world, float3 n) {
    float depth = dot(world - eye, ray_forward);
    uint z;
    float t;
    if (!zone_pick(depth, z, t)) {
        return 1.0;
    }
    float lit = zone_lit(z, world, n);
    if (t > 0.0) {
        lit = lit + (zone_lit(z + 1, world, n) - lit) * t;
    }
    if (depth > zone_fade.x) {
        lit = 1.0 - (1.0 - lit) * ((zone_fade.y - depth) / (zone_fade.y - zone_fade.x));
    }
    return lit;
}

// ---- sample.rs: trilinear, wrapping, sRGB view; the level of detail from the steps ----

float4 read_group(int g, float3 at, float lod) {
    switch (g) {
    case 0: return image0.SampleLevel(image_sampler, at, lod);
    case 1: return image1.SampleLevel(image_sampler, at, lod);
    case 2: return image2.SampleLevel(image_sampler, at, lod);
    case 3: return image3.SampleLevel(image_sampler, at, lod);
    case 4: return image4.SampleLevel(image_sampler, at, lod);
    case 5: return image5.SampleLevel(image_sampler, at, lod);
    case 6: return image6.SampleLevel(image_sampler, at, lod);
    case 7: return image7.SampleLevel(image_sampler, at, lod);
    case 8: return image8.SampleLevel(image_sampler, at, lod);
    case 9: return image9.SampleLevel(image_sampler, at, lod);
    case 10: return image10.SampleLevel(image_sampler, at, lod);
    case 11: return image11.SampleLevel(image_sampler, at, lod);
    case 12: return image12.SampleLevel(image_sampler, at, lod);
    case 13: return image13.SampleLevel(image_sampler, at, lod);
    case 14: return image14.SampleLevel(image_sampler, at, lod);
    default: return image15.SampleLevel(image_sampler, at, lod);
    }
}

float3 read(Material m, float2 uv, float2 dx, float2 dy) {
    float4 size = image_size[m.group];
    float2 a = dx * size.xy, b = dy * size.xy;
    float lod = 0.5 * log2(max(dot(a, a), dot(b, b)));
    lod = min(max(lod, 0.0), size.z - 1.0);
    return read_group(m.group, float3(uv, m.layer), lod).rgb;
}

// ---- surface.rs ----

float3 albedo_at(float3 p, Material m) {
    if (m.checker_tile > 0.0) {
        int cell = (int)floor(p.x / m.checker_tile) + (int)floor(p.z / m.checker_tile);
        if ((cell & 1) == 1) {
            return m.checker_color;
        }
    }
    return m.albedo;
}

float3 triplanar(Material m, float3 c, float3 n, float3 dx, float3 dy) {
    float3 w = n * n;
    w = w * w;
    float sum = w.x + w.y + w.z;
    w = sum > 0.0 ? w / sum : 1.0 / 3.0;
    float2 t = m.tile;
    float3 rgb = 0.0;
    if (w.x > 0.0) {
        float s = n.x >= 0.0 ? 1.0 : -1.0;
        rgb += read(m, float2(-s * c.z, -c.y) * t, float2(dx.z, dx.y) * t, float2(dy.z, dy.y) * t) * w.x;
    }
    if (w.y > 0.0) {
        float s = n.y >= 0.0 ? 1.0 : -1.0;
        rgb += read(m, float2(c.x, s * c.z) * t, float2(dx.x, dx.z) * t, float2(dy.x, dy.z) * t) * w.y;
    }
    if (w.z > 0.0) {
        float s = n.z >= 0.0 ? 1.0 : -1.0;
        rgb += read(m, float2(s * c.x, -c.y) * t, float2(dx.x, dx.y) * t, float2(dy.x, dy.y) * t) * w.z;
    }
    return rgb;
}

float3 missing_color(float3 c, float3 n, bool uv) {
    float2 p;
    if (uv) {
        p = c.xy * 8.0;
    } else {
        float3 a = abs(n);
        p = (a.x >= a.y && a.x >= a.z) ? c.zy : (a.y >= a.z ? c.xz : c.xy);
        p = p * 4.0;
    }
    int cell = (int)floor(p.x) + (int)floor(p.y);
    return (cell & 1) == 1 ? float3(1.0, 0.0, 1.0) : float3(0.0, 0.0, 0.0);
}

// The base color: c is the object-frame position (or the UV), n the
// object-frame normal, dx and dy how c changes to the next pixel.
float3 surface_albedo(float3 world, float3 c, float3 n, float3 dx, float3 dy, Material m) {
    if (m.checker_tile >= 0.0) {
        return albedo_at(world, m);
    }
    if (m.uv) {
        n = float3(0.0, 0.0, 1.0);
    }
    if (m.checker_tile == MISSING) {
        return missing_color(c, n, m.uv);
    }
    float3 rgb = m.uv ? read(m, c.xy * m.tile, dx.xy * m.tile, dy.xy * m.tile) : triplanar(m, c, n, dx, dy);
    return m.albedo * rgb;
}

// ---- surface.rs's keeps and Cut: alpha cutout ----

float read_alpha(Material m, float2 uv, float2 dx, float2 dy) {
    float4 size = image_size[m.group];
    float2 a = dx * size.xy, b = dy * size.xy;
    float lod = 0.5 * log2(max(dot(a, a), dot(b, b)));
    lod = min(max(lod, 0.0), size.z - 1.0);
    return read_group(m.group, float3(uv, m.layer), lod).a;
}

// The image's alpha where surface_albedo reads its color (zero steps: its full size).
float image_alpha(Material m, float3 c, float3 n, float3 dx, float3 dy) {
    float2 t = m.tile;
    if (m.uv) {
        return read_alpha(m, c.xy * t, dx.xy * t, dy.xy * t);
    }
    float3 w = n * n;
    w = w * w;
    float sum = w.x + w.y + w.z;
    w = sum > 0.0 ? w / sum : 1.0 / 3.0;
    float a = 0.0;
    if (w.x > 0.0) {
        float s = n.x >= 0.0 ? 1.0 : -1.0;
        a += read_alpha(m, float2(-s * c.z, -c.y) * t, float2(dx.z, dx.y) * t, float2(dy.z, dy.y) * t) * w.x;
    }
    if (w.y > 0.0) {
        float s = n.y >= 0.0 ? 1.0 : -1.0;
        a += read_alpha(m, float2(c.x, s * c.z) * t, float2(dx.x, dx.z) * t, float2(dy.x, dy.z) * t) * w.y;
    }
    if (w.z > 0.0) {
        float s = n.z >= 0.0 ? 1.0 : -1.0;
        a += read_alpha(m, float2(s * c.x, -c.y) * t, float2(dx.x, dx.y) * t, float2(dy.x, dy.y) * t) * w.z;
    }
    return a;
}

// Throws the pixel away where a cutout's image is clear: its alpha below
// m.cutout. Only an image cuts (the missing checker is whole, as on the CPU).
void cut_away(Material m, float3 c, float3 n, float3 dx, float3 dy) {
    if (m.cutout > 0.0 && m.checker_tile == IMAGE) {
        clip(image_alpha(m, c, m.uv ? float3(0.0, 0.0, 1.0) : n, dx, dy) - m.cutout);
    }
}

// ---- lights.rs and clusters.rs: point lights and spotlights, by cluster ----
// lamps: 4 float4 each (gpu/lights.rs): place and 1/range², aim and cone
// scale, color times brightness and cone offset, shadow tile and fog strength.

Buffer<float4> lamps : register(t21);
Buffer<uint2> clusters : register(t22);
Buffer<uint> cluster_items : register(t23);

static const uint TILES_X = 16;
static const uint TILES_Y = 9;
static const uint SLICES = 24;

uint tile_of(float ndc, uint tiles) {
    return (uint)clamp(floor((ndc * 0.5 + 0.5) * tiles), 0.0, tiles - 1.0);
}

uint cluster_of(float3 p) {
    float4 q = float4(p, 1.0);
    float x = dot(view_proj[0], q), y = dot(view_proj[1], q), w = dot(view_proj[3], q);
    uint tx = tile_of(x / w, TILES_X), ty = tile_of(-(y / w), TILES_Y);
    float s = floor(log(max(dot(depth_row, q), cluster_near) / cluster_near) * slice_scale);
    uint slice = (uint)clamp(s, 0.0, SLICES - 1.0);
    return (slice * TILES_Y + ty) * TILES_X + tx;
}

// ---- spot_shadows.rs: a tile per shadowed spot, the sun's soft lookup ----

cbuffer Spots : register(b2) {
    row_major float4x4 spot_vp[8];
    float4 spot_texel[8];  // x: a texel's width per unit of distance from the spot
};
Texture2DArray<float> spot_maps : register(t24);

static const float SPOT_SIZE = 512.0;
static const float SPOT_NORMAL_TEXELS = 1.5;
static const float SPOT_TOWARD_TEXELS = 1.5;

// How much of the spot with tile t reaches world (l: towards it, d: how far).
float spot_lit(uint t, float3 world, float3 n, float3 l, float d) {
    float texel = d * spot_texel[t].x;
    float3 at = world + n * (texel * SPOT_NORMAL_TEXELS) + l * (texel * SPOT_TOWARD_TEXELS);
    float4 p = mul(spot_vp[t], float4(at, 1.0));
    if (p.w <= 0.0) {
        return 1.0;
    }
    float u = (p.x / p.w + 1.0) * 0.5 * SPOT_SIZE;
    float v = (1.0 - p.y / p.w) * 0.5 * SPOT_SIZE;
    float depth = p.z / p.w * 0.5 + 0.5;
    if (u < 0.0 || u >= SPOT_SIZE || v < 0.0 || v >= SPOT_SIZE || depth > 1.0) {
        return 1.0;
    }
    float fx = u - 0.5, fy = v - 0.5;
    float tx = fx - floor(fx), ty = fy - floor(fy);
    float wx[4] = { 1.0 - tx, 1.0, 1.0, tx };
    float wy[4] = { 1.0 - ty, 1.0, 1.0, ty };
    int x0 = (int)floor(fx) - 1, y0 = (int)floor(fy) - 1, last = (int)SPOT_SIZE - 1;
    float lit = 0.0;
    [unroll] for (int j = 0; j < 4; j++) {
        int y = clamp(y0 + j, 0, last);
        [unroll] for (int i = 0; i < 4; i++) {
            int x = clamp(x0 + i, 0, last);
            if (depth <= spot_maps.Load(int4(x, y, t, 0))) {
                lit += wx[i] * wy[j];
            }
        }
    }
    return lit / 9.0;
}

// ---- area.rs, ltc.rs, spot_soft.rs: lights with a size (light-shape, light-size) ----
// A lamp's rows 3 and 4 hold: tile, fog strength, half height, shape (1 sphere,
// 2 disk, 3 rect, 4 tube, plus 8 two-sided; 0 a plain point or spot); sideways
// direction and half width. The LTC table follows the split-sum table in dfg_table.

static const uint LAMP_ROWS = 5;
static const uint LTC_SIZE = 32;
static const float AREA_PI = 3.14159265;
static const float AREA_DISK_RADIUS = 1.0540188;
static const float AREA_SQUARE_RADIUS = 1.2533141;
static const float AREA_SMALL = 0.0625;
static const float SOFT_GOLDEN = 2.3999633;
static const float SOFT_GRAIN = 512.0;
static const uint SOFT_SEARCH_TAPS = 64;static const float SOFT_BASE_TAPS = 16.0;
static const float SOFT_TAPS_PER_TEXEL = 4.0;
static const float SOFT_MIN_TAPS = 32.0;
static const float SOFT_MAX_TAPS = 96.0;
static const float SOFT_SEARCH_REACH = 2.5;
static const float SOFT_MIN_COS = 0.1;
static const float SOFT_TRUSTED_HITS = 11.0;
static const float SOFT_FADE_HITS = 3.0;
static const float SOFT_MAX_RADIUS = 40.0;
static const float SOFT_MIN_RADIUS = 1.5;

struct LtcFit {
    float a;
    float b;
    float d;
    float mag;
    float fres;
};

// ltc.rs's lookup: Load the four cells around (n·v, roughness) and blend by hand.
LtcFit ltc_lookup(float nov, float r) {
    float last = LTC_SIZE - 1.0;
    float s = sqrt(1.0 - min(max(nov, 0.0), 1.0));
    float t = sqrt(min(max((r - MIN_ROUGHNESS) / (1.0 - MIN_ROUGHNESS), 0.0), 1.0));
    float fx = s * last, fy = t * last;
    float x0 = min(floor(fx), last - 1.0);
    float y0 = min(floor(fy), last - 1.0);
    float tx = fx - x0, ty = fy - y0;
    uint at = DFG_SIZE * DFG_SIZE + ((uint)y0 * LTC_SIZE + (uint)x0) * 3;
    float v[6];
    [unroll] for (uint k = 0; k < 3; k++) {
        float2 p = dfg_table[at + k], q = dfg_table[at + 3 + k];
        float2 e = dfg_table[at + LTC_SIZE * 3 + k], f = dfg_table[at + (LTC_SIZE + 1) * 3 + k];
        float2 top = p + (q - p) * tx;
        float2 bottom = e + (f - e) * tx;
        float2 m = top + (bottom - top) * ty;
        v[k * 2] = m.x;
        v[k * 2 + 1] = m.y;
    }
    LtcFit fit;
    fit.a = v[0];
    fit.b = v[1];
    fit.d = v[2];
    fit.mag = v[3];
    fit.fres = v[4];
    return fit;
}

float3 ltc_across(float3 w, out float3 e2) {
    float3 up = abs(w.y) > 0.99 ? float3(0.0, 0.0, 1.0) : float3(0.0, 1.0, 0.0);
    float3 e1 = normalize(cross(up, w));
    e2 = cross(w, e1);
    return e1;
}

// area.rs's edge: one edge's share of the polygon's form factor.
float3 ltc_edge(float3 v1, float3 v2) {
    float x = dot(v1, v2);
    float y = abs(x);
    float a = 0.8543985 + (0.4965155 + 0.0145206 * y) * y;
    float b = 3.4175940 + (4.1616724 + y) * y;
    float v = a / b;
    float t = x > 0.0 ? v : 0.5 / sqrt(max(1.0 - x * x, 1e-7)) - v;
    return cross(v1, v2) * t;
}

// area.rs's clip: the part of the polygon above z = 0, and how many corners it has.
uint ltc_clip(float3 p[8], uint n, out float3 cut[10]) {
    cut = (float3[10])0;
    uint m = 0;
    [loop] for (uint i = 0; i < n; i++) {
        float3 a = p[i], b = p[(i + 1) % n];
        if (a.z >= 0.0) {
            cut[m] = a;
            m++;
        }
        if ((a.z >= 0.0) != (b.z >= 0.0)) {
            cut[m] = a + (b - a) * (a.z / (a.z - b.z));
            m++;
        }
    }
    return m;
}

// area.rs's form: the form factor of a polygon already above z = 0.
float ltc_form(float3 cut[10], uint m) {
    float3 sum = 0.0;
    float3 prev = cut[m - 1] * (1.0 / max(length(cut[m - 1]), 1e-12));
    [loop] for (uint k = 0; k < m; k++) {
        float3 next = cut[k] * (1.0 / max(length(cut[k]), 1e-12));
        sum += ltc_edge(prev, next);
        prev = next;
    }
    return abs(sum.z);
}

// area.rs's ring: a round light's outline, an octagon or (looking small) a square.
uint area_ring(float3 c, float3 e1, float3 e2, float r, float d, out float3 p[8]) {
    static const float2 cs[8] = {
        float2(1.0, 0.0), float2(0.7071068, 0.7071068), float2(0.0, 1.0), float2(-0.7071068, 0.7071068),
        float2(-1.0, 0.0), float2(-0.7071068, -0.7071068), float2(0.0, -1.0), float2(0.7071068, -0.7071068)
    };
    p = (float3[8])0;
    if (r * r < AREA_SMALL * d * d) {
        [unroll] for (uint k = 0; k < 4; k++) {
            float2 q = cs[k * 2 + 1];
            p[k] = c + e1 * (q.x * r * AREA_SQUARE_RADIUS) + e2 * (q.y * r * AREA_SQUARE_RADIUS);
        }
        return 4;
    }
    [unroll] for (uint j = 0; j < 8; j++) {
        p[j] = c + e1 * (cs[j].x * r * AREA_DISK_RADIUS) + e2 * (cs[j].y * r * AREA_DISK_RADIUS);
    }
    return 8;
}

// area.rs's outline: the light's corners relative to the lit point; how many.
uint area_outline(uint shape, float3 dir, float3 right, float2 half_size, float3 to, float d, out float3 p[8]) {
    float3 up = cross(dir, right);
    float hw = half_size.x, hh = half_size.y;
    p = (float3[8])0;
    if (shape == 3) {
        float3 x = right * hw, y = up * hh;
        p[0] = to - x - y;
        p[1] = to + x - y;
        p[2] = to + x + y;
        p[3] = to - x + y;
        return 4;
    }
    if (shape == 2) {
        return area_ring(to, right, up, hw, d, p);
    }
    float3 w = to * (1.0 / max(d, 1e-6));
    if (shape == 1) {
        float3 e2;
        float3 e1 = ltc_across(w, e2);
        float wide = hw * (1.0 / sqrt(max(1.0 - (hw * hw) / max(d * d, 1e-6), 0.04)));
        return area_ring(to, e1, e2, min(wide, hw * 5.0), d, p);
    }
    float3 side = cross(right, w);
    if (dot(side, side) < 1e-8) {
        float3 unused;
        side = ltc_across(w, unused);
    }
    side = normalize(side) * hh;
    float3 axis = right * hw;
    p[0] = to - axis - side;
    p[1] = to + axis - side;
    p[2] = to + axis + side;
    p[3] = to - axis + side;
    return 4;
}

// spot_soft.rs's hash.
float soft_hash(int x, int y, int z) {
    uint h = ((uint)x * 0x8da6b343u) ^ ((uint)y * 0xd8163841u) ^ ((uint)z * 0xcb1ab31fu);
    h ^= h >> 13;
    h *= 0x5bd1e995u;
    h ^= h >> 15;
    return (float)(h & 0x00ffffffu) * (1.0 / 16777216.0);
}

float soft_depth(uint t, float depth) {
    float n = spot_texel[t].y, f = spot_texel[t].z;
    return n * f / (f - depth * (f - n));
}

// shadow.rs's compare (spot_soft.rs): the comparison sampler's bilinear share of the four texels
// round map pixel (x, y) that depth is not behind, blended by hand.
float soft_compare(uint t, float x, float y, float depth) {
    int last = (int)SPOT_SIZE - 1;
    float fx = x - 0.5, fy = y - 0.5;
    float x0 = floor(fx), y0 = floor(fy);
    float tx = fx - x0, ty = fy - y0;
    int i0 = clamp((int)x0, 0, last), i1 = clamp((int)x0 + 1, 0, last);
    int j0 = clamp((int)y0, 0, last), j1 = clamp((int)y0 + 1, 0, last);
    float a = depth <= spot_maps.Load(int4(i0, j0, t, 0)) ? 1.0 : 0.0;
    float b = depth <= spot_maps.Load(int4(i1, j0, t, 0)) ? 1.0 : 0.0;
    float c = depth <= spot_maps.Load(int4(i0, j1, t, 0)) ? 1.0 : 0.0;
    float d = depth <= spot_maps.Load(int4(i1, j1, t, 0)) ? 1.0 : 0.0;
    float top = a * (1.0 - tx) + b * tx;
    float bottom = c * (1.0 - tx) + d * tx;
    return top * (1.0 - ty) + bottom * ty;
}

// spot_soft.rs's lit_soft: how much of the area light with tile t reaches world.
float spot_soft(uint t, float3 world, float3 n, float3 l, float d, float soft) {
    float nudge = d * spot_texel[t].x;
    float3 at = world + n * (nudge * SPOT_NORMAL_TEXELS) + l * (nudge * SPOT_TOWARD_TEXELS);
    float4 p = mul(spot_vp[t], float4(at, 1.0));
    if (p.w <= 0.0) {
        return 1.0;
    }
    float u = (p.x / p.w + 1.0) * 0.5 * SPOT_SIZE;
    float v = (1.0 - p.y / p.w) * 0.5 * SPOT_SIZE;
    float depth = p.z / p.w * 0.5 + 0.5;
    if (u < 0.0 || u >= SPOT_SIZE || v < 0.0 || v >= SPOT_SIZE || depth > 1.0) {
        return 1.0;
    }
    int last = (int)SPOT_SIZE - 1;
    int3 q = (int3)floor(world * SOFT_GRAIN);
    float turn = 6.2831853 * soft_hash(q.x, q.y, q.z);
    float texel = p.w * spot_texel[t].x;
    float search = clamp(SOFT_SEARCH_REACH * soft / max(texel, 1e-6), SOFT_MIN_RADIUS, SOFT_MAX_RADIUS);
    float cs = clamp(dot(n, l), SOFT_MIN_COS, 1.0);
    float tilt = sqrt(1.0 - cs * cs) / cs;
    float sum = 0.0;
    uint found = 0;
    [loop] for (uint i = 0; i < SOFT_SEARCH_TAPS; i++) {
        float r = sqrt(((float)i + 0.5) / (float)SOFT_SEARCH_TAPS);
        float s, c;
        sincos((float)i * SOFT_GOLDEN + turn, s, c);
        int x = clamp((int)floor(u + c * r * search), 0, last), y = clamp((int)floor(v + s * r * search), 0, last);
        float stored = spot_maps.Load(int4(x, y, t, 0));
        if (depth > stored) {
            float gap = p.w - soft_depth(t, stored);
            if (gap > texel * (1.0 + r * search * tilt)) {
                sum += p.w - gap;
                found++;
            }
        }
    }
    if (found == 0) {
        return 1.0;
    }
    float blocker = sum / (float)found;
    float width = soft * max(p.w - blocker, 0.0) / max(blocker * p.w * spot_texel[t].x, 1e-6);
    float trust = min((float)found / SOFT_TRUSTED_HITS, 1.0);
    float radius = clamp(search + (width - search) * trust, SOFT_MIN_RADIUS, SOFT_MAX_RADIUS);
    uint count = (uint)clamp(SOFT_BASE_TAPS + SOFT_TAPS_PER_TEXEL * radius, SOFT_MIN_TAPS, SOFT_MAX_TAPS);
    float lit = 0.0;
    [loop] for (uint j = 0; j < count; j++) {
        float r = sqrt(((float)j + 0.5) / (float)count);
        float s, c;
        sincos((float)j * SOFT_GOLDEN + turn, s, c);
        lit += soft_compare(t, u + c * r * radius, v + s * r * radius, depth);
    }
    float share = min((float)found / SOFT_FADE_HITS, 1.0);
    return 1.0 - (1.0 - lit / (float)count) * share;
}

// area.rs's shine: what an area lamp adds at world.
void area_shine(float4 a, float4 b, float4 c, float4 e, float4 f, float3 world, float3 n, float3 v, Spec s,
                inout float3 light, inout float3 highlight) {
    float3 to = a.xyz - world;
    float d2 = dot(to, to);
    float x = d2 * a.w;
    if (x >= 1.0) {
        return;
    }
    float d = sqrt(d2);
    float3 l = to * (1.0 / max(d, 1e-6));
    uint code = (uint)(e.w + 0.5);
    uint shape = code & 7;
    bool two_sided = code >= 8;
    if ((shape == 2 || shape == 3) && !two_sided && dot(to, b.xyz) >= 0.0) {
        return;
    }
    float w = saturate(1.0 - x * x);
    float cone = saturate(-dot(l, b.xyz) * b.w + c.w);
    float k = w * w * (cone * cone);
    if (k <= 0.0) {
        return;
    }
    float hw = f.w, hh = e.z;
    if (e.x >= 0.0) {
        float soft = shape <= 2 ? hw : 0.5 * (hw + hh);
        k *= spot_soft((uint)e.x, world, n, l, d, soft);
        if (k <= 0.0) {
            return;
        }
    }
    float3 corners[8];
    uint count = area_outline(shape, b.xyz, f.xyz, float2(hw, hh), to, d, corners);
    float3 t1 = v - n * dot(v, n);
    if (dot(t1, t1) < 1e-8) {
        float3 unused;
        t1 = ltc_across(n, unused);
    }
    t1 = normalize(t1);
    float3 t2 = cross(n, t1);
    float3 local[8];
    [unroll] for (uint i = 0; i < 8; i++) {
        local[i] = float3(dot(corners[i], t1), dot(corners[i], t2), dot(corners[i], n));
    }
    float3 cut[10];
    uint kept = ltc_clip(local, count, cut);
    if (kept < 3) {
        return;
    }
    float diffuse = ltc_form(cut, kept);
    if (diffuse <= 0.0) {
        return;
    }
    LtcFit fit = ltc_lookup(s.nov, sqrt(s.a));
    float3 turned[10];
    [unroll] for (uint m = 0; m < 10; m++) {
        turned[m] = float3(fit.a * cut[m].x + fit.b * cut[m].z, cut[m].y, fit.d * cut[m].z);
    }
    float shiny = ltc_form(turned, kept);
    float area = shape <= 2 ? AREA_PI * hw * hw : 4.0 * hw * hh;
    float scale = k * AREA_PI * (1.0 / area);
    light += c.xyz * (scale * diffuse);
    float3 weight = s.f0 * fit.mag + (1.0 - s.f0) * fit.fres;
    highlight += weight * (c.xyz * (scale * shiny));
}

// What lamp i adds: light for the diffuse part, and the highlight.
void shine(uint i, float3 world, float3 n, float3 v, Spec s, inout float3 light, inout float3 highlight) {
    float4 a = lamps[i * LAMP_ROWS], b = lamps[i * LAMP_ROWS + 1], c = lamps[i * LAMP_ROWS + 2];
    float4 e = lamps[i * LAMP_ROWS + 3];
    if (e.w > 0.5) {
        area_shine(a, b, c, e, lamps[i * LAMP_ROWS + 4], world, n, v, s, light, highlight);
        return;
    }
    float3 to = a.xyz - world;
    float d2 = dot(to, to);
    float x = d2 * a.w;
    if (x >= 1.0) {
        return;
    }
    float d = sqrt(d2);
    float3 l = to * (1.0 / max(d, 1e-6));
    float n_dot_l = dot(n, l);
    if (n_dot_l <= 0.0) {
        return;
    }
    float w = saturate(1.0 - x * x);
    float cone = saturate(-dot(l, b.xyz) * b.w + c.w);
    float k = w * w / max(d2, 1e-4) * (cone * cone);
    if (k <= 0.0) {
        return;
    }
    if (e.x >= 0.0) {
        k *= spot_lit((uint)e.x, world, n, l, d);
        if (k <= 0.0) {
            return;
        }
    }
    // The surface model (brdf.rs), as the sun's in shade.
    float3 lit = c.xyz * (k * n_dot_l);
    float3 h = normalize(l + v);
    float noh = max(dot(n, h), 0.0);
    float voh = max(dot(v, h), 0.0);
    float3 nxh = cross(n, h);
    float spec = d_ggx_pi(noh, dot(nxh, nxh), s.a) * v_smith(s.nov, n_dot_l, s.a2);
    float3 fresnel = s.f0 + (1.0 - s.f0) * schlick_weight(voh);
    light += lit;
    highlight += fresnel * (lit * spec);
}

// ---- fog.rs and fog_volume.rs: the fog as one medium, its light volume (gpu/fog.rs) ----
// The volume: per column (fog_cols x fog_rows) fog_slices + 1 texels, the
// light scattered toward the eye (rgb) and what the fog lets through (a).
// cs_fog_light writes each slice's own light and optical depth through u7,
// cs_fog_sum reads them (t75) and sums each column front to back into the
// volume (u7), which the lit, see-through and sky shaders read (t74).

Buffer<float4> fog_volume : register(t74);
Buffer<float4> fog_segments : register(t75);
RWBuffer<float4> fog_out : register(u7);

static const float FOG_MAX_EXPONENT = 40.0;
static const float FOG_NEAR2 = 0.25;
static const float FOG_PI = 3.14159265;

// scene::Fog::lit: the volume scatters light (else it is there only for the noise).
bool fog_lit() {
    return any(fog_scatter != 0.0);
}

float fog_height_term(float y) {
    return exp(min(-fog_falloff * (y - fog_height), FOG_MAX_EXPONENT));
}

// fog.rs's optical_depth: how much fog lies between from and to, dist apart.
float fog_optical_depth(float3 from, float3 to, float dist) {
    if (fog_falloff == 0.0) {
        return dist * fog_density;
    }
    // From the larger end's exponent, so nothing overflows far above the fog.
    float a = min(-fog_falloff * (from.y - fog_height), FOG_MAX_EXPONENT);
    float b = min(-fog_falloff * (to.y - fog_height), FOG_MAX_EXPONENT);
    float x = abs(a - b);
    float mean = x < 1e-4 ? 1.0 - 0.5 * x : (1.0 - exp(-x)) / x;
    return dist * fog_density * exp(max(a, b)) * mean;
}

float fog_hash(int x, int y, int z) {
    uint h = ((uint)x * 0x8da6b343u) ^ ((uint)y * 0xd8163841u) ^ ((uint)z * 0xcb1ab31fu);
    h ^= h >> 13;
    h *= 0x5bd1e995u;
    h ^= h >> 15;
    return (float)(h & 0x00ffffffu) * (1.0 / 16777216.0);
}

float fog_value_noise(float3 p) {
    float3 f = floor(p);
    int ix = (int)f.x, iy = (int)f.y, iz = (int)f.z;
    float3 t = p - f;
    t = t * t * (3.0 - 2.0 * t);
    float r00 = fog_hash(ix, iy, iz) + (fog_hash(ix + 1, iy, iz) - fog_hash(ix, iy, iz)) * t.x;
    float r10 = fog_hash(ix, iy + 1, iz) + (fog_hash(ix + 1, iy + 1, iz) - fog_hash(ix, iy + 1, iz)) * t.x;
    float r01 = fog_hash(ix, iy, iz + 1) + (fog_hash(ix + 1, iy, iz + 1) - fog_hash(ix, iy, iz + 1)) * t.x;
    float r11 = fog_hash(ix, iy + 1, iz + 1) + (fog_hash(ix + 1, iy + 1, iz + 1) - fog_hash(ix, iy + 1, iz + 1)) * t.x;
    float near = r00 + (r10 - r00) * t.y;
    float far = r01 + (r11 - r01) * t.y;
    return near + (far - near) * t.z;
}

float fog_noise_term(float3 p) {
    if (fog_noise <= 0.0) {
        return 1.0;
    }
    float3 q = p * (1.0 / max(fog_noise_size, 0.01));
    float n = (2.0 * fog_value_noise(q) + fog_value_noise(q * 2.03 + 17.0)) * (1.0 / 3.0);
    return max(1.0 + fog_noise * (2.0 * n - 1.0), 0.0);
}

float fog_density_at(float3 p) {
    return fog_density * fog_height_term(p.y) * fog_noise_term(p);
}

float fog_phase(float g, float c) {
    float d = max(1.0 + g * g - 2.0 * g * c, 1e-6);
    return (1.0 - g * g) * (1.0 / (4.0 * FOG_PI)) / (d * sqrt(d));
}

// fog_volume.rs's lamps_at: the lamps' light at p in the fog, seen along dir.
float3 fog_lamps(float3 p, float3 dir) {
    float3 sum = 0.0;
    if (light_count < 0.5) {
        return sum;
    }
    uint2 cell = clusters[cluster_of(p)];
    [loop] for (uint j = 0; j < cell.y; j++) {
        uint i = cluster_items[cell.x + j];
        float4 a = lamps[i * LAMP_ROWS], b = lamps[i * LAMP_ROWS + 1], c = lamps[i * LAMP_ROWS + 2];
        float4 e = lamps[i * LAMP_ROWS + 3];
        float3 to = a.xyz - p;
        float d2 = dot(to, to);
        float x = d2 * a.w;
        if (x >= 1.0 || e.y <= 0.0) {
            continue;
        }
        float d = sqrt(d2);
        float3 l = to * (1.0 / max(d, 1e-6));
        float w = saturate(1.0 - x * x);
        float cone = saturate(-dot(l, b.xyz) * b.w + c.w);
        float k = w * w / max(d2, FOG_NEAR2) * (cone * cone);
        if (k <= 0.0) {
            continue;
        }
        if (e.x >= 0.0) {
            k *= spot_lit((uint)e.x, p, l, l, d);
        }
        sum += c.xyz * (k * e.y * fog_phase(fog_g, dot(l, dir)));
    }
    return sum;
}

// FogVolume::march, one slice of one column: its own light and optical depth.
[numthreads(8, 8, 1)]
void cs_fog_light(uint3 id : SV_DispatchThreadID) {
    uint cols = (uint)fog_cols, rows = (uint)fog_rows, slices = (uint)fog_slices, samples = (uint)fog_samples;
    if (id.x >= cols || id.y >= rows) {
        return;
    }
    uint k = id.z + 1;
    float x = ((float)id.x + 0.5) / (float)cols * 2.0 - 1.0;
    float y = -(((float)id.y + 0.5) / (float)rows * 2.0 - 1.0);
    float3 d = ray_forward + ray_right * x + ray_up * y;
    float len = length(d);
    float3 dir = d * (1.0 / len);
    float3 sun = sun_color * fog_phase(fog_g, dot(dir, sun_dir));
    float t0 = (float)(k - 1) / (float)slices, t1 = (float)k / (float)slices;
    float z0 = fog_far * (t0 * t0), z1 = fog_far * (t1 * t1);
    float n = (float)samples;
    float dz = (z1 - z0) / n;
    float h = dz * len;
    float3 seg = 0.0;
    float kept = 1.0, depth = 0.0;
    [loop] for (uint j = 0; j < samples; j++) {
        float3 p = eye + d * (z0 + ((float)j + 0.5) * dz);
        float sigma = fog_density_at(p);
        float3 lit = 0.0;
        if (fog_lit()) {   // unlit (only uneven) it scatters nothing
            float shadow = shadows_on > 0.5 ? shadow_lit(p, sun_dir) : 1.0;
            lit = sun * shadow + fog_lamps(p, dir);
        }
        float e = exp(-sigma * h);
        seg = seg + lit * (kept * (1.0 - e));
        kept *= e;
        depth += sigma * h;
    }
    fog_out[(id.y * cols + id.x) * (slices + 1) + k] = float4(seg * fog_scatter, depth);
}

// FogVolume::march's sum: each column front to back.
[numthreads(8, 8, 1)]
void cs_fog_sum(uint3 id : SV_DispatchThreadID) {
    uint cols = (uint)fog_cols, rows = (uint)fog_rows, slices = (uint)fog_slices;
    if (id.x >= cols || id.y >= rows) {
        return;
    }
    uint base = (id.y * cols + id.x) * (slices + 1);
    fog_out[base] = float4(0.0, 0.0, 0.0, 1.0);
    float3 light = 0.0;
    float through = 1.0;
    [loop] for (uint k = 1; k <= slices; k++) {
        float4 s = fog_segments[base + k];
        light = light + s.rgb * through;
        through *= exp(-s.a);
        fog_out[base + k] = float4(light, through);
    }
}

// FogVolume::texel_at: the texels around (fx, fy, fz) blended by hand, along the slices first.
float4 fog_texel(float fx, float fy, float fz) {
    uint cols = (uint)fog_cols, rows = (uint)fog_rows, slices = (uint)fog_slices;
    fx = clamp(fx, 0.0, fog_cols - 1.0);
    fy = clamp(fy, 0.0, fog_rows - 1.0);
    fz = clamp(fz, 0.0, fog_slices);
    float x0 = floor(fx), y0 = floor(fy), z0 = floor(fz);
    float tx = fx - x0, ty = fy - y0, tz = fz - z0;
    uint ux = (uint)x0, uy = (uint)y0, uz = (uint)z0;
    uint ux1 = min(ux + 1, cols - 1), uy1 = min(uy + 1, rows - 1), uz1 = min(uz + 1, slices);
    uint d = slices + 1;
    uint corner[4] = { uy * cols + ux, uy * cols + ux1, uy1 * cols + ux, uy1 * cols + ux1 };
    float4 v[4];
    [unroll] for (uint i = 0; i < 4; i++) {
        float4 a = fog_volume[corner[i] * d + uz], b = fog_volume[corner[i] * d + uz1];
        v[i] = a + (b - a) * tz;
    }
    float4 top = v[0] + (v[1] - v[0]) * tx;
    float4 bottom = v[2] + (v[3] - v[2]) * tx;
    return top + (bottom - top) * ty;
}

// FogVolume::sample: the light in front of world and what reaches it.
float4 fog_sample(float3 world) {
    float4 q = float4(world, 1.0);
    float x = dot(view_proj[0], q), y = dot(view_proj[1], q), w = dot(view_proj[3], q);
    w = abs(w) > 1e-6 ? w : 1e-6;
    float fx = (x / w * 0.5 + 0.5) * fog_cols - 0.5;
    float fy = (0.5 - y / w * 0.5) * fog_rows - 0.5;
    float fz = sqrt(clamp(dot(world - eye, fog_forward) / fog_far, 0.0, 1.0)) * fog_slices;
    return fog_texel(fx, fy, fz);
}

// fog.rs's ambient: the sky's light the fog scatters, the same every way one looks.
float3 fog_ambient() {
    return max(sky_light[0].xyz, 0.0) * ambient * fog_albedo;
}

// fog.rs's color: the lit fog's own colour looking along unit dir.
float3 fog_color(float3 dir) {
    return fog_ambient() + sun_color * fog_phase(fog_g, dot(dir, sun_dir)) * fog_scatter;
}

// fog.rs's past: what the fog lets through from edge to end metres along unit dir from the eye.
float fog_past(float3 from, float3 dir, float edge, float end) {
    if (end <= edge) {
        return 1.0;
    }
    float rest = fog_optical_depth(from, from + dir * end, end) - fog_optical_depth(from, from + dir * edge, edge);
    return exp(-max(rest, 0.0));
}

// fog.rs's fogged: a surface's light seen through the fog from `from`, dist away along dir.
float3 fogged(float3 color, float3 haze, float3 from, float3 world, float dist, float3 dir) {
    if (fog_far <= 0.0) {
        float fog = 1.0 - exp(-fog_optical_depth(from, world, dist));
        return lerp(color, haze, fog);
    }
    float4 f = fog_sample(world);
    float depth = dot(world - eye, fog_forward);
    float beyond = depth > fog_far ? fog_past(from, dir, dist * (fog_far / depth), dist) : 1.0;
    if (!fog_lit()) {
        return lerp(color, haze, 1.0 - f.a * beyond);
    }
    return color * (f.a * beyond) + fog_ambient() * (1.0 - f.a) + fog_color(dir) * (f.a * (1.0 - beyond)) + f.rgb;
}

// fog.rs's sky_seen: the sky's light c along unit dir through the fog, the volume's far texel f.
float3 fog_sky_seen(float3 c, float3 dir, float4 f) {
    float along = dot(dir, fog_forward);
    float rest = along > 1e-4 ? fog_past(eye, dir, fog_far / along, fog_sky_far) : 0.0;
    return c * (f.a * rest) + fog_ambient() * (1.0 - f.a) + fog_color(dir) * (f.a * (1.0 - rest)) + f.rgb;
}

// ---- shading.rs ----

// A pixel's surface (shading.rs's Surf4): what its material and maps make of it.
struct Surf {
    float3 albedo;
    float metallic;
    float roughness;   // perceptual, before shade's clamp
    float occlusion;   // how much of the sky's light reaches it
    float3 glow;
    float3 n;          // the unit normal light sees (the normal map's, or the surface's)
};

// A surface with its material's finish everywhere and no maps.
Surf plain_surface(Material m, float3 albedo, float3 normal) {
    Surf s;
    s.albedo = albedo;
    s.metallic = m.metallic;
    s.roughness = m.roughness;
    s.occlusion = 1.0;
    s.glow = m.glow;
    s.n = normalize(normal);
    return s;
}

// Lagarde's specular occlusion (shading.rs's specular_occlusion): 1 without occlusion.
float specular_occlusion(float nov, float ao, float r) {
    if (ao >= 1.0) {
        return 1.0;
    }
    return saturate(pow(nov + ao, exp2(-16.0 * r - 1.0)) - 1.0 + ao);
}

// mask: the sun's share from the shadow mask, or below 0 to look it up here.
float3 shade(float3 world, float3 normal, Material m, Surf s, float mask) {
    float3 geo = normalize(normal);
    float3 n = s.n;
    float3 to_eye = to_eye_of(world);
    float dist = max(length(to_eye), 1e-6);
    float3 v = to_eye * (1.0 / dist);
    float nov = max(dot(n, v), MIN_NOV);

    float nol = max(dot(n, sun_dir), 0.0);
    float sun = nol > 0.0 ? (mask >= 0.0 ? mask : (shadows_on > 0.5 ? shadow_lit(world, geo) : 1.0)) : 0.0;

    float r = min(max(s.roughness, MIN_ROUGHNESS), 1.0);
    float a = r * r;
    float a2 = a * a;
    float3 diffuse_color = s.albedo * (1.0 - s.metallic);
    float3 f0 = f0_of(s.albedo, s.metallic, m.reflectance);
    float2 dfg = dfg_lookup(nov, r);
    float3 comp = energy_compensation(f0, dfg);

    // The sun.
    float3 h = normalize(sun_dir + v);
    float noh = max(dot(n, h), 0.0);
    float voh = max(dot(v, h), 0.0);
    float3 nxh = cross(n, h);
    float spec = d_ggx_pi(noh, dot(nxh, nxh), a) * v_smith(nov, nol, a2);
    float3 fresnel = f0 + (1.0 - f0) * schlick_weight(voh);
    float3 sun_light = sun_color * (nol * sun);
    float3 fill = bounce_fill(sky_irradiance(n) * ambient, world, geo, n, v) * s.occlusion;
    float3 color = diffuse_color * (fill + sun_light) + fresnel * comp * (sun_light * spec);

    if (light_count > 0.5) {
        Spec sp;
        sp.f0 = f0;
        sp.a = a;
        sp.a2 = a2;
        sp.nov = nov;
        float3 light = 0.0, shine_sum = 0.0;
        uint2 cell = clusters[cluster_of(world)];
        [loop] for (uint j = 0; j < cell.y; j++) {
            shine(cluster_items[cell.x + j], world, n, v, sp, light, shine_sum);
        }
        color = color + diffuse_color * light + shine_sum * comp;
    }

    // The sky's reflection, faded where the bent normal reflects below the surface.
    float3 mirrored;
    float3 sky_spec = specular_sky(n, v, a, mirrored);
    float horizon_fade = min(1.0 + dot(mirrored, geo), 1.0);
    float occluded = specular_occlusion(nov, s.occlusion, r);
    float3 env_f = f0 * dfg.x + dfg.y;
    float3 reflected = sky_spec * sky_reflect * env_f * comp;
    color = color + reflected * (occluded * (horizon_fade * horizon_fade)) + s.glow;

    color = aerial(color, -v, dist);
    return fogged(color, haze_color(-v), world + to_eye, world, dist, -v);
}

// ---- surface.rs's textured4: the finish maps ----

Buffer<float2> image_places : register(t42);  // per scene image: group, layer (-1: unusable)
Texture2DArray<float4> data0 : register(t43);  // the groups again, read as numbers
Texture2DArray<float4> data1 : register(t44);
Texture2DArray<float4> data2 : register(t45);
Texture2DArray<float4> data3 : register(t46);
Texture2DArray<float4> data4 : register(t47);
Texture2DArray<float4> data5 : register(t48);
Texture2DArray<float4> data6 : register(t49);
Texture2DArray<float4> data7 : register(t50);
Texture2DArray<float4> data8 : register(t51);
Texture2DArray<float4> data9 : register(t52);
Texture2DArray<float4> data10 : register(t53);
Texture2DArray<float4> data11 : register(t54);
Texture2DArray<float4> data12 : register(t55);
Texture2DArray<float4> data13 : register(t56);
Texture2DArray<float4> data14 : register(t57);
Texture2DArray<float4> data15 : register(t58);

float4 read_data_group(int g, float3 at, float lod) {
    switch (g) {
    case 0: return data0.SampleLevel(image_sampler, at, lod);
    case 1: return data1.SampleLevel(image_sampler, at, lod);
    case 2: return data2.SampleLevel(image_sampler, at, lod);
    case 3: return data3.SampleLevel(image_sampler, at, lod);
    case 4: return data4.SampleLevel(image_sampler, at, lod);
    case 5: return data5.SampleLevel(image_sampler, at, lod);
    case 6: return data6.SampleLevel(image_sampler, at, lod);
    case 7: return data7.SampleLevel(image_sampler, at, lod);
    case 8: return data8.SampleLevel(image_sampler, at, lod);
    case 9: return data9.SampleLevel(image_sampler, at, lod);
    case 10: return data10.SampleLevel(image_sampler, at, lod);
    case 11: return data11.SampleLevel(image_sampler, at, lod);
    case 12: return data12.SampleLevel(image_sampler, at, lod);
    case 13: return data13.SampleLevel(image_sampler, at, lod);
    case 14: return data14.SampleLevel(image_sampler, at, lod);
    default: return data15.SampleLevel(image_sampler, at, lod);
    }
}

// Scene image k at uv (steps dx, dy): numbers, or linear colors.
float4 read_image(float2 place, bool data, float2 uv, float2 dx, float2 dy) {
    int g = (int)place.x;
    float4 size = image_size[g];
    float2 a = dx * size.xy, b = dy * size.xy;
    float lod = 0.5 * log2(max(dot(a, a), dot(b, b)));
    lod = min(max(lod, 0.0), size.z - 1.0);
    float3 at = float3(uv, place.y);
    return data ? read_data_group(g, at, lod) : read_group(g, at, lod);
}

// The three sides' weights (surface.rs's weights).
float3 side_weights(float3 n) {
    float3 w = n * n;
    w = w * w;
    float sum = w.x + w.y + w.z;
    return sum > 0.0 ? w / sum : 1.0 / 3.0;
}

// A map's value: by UV, or each side's blended by the normal (surface.rs's read_at).
float4 read_map(float2 place, bool data, bool uv, float2 tile, float3 c, float3 n, float3 dx, float3 dy) {
    if (uv) {
        return read_image(place, data, c.xy * tile, dx.xy * tile, dy.xy * tile);
    }
    float3 w = side_weights(n);
    float4 v = 0.0;
    if (w.x > 0.0) {
        float s = n.x >= 0.0 ? 1.0 : -1.0;
        v += read_image(place, data, float2(-s * c.z, -c.y) * tile, float2(dx.z, dx.y) * tile, float2(dy.z, dy.y) * tile) * w.x;
    }
    if (w.y > 0.0) {
        float s = n.y >= 0.0 ? 1.0 : -1.0;
        v += read_image(place, data, float2(c.x, s * c.z) * tile, float2(dx.x, dx.z) * tile, float2(dy.x, dy.z) * tile) * w.y;
    }
    if (w.z > 0.0) {
        float s = n.z >= 0.0 ? 1.0 : -1.0;
        v += read_image(place, data, float2(s * c.x, -c.y) * tile, float2(dx.x, dx.y) * tile, float2(dy.x, dy.y) * tile) * w.z;
    }
    return v;
}

// A normal map texel as a unit tangent-space normal, its XY times scale.
float3 decode_normal(float4 v, float scale) {
    float3 n = float3((v.x * 2.0 - 1.0) * scale, (v.y * 2.0 - 1.0) * scale, v.z * 2.0 - 1.0);
    float len = length(n);
    return len > 0.0 ? n * (1.0 / len) : float3(0.0, 0.0, 1.0);
}

// surface.rs's toksvig: roughness widened by how much the texel's normals disagree.
float toksvig(float roughness, float len, float scale) {
    if (len >= 1.0) {
        return roughness;
    }
    float r = max(len, 1e-3);
    float spread = (1.0 - r * r) / (r * (3.0 - r * r));
    float a = roughness * roughness;
    float a2 = min(a * a + 2.0 * spread * (scale * scale), 1.0);
    return sqrt(sqrt(a2));
}

// The pixel's object, as the textured shaders know it.
struct Place {
    float3 c;            // object-frame position, or the UV
    float3 n;            // object-frame normal (for the sides' weights)
    float3 dx, dy;       // how c changes to the next pixel
    float3 dwx, dwy;     // how the world position changes
    float3 axis0, axis1, axis2;  // the object's axes in the world (LocalFrame's rows)
    bool uv;
};

// surface.rs's bent_normal: the normal map's world normal and its texel's average length.
float3 bent_normal(float2 place, float2 tile, float scale, Place p, float3 geo, out float len) {
    if (p.uv) {
        float4 v = read_image(place, true, p.c.xy * tile, p.dx.xy * tile, p.dy.xy * tile);
        float3 m = decode_normal(v, scale);
        len = v.w;
        float2 du = p.dx.xy * tile, dv = p.dy.xy * tile;
        float3 dp2perp = cross(p.dwy, geo), dp1perp = cross(geo, p.dwx);
        float3 tangent = dp2perp * du.x + dp1perp * dv.x;
        float3 down = dp2perp * du.y + dp1perp * dv.y;
        float most = max(dot(tangent, tangent), dot(down, down));
        if (most <= 0.0) {
            return geo;
        }
        // The screen steps' signed area: negative on the D3D screen (down is -up).
        float inv = (dot(p.dwx, dp2perp) < 0.0 ? -1.0 : 1.0) / sqrt(most);
        return normalize(tangent * (inv * m.x) - down * (inv * m.y) + geo * m.z);
    }
    float3 w = side_weights(p.n);
    float3 c = p.c, dx = p.dx, dy = p.dy, n = p.n;
    float3 local = 0.0;
    len = 0.0;
    if (w.x > 0.0) {
        float s = n.x >= 0.0 ? 1.0 : -1.0;
        float4 v = read_image(place, true, float2(-s * c.z, -c.y) * tile, float2(dx.z, dx.y) * tile, float2(dy.z, dy.y) * tile);
        float3 m = decode_normal(v, scale);
        local += (float3(0.0, 0.0, -s) * m.x + float3(0.0, m.y, 0.0) + float3(s * m.z, 0.0, 0.0)) * w.x;
        len += v.w * w.x;
    }
    if (w.y > 0.0) {
        float s = n.y >= 0.0 ? 1.0 : -1.0;
        float4 v = read_image(place, true, float2(c.x, s * c.z) * tile, float2(dx.x, dx.z) * tile, float2(dy.x, dy.z) * tile);
        float3 m = decode_normal(v, scale);
        local += (float3(m.x, 0.0, 0.0) + float3(0.0, 0.0, -s * m.y) + float3(0.0, s * m.z, 0.0)) * w.y;
        len += v.w * w.y;
    }
    if (w.z > 0.0) {
        float s = n.z >= 0.0 ? 1.0 : -1.0;
        float4 v = read_image(place, true, float2(s * c.x, -c.y) * tile, float2(dx.x, dx.y) * tile, float2(dy.x, dy.y) * tile);
        float3 m = decode_normal(v, scale);
        local += (float3(s * m.x, 0.0, 0.0) + float3(0.0, m.y, 0.0) + float3(0.0, 0.0, s * m.z)) * w.z;
        len += v.w * w.z;
    }
    float3 world = p.axis0 * local.x + p.axis1 * local.y + p.axis2 * local.z;
    float l = length(world);
    return l > 0.0 ? world * (1.0 / l) : geo;
}

// The surface of a textured or mapped pixel: its material's finish, changed
// by the maps its row of the material table names. inside: lit from inside.
Surf mapped_surface(Material m, uint object, float3 albedo, float3 normal, Place p, bool inside) {
    Surf s = plain_surface(m, albedo, normal);
    uint row = object * 6;
    float4 maps = materials[row + 5];
    float4 r2 = materials[row + 2], r3 = materials[row + 3];
    float2 tile = r2.xy;
    // A map whose image can't be read is left out.
    float2 places[4];
    bool has[4];
    [unroll] for (int k = 0; k < 4; k++) {
        places[k] = maps[k] >= 0.0 ? image_places[(uint)maps[k]] : float2(-1.0, -1.0);
        has[k] = places[k].x >= 0.0;
    }
    if (has[2]) {
        float4 mr = read_map(places[2], true, p.uv, tile, p.c, p.n, p.dx, p.dy);
        s.metallic = s.metallic * mr.z;
        s.roughness = s.roughness * mr.y;
    }
    if (has[1]) {
        float ao = read_map(places[1], true, p.uv, tile, p.c, p.n, p.dx, p.dy).x;
        s.occlusion = 1.0 + r3.y * (ao - 1.0);
    }
    if (has[3]) {
        s.glow = s.glow * read_map(places[3], false, p.uv, tile, p.c, p.n, p.dx, p.dy).xyz;
    }
    if (has[0]) {
        float len;
        s.n = bent_normal(places[0], tile, r3.z, p, normalize(normal), len);
        s.roughness = toksvig(s.roughness, len, r3.z);
    }
    if (inside) {
        s.n = -s.n;
    }
    return s;
}

// ---- passes ----

struct SceneIn {
    float3 pos : POSITION;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD;
};

// Plain and checkered objects (and every object in a debug view) take
// vs_scene and ps_lit, which pass and do no more than before images existed;
// objects showing an image or the missing checker take vs_textured and
// ps_textured (instances.rs batches them apart).
struct SceneOut {
    float4 clip : SV_Position;
    float3 world : WORLD;
    float3 normal : NORMAL;
    nointerpolation float4 albedo : ALBEDO;      // w: the pattern
    nointerpolation float3 checker : CHECKER;
    nointerpolation float3 pick : PICK;
    nointerpolation uint object : OBJECT;        // its row in the material table
};

struct TexturedOut {
    SceneOut s;
    float3 local : LOCAL;                        // object-frame position (surface.rs), or the UV
    float3 local_normal : LOCALNORMAL;           // object-frame normal, to a positive scale
    nointerpolation float4 image : IMAGE;        // tile U, V, layer, group
    nointerpolation float uv : UVMODE;           // 1 if UVs place images
    nointerpolation float3 axis0 : AXIS0;        // the object's axes in the world (surface.rs's LocalFrame)
    nointerpolation float3 axis1 : AXIS1;
    nointerpolation float3 axis2 : AXIS2;
};

// The model matrix (its last row is always 0, 0, 0, 1) applied to a point.
float4 place(Instance o, float3 p) {
    float4 q = float4(p, 1.0);
    return float4(dot(o.model0, q), dot(o.model1, q), dot(o.model2, q), 1.0);
}

// Where a vertex lands on screen. Every pass over the camera's view takes it,
// `precise`, so the depth prepass and the passes after it (depth EQUAL) get
// the same bits for the same vertex.
float4 clip_of(Instance o, float3 p) {
    precise float4 c = to_d3d_clip(mul(view_proj, place(o, p)));
    return c;
}

SceneOut scene_out(SceneIn i, Instance o) {
    SceneOut s;
    float4 world = place(o, i.pos);
    s.world = world.xyz;
    s.normal = float3(dot(o.normal0.xyz, i.normal), dot(o.normal1.xyz, i.normal), dot(o.normal2.xyz, i.normal));
    s.clip = clip_of(o, i.pos);
    s.albedo = o.albedo;
    s.checker = o.checker.xyz;
    s.pick = o.pick.xyz;
    s.object = (uint)o.normal0.w;
    return s;
}

TexturedOut textured_out(SceneIn i, Instance o) {
    TexturedOut t;
    t.s = scene_out(i, o);
    // surface.rs's LocalFrame: the position times the object's size (each model column's length).
    float3 size = float3(length(float3(o.model0.x, o.model1.x, o.model2.x)),
        length(float3(o.model0.y, o.model1.y, o.model2.y)), length(float3(o.model0.z, o.model1.z, o.model2.z)));
    t.local = o.pick.w > 0.5 ? float3(i.uv, 0.0) : i.pos * size;
    t.local_normal = i.normal * float3(size.y * size.z, size.x * size.z, size.x * size.y);
    t.image = o.checker;
    t.uv = o.pick.w;
    t.axis0 = normalize(float3(o.model0.x, o.model1.x, o.model2.x));
    t.axis1 = normalize(float3(o.model0.y, o.model1.y, o.model2.y));
    t.axis2 = normalize(float3(o.model0.z, o.model1.z, o.model2.z));
    return t;
}

// Each instance is an object's number (the instance stream); its row comes from object_rows.
SceneOut vs_scene(SceneIn i, uint id : OBJECT) {
    return scene_out(i, instance_of(id));
}

TexturedOut vs_textured(SceneIn i, uint id : OBJECT) {
    return textured_out(i, instance_of(id));
}

float4 vs_shadow(SceneIn i, uint id : OBJECT) : SV_Position {
    return to_d3d_clip(mul(light_vp, place(instance_of(id), i.pos)));
}

// render/sun_grid.rs: a sun zone's casters on the sun's fixed grid. light_vp
// gives texels from the grid's anchor and depth 0 to 1; each corner snaps to
// 1/256 of a texel and moves by whole texels onto the map, as the CPU's.
cbuffer SunGrid : register(b6) {
    float4 grid;       // x, y: whole texels from the anchor to the map's corner; z: texels along its side
};

float4 sun_grid_position(Instance o, float3 p) {
    float4 g = mul(light_vp, place(o, p));
    float2 s = round(g.xy * 256.0) / 256.0 - grid.xy;
    float k = 2.0 / grid.z;
    return float4(s.x * k - 1.0, 1.0 - s.y * k, g.z, 1.0);
}

float4 vs_sun_shadow(SceneIn i, uint id : OBJECT) : SV_Position {
    return sun_grid_position(instance_of(id), i.pos);
}

// A cutout caster in the shadow passes (render/raster/depth.rs's
// CutCorners): where its image lies at each corner, as textured_out has it,
// for ps_shadow_cut's alpha test at the image's full size.
struct ShadowCutOut {
    float4 pos : SV_Position;
    float3 local : LOCAL;                  // object-frame position times its size, or the UV
    float3 local_normal : LOCALNORMAL;
    nointerpolation float4 image : IMAGE;  // tile U, V, layer, group
    nointerpolation uint object : OBJECT;
    nointerpolation float2 look : LOOK;    // the pattern, and 1 if UVs place the image
};

ShadowCutOut shadow_cut_out(SceneIn i, Instance o, float4 pos) {
    ShadowCutOut s;
    float3 size = float3(length(float3(o.model0.x, o.model1.x, o.model2.x)),
        length(float3(o.model0.y, o.model1.y, o.model2.y)), length(float3(o.model0.z, o.model1.z, o.model2.z)));
    s.pos = pos;
    s.local = o.pick.w > 0.5 ? float3(i.uv, 0.0) : i.pos * size;
    s.local_normal = i.normal * float3(size.y * size.z, size.x * size.z, size.x * size.y);
    s.image = o.checker;
    s.object = (uint)o.normal0.w;
    s.look = float2(o.albedo.w, o.pick.w);
    return s;
}

ShadowCutOut vs_shadow_cut(SceneIn i, uint id : OBJECT) {
    Instance o = instance_of(id);
    return shadow_cut_out(i, o, to_d3d_clip(mul(light_vp, place(o, i.pos))));
}

ShadowCutOut vs_sun_shadow_cut(SceneIn i, uint id : OBJECT) {
    Instance o = instance_of(id);
    return shadow_cut_out(i, o, sun_grid_position(o, i.pos));
}

void ps_shadow_cut(ShadowCutOut s) {
    Material m = (Material)0;
    m.checker_tile = s.look.x;
    m.tile = s.image.xy;
    m.layer = s.image.z;
    m.group = (int)s.image.w;
    m.uv = s.look.y > 0.5;
    m.cutout = materials[s.object * 6 + 3].w;
    cut_away(m, s.local, s.local_normal, 0.0, 0.0);
}

Material material_of(SceneOut i) {
    Material m;
    m.albedo = i.albedo.xyz;
    m.checker_tile = i.albedo.w;
    m.checker_color = i.checker;
    m.object_color = i.pick;
    uint row = i.object * 6;
    float4 r2 = materials[row + 2], r3 = materials[row + 3], r4 = materials[row + 4];
    m.metallic = r2.z;
    m.roughness = r2.w;
    m.reflectance = r3.x;
    m.glow = r4.xyz;
    m.tile = float2(1.0, 1.0);
    m.layer = 0.0;
    m.group = 0;
    m.uv = false;
    m.cutout = r3.w;
    return m;
}

Texture2D<float> shadow_mask : register(t60);  // the sun's share per pixel (gpu/shadow_mask.rs)

// The sun's share at pixel `pos` from the mask, or -1 when shade looks it up itself.
float mask_at(float4 pos) {
    return mask_on > 0.5 ? shadow_mask.Load(int3(pos.xy, 0)) : -1.0;
}

Texture2D<float> screen_ao : register(t65);  // ambient occlusion per pixel (gpu/ao.rs)

// The surface with the ambient occlusion at pixel `pos` taken in (the smaller of it and its own map's).
Surf with_ao(Surf s, float4 pos) {
    s.occlusion = ao_on > 0.5 ? min(s.occlusion, screen_ao.Load(int3(pos.xy, 0))) : s.occlusion;
    return s;
}

float4 ps_lit(SceneOut i) : SV_Target {
    Material m = material_of(i);
    Surf s = with_ao(plain_surface(m, albedo_at(i.world, m), i.normal), i.clip);
    float3 c = shade(i.world, i.normal, m, s, mask_at(i.clip));
    return float4(c * pre_exposure, 1.0);
}

// A textured or mapped pixel's surface (surface.rs's textured4).
Surf textured_surface(TexturedOut t, bool inside) {
    // raster/textured.rs: the steps within each 2x2 block, before any branch.
    float3 dx = ddx_fine(t.local), dy = ddy_fine(t.local);
    float3 dwx = ddx_fine(t.s.world), dwy = ddy_fine(t.s.world);
    Material m = material_of(t.s);
    m.tile = t.image.xy;
    m.layer = t.image.z;
    m.group = (int)t.image.w;
    m.uv = t.uv > 0.5;
    float3 albedo = surface_albedo(t.s.world, t.local, t.local_normal, dx, dy, m);
    Place p;
    p.c = m.uv ? float3(t.local.xy, 0.0) : t.local;
    p.n = m.uv ? float3(0.0, 0.0, 1.0) : t.local_normal;
    p.dx = dx;
    p.dy = dy;
    p.dwx = dwx;
    p.dwy = dwy;
    p.axis0 = t.axis0;
    p.axis1 = t.axis1;
    p.axis2 = t.axis2;
    p.uv = m.uv;
    return mapped_surface(m, t.s.object, albedo, t.s.normal, p, inside);
}

float4 ps_textured(TexturedOut t) : SV_Target {
    Surf s = with_ao(textured_surface(t, false), t.s.clip);
    return float4(shade(t.s.world, t.s.normal, material_of(t.s), s, mask_at(t.s.clip)) * pre_exposure, 1.0);
}

// A cutout's alpha test (surface.rs's keeps), first thing: its steps as
// textured_surface takes them, so its alpha is read at its color's level.
void cut_textured(TexturedOut t) {
    float3 dx = ddx_fine(t.local), dy = ddy_fine(t.local);
    Material m = material_of(t.s);
    m.tile = t.image.xy;
    m.layer = t.image.z;
    m.group = (int)t.image.w;
    m.uv = t.uv > 0.5;
    cut_away(m, m.uv ? float3(t.local.xy, 0.0) : t.local, t.local_normal, dx, dy);
}

// Cutouts draw in groups of their own (instances.rs), after the rest:
// their test costs only them the card's early depth test.
float4 ps_textured_cut(TexturedOut t) : SV_Target {
    cut_textured(t);
    return ps_textured(t);
}

// The depth prepass and occlusion's early depth for a cutout (with vs_textured).
void ps_cut(TexturedOut t) {
    cut_textured(t);
}

// ---- translucent.rs: see-through objects, one draw per object and side,
// blended over the light (SRC_ALPHA, INV_SRC_ALPHA); and shadow casters with
// a lighter shadow, which write only the cells of the 3x3 pattern they cover.

cbuffer Draw : register(b4) {
    float draw_opacity;    // the object's opacity
    float draw_cells;      // shadow passes: the pattern cells it covers, 1 to 8
    float2 draw_pad;
};

static const uint PATTERN[9] = { 0, 7, 3, 6, 5, 2, 4, 1, 8 };

// An inside (a back face, drawn first) is lit as seen from inside: its normal turned round.
float4 ps_lit_see(SceneOut i, bool front : SV_IsFrontFace) : SV_Target {
    Material m = material_of(i);
    float3 n = front ? i.normal : -i.normal;
    return float4(shade(i.world, n, m, plain_surface(m, albedo_at(i.world, m), n), -1.0) * pre_exposure, draw_opacity);
}

float4 ps_textured_see(TexturedOut t, bool front : SV_IsFrontFace) : SV_Target {
    cut_textured(t);
    Surf s = textured_surface(t, !front);
    float3 n = front ? t.s.normal : -t.s.normal;
    return float4(shade(t.s.world, n, material_of(t.s), s, -1.0) * pre_exposure, draw_opacity);
}

void ps_shadow_cells(float4 pos : SV_Position) {
    uint2 p = (uint2)pos.xy % 3;
    if ((float)PATTERN[p.y * 3 + p.x] >= draw_cells) {
        discard;
    }
}

// debug.rs: view_mode 1 depth, 3 shadow, 4 objects, 5 cascades, 8 ao,
// 9 contact (2 normals, 6 roughness and 7 motion are ps_show_gbuffer's).
float4 ps_debug(SceneOut i) : SV_Target {
    int mode = (int)round(view_mode);
    float3 c = i.pick.xyz;
    if (mode == 1) {
        c = 1.0 / (1.0 + length(to_eye_of(i.world)) / DEPTH_HALF_GRAY);
    } else if (mode == 3) {
        float3 n = normalize(i.normal);
        float lit = shadows_on > 0.5 ? shadow_lit(i.world, n) : 1.0;
        lit = any(sun_color != 0.0) ? lit : 0.0; // the sun is off: no sun reaches it
        c = dot(n, sun_dir) <= 0.0 ? FACING_AWAY : float3(lit, lit, lit);
    } else if (mode == 5) {
        float3 n = normalize(i.normal);
        bool facing = dot(n, sun_dir) > 0.0 && any(sun_color != 0.0);
        float lit = facing ? (shadows_on > 0.5 ? shadow_lit(i.world, n) : 1.0) : 0.0;
        uint z;
        float t;
        c = NO_ZONE;
        if (shadows_on > 0.5 && zone_pick(dot(i.world - eye, ray_forward), z, t)) {
            c = lerp(ZONE_COLORS[z], ZONE_COLORS[min(z + 1, 3)], t);
        }
        c = c * (0.4 + 0.6 * lit);
    } else if (mode == 8 || mode == 9) {
        c = screen_ao.Load(int3(i.clip.xy, 0)); // ao, contact: the picture gpu/ao.rs drew for the view
    }
    return float4(saturate(c), 1.0);
}

// A debug view of a cutout (with vs_textured): the same colors where it is there.
float4 ps_debug_cut(TexturedOut t) : SV_Target {
    cut_textured(t);
    return ps_debug(t.s);
}

// One triangle that covers the screen, at the far plane.
float4 vs_full(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 1.0, 1.0);
}

float4 ps_sky(float4 pos : SV_Position) : SV_Target {
    float ndc_x = 2.0 * (pos.x - origin.x) / width - 1.0;
    float ndc_y = 1.0 - 2.0 * (pos.y - origin.y) / height;
    float3 dir = normalize(ray_forward + ray_right * ndc_x + ray_up * ndc_y);
    float3 c = sky_color(dir);
    if (fog_far > 0.0 && fog_lit()) {
        // The lit fog in front of the sky (sky.rs's fill_background).
        float4 f = fog_texel((ndc_x * 0.5 + 0.5) * fog_cols - 0.5, (0.5 - ndc_y * 0.5) * fog_rows - 0.5, fog_slices);
        c = fog_sky_seen(c, dir, f);
    }
    return float4(c * pre_exposure, 1.0);
}

// ---- post.rs: FXAA on the 8-bit picture, channels 0..255 ----
// Pixels are counted from the viewport's corner and kept inside it, as the
// CPU does for a picture of the viewport's size.

float3 texel(int2 p) {
    p = clamp(p, int2(0, 0), int2((int)width - 1, (int)height - 1));
    return scene_color.Load(int3(p + int2(origin), 0)).rgb * 255.0;
}

float luma(float3 c) {
    return (c.r * 0.299 + c.g * 0.587 + c.b * 0.114) / 255.0;
}

float3 bilinear(float2 at) {
    float2 f = at - 0.5;
    float2 f0 = floor(f);
    float2 t = f - f0;
    int2 p = int2(f0);
    float3 top = lerp(texel(p), texel(p + int2(1, 0)), t.x);
    float3 bottom = lerp(texel(p + int2(0, 1)), texel(p + int2(1, 1)), t.x);
    return lerp(top, bottom, t.y);
}

float4 ps_fxaa(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) - int2(origin);
    float3 centre = texel(p);
    float nw = luma(texel(p + int2(-1, -1))), ne = luma(texel(p + int2(1, -1)));
    float sw = luma(texel(p + int2(-1, 1))), se = luma(texel(p + int2(1, 1)));
    float m = luma(centre);
    float lo = min(m, min(min(nw, ne), min(sw, se)));
    float hi = max(m, max(max(nw, ne), max(sw, se)));
    if (hi - lo < max(hi * EDGE_THRESHOLD, EDGE_THRESHOLD_MIN)) {
        return float4(centre / 255.0, 1.0);
    }
    float2 dir = float2(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    float reduce = max((nw + ne + sw + se) * 0.25 * REDUCE_MUL, REDUCE_MIN);
    dir = clamp(dir * (1.0 / (min(abs(dir.x), abs(dir.y)) + reduce)), -SPAN_MAX, SPAN_MAX);
    float2 c = float2(p) + 0.5;
    float3 near = (bilinear(c + dir * (1.0 / 3.0 - 0.5)) + bilinear(c + dir * (2.0 / 3.0 - 0.5))) * 0.5;
    float3 far = near * 0.5 + (bilinear(c + dir * -0.5) + bilinear(c + dir * 0.5)) * 0.25;
    float far_luma = luma(far);
    float3 result = (far_luma < lo || far_luma > hi) ? near : far;
    return float4(clamp(floor(result + 0.5), 0.0, 255.0) / 255.0, 1.0);
}

float4 ps_copy(float4 pos : SV_Position) : SV_Target {
    return float4(scene_color.Load(int3(int2(pos.xy), 0)).rgb, 1.0);
}

// ---- tone.rs and meter.rs: the scene's light (RGBA16F, in scene_color) to
// 8-bit sRGB, and auto exposure. The Tone constants match ToneConstants in
// src/gpu/tone.rs byte for byte. `precise` keeps each multiply and add apart
// (no fused multiply-add), as the CPU does them.

cbuffer Tone : register(b3) {
    float4 tone_row0;      // the film's matrix (white balance times 2^exposure), row by row
    float4 tone_row1;
    float4 tone_row2;
    uint tone_curve;       // film::Curve: 0 neutral, 1 agx, 2 aces, 3 none
    uint auto_on;          // 1: times 2^ev, ev from exposure_state[meter_slot]
    uint meter_slot;       // this view's place in exposure_state
    uint meter_steps;      // world steps since its last frame; 0xffffffff snaps to the target
    float ev_min;          float ev_max;     float step_up;     float step_down;
    float log_target;      int meter_window; float tone_bloom;  int meter_shift;  // meter.rs's window_stops, and it less Film::pre_stops
    uint2 glow_size;       uint tone_grade;  float tone_dither;  // tone_bloom above 0: the glow (t34) of this size is mixed in; tone_grade 1: the grade's table (t35); tone_dither: Film::dither
};

Buffer<float> exposure_state : register(t25);
RWBuffer<uint> meter_bins : register(u0);
RWBuffer<float> meter_state : register(u1);

static const int METER_BINS = 128;
static const int LOG_MIN = -18;
static const int PER_STOP = 4;
static const uint LOW_CUT = 500;
static const uint HIGH_CUT = 950;

float3 aces(float3 c) {
    float3 x = max(c, 0.0);
    return min(x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14), 1.0);
}

float3 neutral(float3 c) {
    const float start = 0.8 - 0.04;
    const float desaturation = 0.15;
    c = max(c, 0.0);
    float low = min(c.r, min(c.g, c.b));
    float offset = low <= 0.08 ? low - 6.25 * low * low : 0.04;
    c -= offset;
    float peak = max(c.r, max(c.g, c.b));
    if (peak < start) {
        return c;
    }
    const float d = 1.0 - start;
    float new_peak = 1.0 - d * d / (peak + d - start);
    c *= new_peak / peak;
    float g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return lerp(c, new_peak.xxx, g);
}

// curves.rs's AgX: the same matrices, row by row, and the formulas its tables hold.
static const float3x3 SRGB_TO_2020 = float3x3(
    0.6274, 0.3293, 0.0433, 0.0691, 0.9195, 0.0113, 0.0164, 0.0880, 0.8956);
static const float3x3 REC2020_TO_SRGB = float3x3(
    1.6605, -0.5876, -0.0728, -0.1246, 1.1329, -0.0083, -0.0182, -0.1006, 1.1187);
static const float3x3 AGX_INSET = float3x3(
    0.856627153315983, 0.0951212405381588, 0.0482516061458583,
    0.137318972929847, 0.761241990602591, 0.101439036467562,
    0.11189821299995, 0.0767994186031903, 0.811302368396859);
static const float3x3 AGX_OUTSET = float3x3(
    1.1271005818144368, -0.11060664309660323, -0.016493938717834573,
    -0.1413297634984383, 1.157823702216272, -0.016493938717834257,
    -0.14132976349843826, -0.11060664309660294, 1.2519364065950405);

float3 agx(float3 c) {
    c = mul(AGX_INSET, mul(SRGB_TO_2020, max(c, 0.0)));
    float3 x = saturate((log2(max(c, 1e-10)) + 12.47393) / (4.026069 + 12.47393));
    float3 x2 = x * x, x4 = x2 * x2, x6 = x4 * x2;
    c = -17.86 * x6 * x + 78.01 * x6 - 126.7 * x4 * x + 92.06 * x4 - 28.72 * x2 * x + 4.361 * x2 - 0.1718 * x
        + 0.002857;
    c = pow(max(mul(AGX_OUTSET, c), 0.0), 2.2);
    return saturate(mul(REC2020_TO_SRGB, c));
}

// ---- bloom.rs: the glow's levels. Each pass draws one level (the viewport
// is its size at the corner of its texture) from the one above or below it,
// reading pixels by number and stopping at the source's last pixel, as the
// CPU does; the same sums in the same order.

cbuffer Bloom : register(b7) {
    int2 bloom_origin;     uint2 bloom_size;   // the source's corner in its texture, and its size
    float bloom_radius;    uint2 bloom_to;     float bloom_pad;  // up passes: the share the wider level hands on; the size made
};
Texture2D<float4> bloom_source : register(t33);
Texture2D<float4> bloom_glow : register(t34);  // the first level, for ps_tone
Texture2D<float4> bloom_level : register(t36); // up passes: the level's own light
RWTexture2D<float4> bloom_out : register(u3);  // the sky's are u5 and u6 (atmosphere.rs)

float3 bloom_texel(int x, int y) {
    int2 p = clamp(int2(x, y), int2(0, 0), int2(bloom_size) - 1);
    float3 c = bloom_source.Load(int3(p + bloom_origin, 0)).rgb;
    // bloom.rs's Source::row: NaN or infinite light glows not at all (by the
    // bits, which no compiler setting folds away).
    uint3 exponent = asuint(c) & 0x7f800000;
    return exponent == 0x7f800000 ? 0.0 : c;
}

float3 bloom_avg4(float3 a, float3 b, float3 c, float3 d) {
    precise float3 s = ((a + b) + (c + d)) * 0.25;
    return s;
}

// The 13 taps: half a [1 2 1] tent over the 2x2 averages on the new grid
// (d) plus half the box over those half a pixel off it (e). One group: 8x8
// new pixels from the 20x20 fine ones around them, each read once into
// groupshared memory (a pixel shader would read each nine times).
groupshared float3 bloom_tile[20 * 20];

[numthreads(8, 8, 1)]
void cs_bloom_down(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID, uint index : SV_GroupIndex) {
    int2 base = int2(group.xy) * 16 - 2;
    for (uint i = index; i < 400; i += 64) {
        bloom_tile[i] = bloom_texel(base.x + (int)(i % 20), base.y + (int)(i / 20));
    }
    GroupMemoryBarrierWithGroupSync();
    int2 c = int2(group.xy) * 8 + int2(local.xy);
    if (c.x >= (int)bloom_to.x || c.y >= (int)bloom_to.y) {
        return;
    }
    float3 f[6][6]; // fine pixels 2c - 2 to 2c + 3, row by row
    [unroll] for (int v = 0; v < 6; v++) {
        [unroll] for (int u = 0; u < 6; u++) {
            f[v][u] = bloom_tile[(2 * local.y + v) * 20 + 2 * local.x + u];
        }
    }
    // Each 2x2 average adds its two columns' pairs first, as bloom.rs does.
    float3 h[3];
    [unroll] for (int r = 0; r < 3; r++) {
        float3 d0 = bloom_avg4(f[2 * r][0], f[2 * r + 1][0], f[2 * r][1], f[2 * r + 1][1]);
        float3 d1 = bloom_avg4(f[2 * r][2], f[2 * r + 1][2], f[2 * r][3], f[2 * r + 1][3]);
        float3 d2 = bloom_avg4(f[2 * r][4], f[2 * r + 1][4], f[2 * r][5], f[2 * r + 1][5]);
        precise float3 hr = (d0 + d2) + d1 * 2.0;
        h[r] = hr;
    }
    float3 e00 = bloom_avg4(f[1][1], f[2][1], f[1][2], f[2][2]);
    float3 e10 = bloom_avg4(f[1][3], f[2][3], f[1][4], f[2][4]);
    float3 e01 = bloom_avg4(f[3][1], f[4][1], f[3][2], f[4][2]);
    float3 e11 = bloom_avg4(f[3][3], f[4][3], f[3][4], f[4][4]);
    precise float3 tent = ((h[0] + h[2]) + h[1] * 2.0) * (1.0 / 16.0);
    precise float3 edge = ((e00 + e10) + (e01 + e11)) * 0.125;
    precise float3 o = tent * 0.5 + edge;
    bloom_out[c] = float4(o, 1.0);
}

// bloom.rs's tap4 with UP[o]: fine pixel 2j + o reads coarse j - 2 + o to j + 1 + o.
float3 bloom_tap4(uint o, float3 a, float3 b, float3 c, float3 d) {
    float4 w = o == 0 ? float4(1.0, 5.0, 7.0, 3.0) / 16.0 : float4(3.0, 7.0, 5.0, 1.0) / 16.0;
    precise float3 s = (a * w.x + b * w.y) + (c * w.z + d * w.w);
    return s;
}

// The up passes. A group makes 8x8 fine pixels (the last pass also the ring
// around them), which read the 10x10 coarse ones from `base` (edges
// repeated), each read once into groupshared memory.
groupshared float3 bloom_coarse[10 * 10];
groupshared float3 bloom_ring[10 * 10];
groupshared float3 bloom_columns[10 * 10];

void bloom_load_coarse(uint3 group, uint index) {
    int2 base = int2(group.xy) * 4 - 3;
    for (uint i = index; i < 100; i += 64) {
        int2 at = clamp(base + int2(i % 10, i / 10), int2(0, 0), int2(bloom_size) - 1);
        bloom_coarse[i] = bloom_source.Load(int3(at, 0)).rgb;
    }
}

// Fine pixel `p`: up * radius + level * (1 - radius), the up read with the
// tent from the coarse tile (each of the four columns down first, then across).
float3 bloom_mixed(uint3 group, int2 p) {
    int2 first = (p >> 1) - 2 + (p & 1) - (int2(group.xy) * 4 - 3);
    float3 col[4];
    [unroll] for (int i = 0; i < 4; i++) {
        float3 r[4];
        [unroll] for (int k = 0; k < 4; k++) {
            r[k] = bloom_coarse[(first.y + k) * 10 + first.x + i];
        }
        col[i] = bloom_tap4((uint)p.y & 1, r[0], r[1], r[2], r[3]);
    }
    float3 up = bloom_tap4((uint)p.x & 1, col[0], col[1], col[2], col[3]);
    float3 level = bloom_level.Load(int3(p, 0)).rgb;
    precise float3 o = up * bloom_radius + level * (1.0 - bloom_radius);
    return o;
}

[numthreads(8, 8, 1)]
void cs_bloom_up(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID, uint index : SV_GroupIndex) {
    bloom_load_coarse(group, index);
    GroupMemoryBarrierWithGroupSync();
    int2 p = int2(group.xy) * 8 + int2(local.xy);
    if (p.x >= (int)bloom_to.x || p.y >= (int)bloom_to.y) {
        return;
    }
    bloom_out[p] = float4(bloom_mixed(group, p), 1.0);
}

// The first level's up pass, then bloom.rs's blur: [1 2 1] across each row
// of three, then down the three rows, in sixteenths (edges repeated). Then
// ps_tone reads it with 2x2 taps, not the tent's 4x4.
[numthreads(8, 8, 1)]
void cs_bloom_last(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID, uint index : SV_GroupIndex) {
    bloom_load_coarse(group, index);
    GroupMemoryBarrierWithGroupSync();
    int2 corner = int2(group.xy) * 8 - 1;
    int2 base = int2(group.xy) * 4 - 3;
    // Each ring row's vertical taps of every coarse column once (bloom_mixed's
    // sums in its order, without working each column out four times).
    for (uint i = index; i < 100; i += 64) {
        int y = clamp(corner.y + (int)(i / 10), 0, (int)bloom_to.y - 1);
        int first = (y >> 1) - 2 + (y & 1) - base.y;
        uint c = i % 10;
        bloom_columns[i] = bloom_tap4((uint)y & 1, bloom_coarse[first * 10 + c], bloom_coarse[(first + 1) * 10 + c],
            bloom_coarse[(first + 2) * 10 + c], bloom_coarse[(first + 3) * 10 + c]);
    }
    GroupMemoryBarrierWithGroupSync();
    for (uint j = index; j < 100; j += 64) {
        int2 p = clamp(corner + int2(j % 10, j / 10), int2(0, 0), int2(bloom_to) - 1);
        uint row = (j / 10) * 10 + (uint)((p.x >> 1) - 2 + (p.x & 1) - base.x);
        float3 up = bloom_tap4((uint)p.x & 1, bloom_columns[row], bloom_columns[row + 1], bloom_columns[row + 2],
            bloom_columns[row + 3]);
        float3 level = bloom_level.Load(int3(p, 0)).rgb;
        precise float3 o = up * bloom_radius + level * (1.0 - bloom_radius);
        bloom_ring[j] = o;
    }
    GroupMemoryBarrierWithGroupSync();
    int2 p = int2(group.xy) * 8 + int2(local.xy);
    if (p.x >= (int)bloom_to.x || p.y >= (int)bloom_to.y) {
        return;
    }
    float3 h[3];
    [unroll] for (int k = 0; k < 3; k++) {
        uint row = (local.y + k) * 10 + local.x;
        precise float3 s = (bloom_ring[row] + bloom_ring[row + 2]) + bloom_ring[row + 1] * 2.0;
        h[k] = s;
    }
    precise float3 o = ((h[0] + h[2]) + h[1] * 2.0) * (1.0 / 16.0);
    bloom_out[p] = float4(o, 1.0);
}

// The blurred first level `t` (size `size`) read at fine pixel `p`: per
// axis a quarter and three quarters of the two nearest (the tent's 1 5 7 3
// sixteenths once blurred), each of the two columns down first, then across.
float3 bloom_read(Texture2D<float4> t, int2 size, int2 p) {
    int2 a = clamp((p >> 1) - 1 + (p & 1), int2(0, 0), size - 1);
    int2 b = clamp((p >> 1) + (p & 1), int2(0, 0), size - 1);
    float2 near = (p & 1) != 0 ? 0.75 : 0.25;
    float2 far = 1.0 - near;
    precise float3 left = t.Load(int3(a.x, a.y, 0)).rgb * near.y + t.Load(int3(a.x, b.y, 0)).rgb * far.y;
    precise float3 right = t.Load(int3(b.x, a.y, 0)).rgb * near.y + t.Load(int3(b.x, b.y, 0)).rgb * far.y;
    precise float3 o = left * near.x + right * far.x;
    return o;
}

// ---- grade.rs: the colour grade's table, read as Lut::read does: the same
// bits for the axis (shape: exponent and mantissa of light + 2^-12), the
// same eight nodes and lerps in the same order.

Buffer<float4> grade_nodes : register(t35);
static const int GRADE_SIZE = 33;
static const float GRADE_LO = -12.0;
static const float GRADE_HI = 4.0;
static const float GRADE_TOE = 1.0 / 4096.0;

float grade_shape(float v) {
    precise float s = (float)asuint(max(v, 0.0) + GRADE_TOE) * (1.0 / 8388608.0) - 127.0;
    return s;
}

float grade_unshape(float s) {
    precise float x = asfloat((uint)((s + 127.0) * 8388608.0)) - GRADE_TOE;
    return x;
}

float3 grade_node(int3 i) {
    return grade_nodes.Load((i.z * GRADE_SIZE + i.y) * GRADE_SIZE + i.x).rgb;
}

float3 grade_lerp(float3 a, float3 b, float t) {
    precise float3 s = a + (b - a) * t;
    return s;
}

float3 grade_read(float3 c) {
    // Past the top: read scaled down to it, scaled back up after.
    float m = max(max(c.r, c.g), c.b);
    float top = grade_unshape(GRADE_HI);
    precise float k = m > top ? m / top : 1.0;
    precise float3 v = k > 1.0 ? c / k : c;
    precise float3 u = clamp((float3(grade_shape(v.r), grade_shape(v.g), grade_shape(v.b)) - GRADE_LO) * 2.0,
                             0.0, (float)(GRADE_SIZE - 1));
    int3 i = min((int3)u, GRADE_SIZE - 2);
    precise float3 f = u - (float3)i;
    float3 c00 = grade_lerp(grade_node(i), grade_node(i + int3(1, 0, 0)), f.x);
    float3 c10 = grade_lerp(grade_node(i + int3(0, 1, 0)), grade_node(i + int3(1, 1, 0)), f.x);
    float3 c01 = grade_lerp(grade_node(i + int3(0, 0, 1)), grade_node(i + int3(1, 0, 1)), f.x);
    float3 c11 = grade_lerp(grade_node(i + int3(0, 1, 1)), grade_node(i + int3(1, 1, 1)), f.x);
    float3 s = grade_lerp(grade_lerp(c00, c10, f.y), grade_lerp(c01, c11, f.y), f.z);
    precise float3 o = max(s, 0.0) * k;
    return o;
}

// tone.rs's ign and triangle.
float tone_ign(int x, int y) {
    precise float f = 0.06711056 * (float)x + 0.00583715 * (float)y;
    f = f - floor(f);
    precise float g = 52.9829189 * f;
    return g - floor(g);
}

float tone_triangle(float u) {
    return u < 0.5 ? sqrt(2.0 * u) - 1.0 : 1.0 - sqrt(2.0 - 2.0 * u);
}

// ---- lens.rs: where a pixel reads its light, its vignette and its grain,
// the same sums in the same order.

cbuffer Lens : register(b8) {
    float lens_vignette;   float lens_smoothness;  float lens_roundness;  uint lens_flags;  // 1 moves, 2 vignettes, 4 natural, 8 grain
    float2 lens_center;    float2 lens_tan_half;
    float lens_aberration; float lens_grain;       float lens_grain_response;  float lens_grain_size;
    float2 lens_distortion;  float2 lens_tangential;
    float lens_scale;      float lens_panini;      float lens_squeeze;    uint lens_step;
    uint2 lens_size;       float2 lens_padding;
};

float lens_smoothstep(float a, float b, float x) {
    precise float t = b > a ? saturate((x - a) / (b - a)) : (x >= a ? 1.0 : 0.0);
    precise float s = t * t * (3.0 - 2.0 * t);
    return s;
}

// lens.rs's panini_source.
float2 lens_panini_source(float2 p) {
    float d = lens_panini, s = lens_squeeze;
    float w = (float)lens_size.x, h = (float)lens_size.y;
    float x = lens_tan_half.x;
    precise float ecos = 1.0 / sqrt(1.0 + x * x);
    precise float esin = x * ecos;
    precise float edge = (d + 1.0) * esin / (d + ecos);
    precise float2 ndc = float2(p.x / w * 2.0 - 1.0, 1.0 - p.y / h * 2.0);
    precise float xp = ndc.x * edge, yp = ndc.y * edge * h / w;
    precise float k = xp * xp / ((d + 1.0) * (d + 1.0));
    precise float disc = max(k * k * d * d - (k + 1.0) * (k * d * d - 1.0), 0.0);
    precise float cosp = clamp((-k * d + sqrt(disc)) / (k + 1.0), 1e-4, 1.0);
    precise float scale = (d + 1.0) / (d + cosp);
    precise float sinp = xp / scale;
    precise float px = sinp / cosp;
    precise float py = yp / (scale * (cosp + (1.0 - cosp) * s));
    precise float2 n = float2(px / lens_tan_half.x, py / lens_tan_half.y);
    return float2((n.x + 1.0) * 0.5 * w, (1.0 - n.y) * 0.5 * h);
}

// lens.rs's sources: where red, green and blue of pixel `px` are read.
void lens_sources(int2 px, out float2 r, out float2 g, out float2 b) {
    float w = (float)lens_size.x, h = (float)lens_size.y;
    precise float2 p = float2(px) + 0.5;
    [branch] if (lens_panini > 0.0) {
        p = lens_panini_source(p);
    }
    precise float half_diag = sqrt(w * w + h * h) * 0.5;
    precise float2 c = float2((p.x - w * 0.5) / half_diag, (p.y - h * 0.5) / half_diag);
    [branch] if (any(lens_distortion != 0.0) || any(lens_tangential != 0.0) || lens_scale != 1.0) {
        float k1 = lens_distortion.x, k2 = lens_distortion.y, p1 = lens_tangential.x, p2 = lens_tangential.y;
        precise float r2 = c.x * c.x + c.y * c.y;
        precise float radial = 1.0 - (k1 * r2 + k2 * r2 * r2);
        precise float tx = 2.0 * p1 * c.x * c.y + p2 * (r2 + 2.0 * c.x * c.x);
        precise float ty = p1 * (r2 + 2.0 * c.y * c.y) + 2.0 * p2 * c.x * c.y;
        precise float s = 1.0 / lens_scale;
        c = float2((c.x * radial - tx) * s, (c.y * radial - ty) * s);
    }
    precise float kr = 1.0 + lens_aberration, kb = 1.0 - lens_aberration;
    r = float2(c.x * kr * half_diag + w * 0.5, c.y * kr * half_diag + h * 0.5);
    g = float2(c.x * 1.0 * half_diag + w * 0.5, c.y * 1.0 * half_diag + h * 0.5);
    b = float2(c.x * kb * half_diag + w * 0.5, c.y * kb * half_diag + h * 0.5);
}

// lens.rs's bilinear on one channel of the view's light.
float lens_bilinear(float2 p, int ch) {
    float w = (float)lens_size.x, h = (float)lens_size.y;
    if (!(p.x >= 0.0 && p.y >= 0.0 && p.x <= w && p.y <= h)) {
        return 0.0;
    }
    precise float2 f = p - 0.5;
    precise float2 f0 = floor(f);
    precise float2 t = f - f0;
    int2 n = int2(lens_size) - 1;
    int xa = min((int)max(f0.x, 0.0), n.x), xb = min((int)max(f0.x + 1.0, 0.0), n.x);
    int ya = min((int)max(f0.y, 0.0), n.y), yb = min((int)max(f0.y + 1.0, 0.0), n.y);
    int2 o = int2(origin);
    float aa = scene_color.Load(int3(o + int2(xa, ya), 0))[ch];
    float ba = scene_color.Load(int3(o + int2(xb, ya), 0))[ch];
    float ab = scene_color.Load(int3(o + int2(xa, yb), 0))[ch];
    float bb = scene_color.Load(int3(o + int2(xb, yb), 0))[ch];
    precise float top = aa + (ba - aa) * t.x;
    precise float bottom = ab + (bb - ab) * t.x;
    precise float v = top + (bottom - top) * t.y;
    return v;
}

// lens.rs's vignette at pixel `px`, its light read at `green`.
float lens_vignette_at(int2 px, float2 green) {
    float w = (float)lens_size.x, h = (float)lens_size.y;
    precise float v = 1.0;
    [branch] if (lens_flags & 4) {
        precise float2 ndc = float2(green.x / w * 2.0 - 1.0, 1.0 - green.y / h * 2.0);
        precise float2 t = float2(ndc.x * lens_tan_half.x, ndc.y * lens_tan_half.y);
        precise float q = 1.0 + t.x * t.x + t.y * t.y;
        v /= q * q;
    }
    [branch] if (lens_vignette > 0.0) {
        precise float2 u = float2(((float)px.x + 0.5) / w, ((float)px.y + 0.5) / h);
        precise float wide = 1.0 + (w / h - 1.0) * lens_roundness;
        precise float2 d = float2((u.x - lens_center.x) * 2.0 * wide, (u.y - lens_center.y) * 2.0);
        precise float rho = sqrt(d.x * d.x + d.y * d.y) / sqrt(wide * wide + 1.0);
        v *= 1.0 - lens_vignette * lens_smoothstep(1.0 - lens_smoothness, 1.0, rho);
    }
    return v;
}

// lens.rs's noise: lowbias32 of the cell and the world step.
float lens_noise(uint2 cell, uint step) {
    uint h = (cell.x * 0x8da6b343u) ^ (cell.y * 0xd8163841u) ^ (step * 0xcb1ab31fu);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    return (float)(h >> 8) * (1.0 / 16777216.0);
}

// lens.rs's grain on display light `c` at pixel `px`.
float3 lens_grain_at(float3 c, int2 px) {
    float size = max(lens_grain_size, 1.0);
    uint2 cell = uint2((uint)((float)px.x / size), (uint)((float)px.y / size));
    precise float n = lens_noise(cell, lens_step) * 2.0 - 1.0;
    precise float lum = clamp(c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722, 0.0, 1.0);
    precise float weight = 1.0 + (1.0 - sqrt(lum) - 1.0) * lens_grain_response;
    precise float k = n * lens_grain * weight;
    precise float3 o = c + c * k;
    return o;
}

float4 ps_tone(float4 pos : SV_Position) : SV_Target {
    int2 px = int2(pos.xy - origin);
    precise float3 c;
    float2 green = float2(px) + 0.5;
    [branch] if (lens_flags & 1) {
        float2 r, g, b;
        lens_sources(px, r, g, b);
        c = float3(lens_bilinear(r, 0), lens_bilinear(g, 1), lens_bilinear(b, 2));
        green = g;
    } else {
        c = scene_color.Load(int3(int2(pos.xy), 0)).rgb;
    }
    [branch] if (tone_bloom > 0.0) {
        // bloom.rs's step 3: the first level read at full size, mixed in
        // (with the lens, at the pixel the green light is read from).
        int2 at = (lens_flags & 1) ? min(int2(max(green, 0.0)), int2(lens_size) - 1) : px;
        float3 glow = bloom_read(bloom_glow, int2(glow_size), at);
        c = c * (1.0 - tone_bloom) + glow * tone_bloom;
    }
    [branch] if (lens_flags & 2) {
        c *= lens_vignette_at(px, green);
    }
    precise float3 m = float3(
        c.r * tone_row0.x + c.g * tone_row0.y + c.b * tone_row0.z,
        c.r * tone_row1.x + c.g * tone_row1.y + c.b * tone_row1.z,
        c.r * tone_row2.x + c.g * tone_row2.y + c.b * tone_row2.z);
    if (auto_on != 0) {
        m *= exp2(exposure_state[meter_slot]);
    }
    [branch] if (tone_grade != 0) {
        m = grade_read(m);
    }
    // Branches, not ?: (which works out every side): the curve is the same for the whole pass.
    float3 a;
    [branch] if (tone_curve == 0) {
        a = neutral(m);
    } else if (tone_curve == 1) {
        a = agx(m);
    } else if (tone_curve == 2) {
        a = aces(m);
    } else {
        a = saturate(m);
    }
    [branch] if (lens_flags & 8) {
        a = lens_grain_at(a, px);
    }
    a = saturate(a); // NaN to 0, as the CPU's table does
    float3 s = a <= 0.0031308 ? 12.92 * a : 1.055 * pow(a, 1.0 / 2.4) - 0.055;
    [branch] if (tone_dither > 0.0) {
        // tone.rs's dither4: triangle noise from the pixel's place in the view,
        // fewer levels near black and white; the target rounds to the nearest level.
        float n = tone_triangle(tone_ign(px.x, px.y));
        precise float3 level = s * 255.0;
        precise float3 amp = min(min(tone_dither, level), 255.0 - level);
        precise float3 dithered = (level + n * amp) * (1.0 / 255.0);
        s = dithered;
    }
    return float4(s, 1.0);
}

// meter.rs's bin_moved: the exponent and top two mantissa bits of the
// luminance, moved meter_shift whole stops.
uint meter_bin(float lum) {
    if (!(lum > 0.0)) {
        return 0;
    }
    int b = (int)(asuint(lum) >> 21) - (127 + LOG_MIN) * PER_STOP + meter_shift * PER_STOP;
    return (uint)clamp(b, 0, METER_BINS - 1);
}

groupshared uint group_bins[METER_BINS];

// Counts the view's pixels per bin (whole numbers: the same in any order).
[numthreads(16, 16, 1)]
void cs_meter(uint3 id : SV_DispatchThreadID, uint index : SV_GroupIndex) {
    if (index < (uint)METER_BINS) {
        group_bins[index] = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    if (id.x < (uint)width && id.y < (uint)height) {
        float3 c = scene_color.Load(int3(int2(id.xy) + int2(origin), 0)).rgb;
        precise float lum = c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722;
        InterlockedAdd(group_bins[meter_bin(lum)], 1);
    }
    GroupMemoryBarrierWithGroupSync();
    if (index < (uint)METER_BINS && group_bins[index] != 0) {
        InterlockedAdd(meter_bins[index], group_bins[index]);
    }
}

// floor(total * permille / 1000) without going past 32 bits.
uint share(uint total, uint permille) {
    return total / 1000 * permille + total % 1000 * permille / 1000;
}

// meter.rs's target_ev and adapt, on one thread: the view's ev for this frame.
[numthreads(1, 1, 1)]
void cs_adapt() {
    uint total = 0;
    for (int i = 0; i < METER_BINS; i++) {
        total += meter_bins[i];
    }
    uint lo = share(total, LOW_CUT), hi = share(total, HIGH_CUT);
    uint start = 0, sum = 0, used = 0;
    for (int j = 0; j < METER_BINS; j++) {
        uint end = start + meter_bins[j];
        uint n = min(end, hi) > max(start, lo) ? min(end, hi) - max(start, lo) : 0;
        sum += n * (2 * (uint)j + 1);
        used += n;
        start = end;
    }
    precise float target = 0.0;
    if (used > 0) {
        precise float eighths = (float)(sum / used) + (float)(sum % used) / (float)used;
        precise float metered = (float)LOG_MIN + eighths / (float)(2 * PER_STOP);
        target = (log_target - metered) + (float)meter_window; // binned meter_window stops up
    }
    target = clamp(target, ev_min, ev_max);
    precise float ev = target;
    if (meter_steps != 0xffffffff) {
        ev = meter_state[meter_slot];
        for (uint s = 0; s < meter_steps; s++) {
            float k = target > ev ? step_up : step_down;
            ev += (target - ev) * k;
        }
    }
    meter_state[meter_slot] = clamp(ev, ev_min, ev_max);
}

// ---- overlay.rs: box lines and labels, already in clip space ----

struct OverlayVertex {
    float4 pos : SV_Position;
    float3 color : COLOR;
};

OverlayVertex vs_overlay(float4 pos : POSITION, float3 color : COLOR) {
    OverlayVertex o;
    o.pos = pos;
    o.color = color;
    return o;
}

float4 ps_overlay(OverlayVertex i) : SV_Target {
    return float4(i.color, 1.0);
}

// ---- text/draw.rs: glyph quads blended in the same integer math ----
// Per draw: ps_text_zero clears its quads in the coverage target, ps_text_add
// adds each glyph's atlas texels there (additive blending of whole numbers in
// a float target: exact), then ps_text blends over a copy of the picture.

Texture2D<uint> text_atlas : register(t18);
Texture2D<float> text_coverage : register(t19);
Texture2D<float4> text_under : register(t20);

struct TextVertex {
    float4 pos : SV_Position;
    nointerpolation int2 to_atlas : ATLAS; // atlas texel = pixel + to_atlas
    nointerpolation uint color : COLOR;    // 0xAARRGGBB: opacity, then the color
};

TextVertex vs_text(float2 pos : POSITION, int2 to_atlas : ATLAS, uint color : COLOR) {
    TextVertex o;
    o.pos = float4(pos, 0.0, 1.0);
    o.to_atlas = to_atlas;
    o.color = color;
    return o;
}

float ps_text_zero(TextVertex i) : SV_Target {
    return 0.0;
}

float ps_text_add(TextVertex i) : SV_Target {
    return (float)text_atlas.Load(int3(int2(i.pos.xy) + i.to_atlas, 0));
}

float4 ps_text(TextVertex i) : SV_Target {
    int2 p = int2(i.pos.xy);
    uint sum = min(255u, (uint)text_coverage.Load(int3(p, 0)));
    uint k = (sum * (i.color >> 24) + 127u) / 255u;
    uint3 c = uint3((i.color >> 16) & 255u, (i.color >> 8) & 255u, i.color & 255u);
    uint3 d = (uint3)round(text_under.Load(int3(p, 0)).rgb * 255.0);
    uint3 o = (c * k + d * (255u - k) + 127u) / 255u;
    return float4(float3(o) / 255.0, 1.0);
}

// ---- gpu/ui.rs: UI rectangles, already in clip space, blended by alpha (ui/draw.rs) ----

struct UiVertex {
    float4 pos : SV_Position;
    float4 color : COLOR;
};

UiVertex vs_ui(float4 pos : POSITION, float4 color : COLOR) {
    UiVertex o;
    o.pos = pos;
    o.color = color;
    return o;
}

float4 ps_ui(UiVertex i) : SV_Target {
    return i.color;
}

// ---- ui/shape.rs: rounded boxes, rings, shadows, gradients, images, group restores ----
// The same whole-number maths as src/ui/shape.rs, line for line, so the card
// gives the CPU's pixels to the bit; blended like the rectangles above.
// Each shape is 11 uint4 rows (gpu/ui_shapes.rs): a box, b box, kind/sigma/
// sides/paint, border widths, color/direction/count, stops or image place,
// map bases/opacity/clip.

Buffer<uint4> shape_rows : register(t28);
Buffer<uint> shape_tables : register(t29); // the normal integral (2049), then the curve (1025)
Buffer<int> shape_maps : register(t30);    // image texel per column and per row (1/256 texel)
Texture2D<uint4> shape_atlas : register(t31);
Texture2D<float4> shape_saved : register(t32);

struct ShapeVertex {
    float4 pos : SV_Position;
    nointerpolation uint index : INDEX;
};

ShapeVertex vs_ui_shape(float2 pos : POSITION, uint index : INDEX) {
    ShapeVertex o;
    o.pos = float4(pos, 0.0, 1.0);
    o.index = index;
    return o;
}

int shape_isqrt(uint n) {
    uint r = (uint)sqrt((float)n);
    [loop] while (r > 0 && r * r > n) { r--; }
    [loop] while ((r + 1) * (r + 1) <= n) { r++; }
    return (int)r;
}

int shape_distance(int4 b, int4 radii, int px, int py) {
    int qx = abs(2 * px - (b.x + b.z)) - (b.z - b.x);
    int qy = abs(2 * py - (b.y + b.w)) - (b.w - b.y);
    bool right = 2 * px >= b.x + b.z;
    bool down = 2 * py >= b.y + b.w;
    int r = 2 * (down ? (right ? radii.z : radii.w) : (right ? radii.y : radii.x));
    int ax = qx + r;
    int ay = qy + r;
    uint ox = (uint)clamp(ax, 0, r + 64);
    uint oy = (uint)clamp(ay, 0, r + 64);
    return shape_isqrt(ox * ox + oy * oy) + min(max(ax, ay), 0) - r;
}

int shape_cover(int4 b, int4 radii, int2 p) {
    return clamp(16 - shape_distance(b, radii, p.x * 16 + 8, p.y * 16 + 8), 0, 32) * 128;
}

// ui::shape::segment_cover: a line from b.xy to b.zw, half as wide as w (sub-pixels).
int shape_segment(int4 b16, int w, int2 p) {
    int4 b = b16 >> 1;
    int px = p.x * 8 + 4;
    int py = p.y * 8 + 4;
    int dx = b.z - b.x;
    int dy = b.w - b.y;
    int vx = px - b.x;
    int vy = py - b.y;
    int len2 = dx * dx + dy * dy;
    int along = vx * dx + vy * dy;
    int d;
    if (along <= 0 || len2 == 0) {
        d = shape_isqrt(4u * (uint)(vx * vx + vy * vy));
    } else if (along >= len2) {
        int wx = px - b.z;
        int wy = py - b.w;
        d = shape_isqrt(4u * (uint)(wx * wx + wy * wy));
    } else {
        d = 2 * abs(vx * dy - vy * dx) / max(shape_isqrt((uint)len2), 1);
    }
    return clamp(16 - 2 * (d - w), 0, 32) * 128;
}

int shape_phi(int v, int s) {
    v = clamp(v, -4 * s, 4 * s);
    return (int)shape_tables[clamp(1024 + v * 256 / s, 0, 2048)];
}

int shape_curve(int r, int hw, int hh, int row) {
    int d = max(min(hh - r - abs(row), 0), -r);
    return hw - r + shape_isqrt((uint)(r * r - d * d));
}

int shape_blurred(int4 b, int4 radii, int sigma, int2 p) {
    int s = 2 * max(sigma, 1);
    int px = 2 * (p.x * 16 + 8) - (b.x + b.z);
    int py = 2 * (p.y * 16 + 8) - (b.y + b.w);
    int hw = b.z - b.x;
    int hh = b.w - b.y;
    int start = clamp(-3 * s, py - hh, py + hh);
    int end = clamp(3 * s, py - hh, py + hh);
    int span = end - start;
    int sum = 0;
    [loop] for (int i = 0; i < 4; i++) {
        int at = start + (2 * i + 1) * span / 8;
        int w = (int)shape_tables[2049 + min(abs(at) * 256 / s, 1024)] * span / (4 * s);
        int row = py - at;
        int left = row < 0 ? 2 * radii.x : 2 * radii.w;
        int right = row < 0 ? 2 * radii.y : 2 * radii.z;
        int across = shape_phi(px + shape_curve(left, hw, hh, row), s) - shape_phi(px - shape_curve(right, hw, hh, row), s);
        sum += (across >> 4) * w;
    }
    return clamp(sum >> 16, 0, 4096);
}

uint shape_side(int4 b, int4 widths, int px, int py) {
    int d[4] = { clamp(py - b.y, 0, 65535), clamp(b.z - px, 0, 65535), clamp(b.w - py, 0, 65535), clamp(px - b.x, 0, 65535) };
    int w[4] = { widths.x, widths.y, widths.z, widths.w };
    uint best = 4;
    [unroll] for (uint i = 0; i < 4; i++) {
        if (w[i] > 0) {
            if (best == 4) {
                best = i;
            } else if (d[i] * w[best] < d[best] * w[i]) {
                best = i;
            }
        }
    }
    return best;
}

int4 shape_color(uint c) {
    return int4(c & 255u, (c >> 8) & 255u, (c >> 16) & 255u, c >> 24);
}

int4 shape_gradient(int4 b, uint base, int2 p) {
    uint4 head = shape_rows[base + 6];
    int2 dir = asint(head.yz);
    int n = (int)head.w;
    int dx = (2 * (p.x * 16 + 8) - (b.x + b.z)) >> 4;
    int dy = (2 * (p.y * 16 + 8) - (b.y + b.w)) >> 4;
    int w = (b.z - b.x) >> 3;
    int h = (b.w - b.y) >> 3;
    int len = abs(w * dir.x) + abs(h * dir.y);
    int q = clamp(dx * dir.x + dy * dir.y + len / 2, 0, max(len, 0));
    [loop] while (len >= (1 << 23)) { len >>= 1; q >>= 1; }
    int t = 0;
    if (len > 0) {
        t = (((q << 8) / len) << 8) + ((((q << 8) % len) << 8) / len);
    }
    int pos[8];
    int4 col[8];
    [unroll] for (int k = 0; k < 8; k++) {
        uint4 r = shape_rows[base + 7 + k / 2];
        pos[k] = asint((k % 2 == 0) ? r.x : r.z);
        col[k] = shape_color((k % 2 == 0) ? r.y : r.w);
    }
    int lo = 0;
    int hi = 0;
    int f = 0;
    if (t >= pos[n - 1]) {
        lo = n - 1;
        hi = n - 1;
    } else if (t > pos[0]) {
        int i = n - 2;
        [loop] for (int j = n - 2; j >= 0; j--) {
            if (t < pos[j + 1]) { i = j; }
        }
        lo = i;
        hi = i + 1;
        int width = pos[i + 1] - pos[i];
        f = width > 0 ? (t - pos[i]) * 256 / max(width, 1) : 256;
    }
    int4 a = col[lo];
    int4 c = col[hi];
    int4 pa = int4(a.rgb * a.a, a.a);
    int4 pc = int4(c.rgb * c.a, c.a);
    int4 m = pa * 256 + (pc - pa) * f;
    int3 rgb = m.a > 0 ? min((m.rgb + m.a / 2) / max(m.a, 1), 255) : int3(0, 0, 0);
    return int4(rgb, (m.a + 128) >> 8);
}

int4 shape_texel(uint4 at, int x, int y) {
    return (int4)shape_atlas.Load(int3((int)at.x + x, (int)at.y + y, 0));
}

int4 shape_image(uint base, int2 p) {
    uint4 at = shape_rows[base + 7];
    uint4 maps = shape_rows[base + 8];
    int4 tint = shape_color(shape_rows[base + 6].x);
    int u = shape_maps[asint(maps.x) + p.x] - 128;
    int v = shape_maps[asint(maps.y) + p.y] - 128;
    int w = (int)at.z;
    int h = (int)at.w;
    int fx = u & 255;
    int fy = v & 255;
    int i0 = clamp(u >> 8, 0, w - 1);
    int j0 = clamp(v >> 8, 0, h - 1);
    int i1 = clamp((u >> 8) + 1, 0, w - 1);
    int j1 = clamp((v >> 8) + 1, 0, h - 1);
    int4 top = shape_texel(at, i0, j0) * (256 - fx) + shape_texel(at, i1, j0) * fx;
    int4 bottom = shape_texel(at, i0, j1) * (256 - fx) + shape_texel(at, i1, j1) * fx;
    int4 o = (top * (256 - fy) + bottom * fy + 32768) >> 16;
    int a = (o.a * tint.a + 127) / 255;
    int3 rgb = o.a > 0 ? min((o.rgb * 255 + o.a / 2) / max(o.a, 1), 255) * tint.rgb / 255 : int3(0, 0, 0);
    return int4(rgb, a);
}

float4 ps_ui_shape(ShapeVertex i) : SV_Target {
    int2 p = int2(i.pos.xy);
    uint base = i.index * 11;
    int4 a = asint(shape_rows[base]);
    int4 ar = asint(shape_rows[base + 1]);
    int4 b = asint(shape_rows[base + 2]);
    int4 br = asint(shape_rows[base + 3]);
    uint4 info = shape_rows[base + 4]; // kind, sigma, sides, paint
    int cov = 0;
    if (info.x == 0) {
        cov = shape_cover(a, ar, p);
    } else if (info.x == 1) {
        cov = max(shape_cover(a, ar, p) - shape_cover(b, br, p), 0);
        if (info.z != 15 && ((info.z >> shape_side(a, asint(shape_rows[base + 5]), p.x * 16 + 8, p.y * 16 + 8)) & 1) == 0) {
            cov = 0;
        }
    } else if (info.x == 2) {
        cov = (shape_blurred(a, ar, (int)info.y, p) * (4096 - shape_cover(b, br, p)) + 2048) >> 12;
    } else if (info.x == 3) {
        cov = (shape_cover(b, br, p) * (4096 - shape_blurred(a, ar, (int)info.y, p)) + 2048) >> 12;
    } else if (info.x == 5) {
        cov = shape_segment(a, ar.x, p);
    } else {
        uint4 g = shape_rows[base + 8];
        int c = g.w != 0 ? shape_cover(a, ar, p) : 4096;
        int m = ((int)g.z * c + 2048) >> 12;
        return float4(shape_saved.Load(int3(p, 0)).rgb, (float)(255 - m) / 255.0);
    }
    int4 c;
    if (info.w == 0) {
        c = shape_color(shape_rows[base + 6].x);
    } else if (info.w == 1) {
        c = shape_gradient(a, base, p);
    } else {
        c = shape_image(base, p);
    }
    return float4(float3(c.rgb) / 255.0, (float)((c.a * cov + 2048) >> 12) / 255.0);
}

// ---- gpu/particles.rs: particles, one sprite an instance (render/particles.rs) ----
// The CPU worked out each sprite (place in the view's pixels, depth, light,
// opacity); the card draws its shape: the round dot, the soft fade against
// the opaque depth (read here, so no depth test), blended ONE / INV_SRC_ALPHA.

cbuffer ParticleLens : register(b6) {
    float lens_ortho; float lens_m22; float lens_m23; float lens_pad;
};
Texture2D<float> scene_depth : register(t26);

struct SpriteIn {
    float2 corner : CORNER;  // per vertex: -1 or 1 across and along
    float4 place : PLACE;    // centre x, y in the view's pixels, depth, metres along the view
    float4 axes : AXES;      // half its shape across (xy) and along (zw), in pixels
    float4 color : COLOR;    // premultiplied light; a: how much of what is behind it hides
    float4 soft : SOFT;      // x: 1 / particle-soft
};

struct SpriteOut {
    float4 pos : SV_Position;
    float2 st : ST;
    nointerpolation float4 color : COLOR;
    nointerpolation float2 far_soft : FARSOFT;
};

SpriteOut vs_particle(SpriteIn i) {
    float2 p = i.place.xy + i.corner.x * i.axes.xy + i.corner.y * i.axes.zw;
    SpriteOut o;
    o.pos = float4(p.x / width * 2.0 - 1.0, 1.0 - p.y / height * 2.0, i.place.z, 1.0);
    o.st = i.corner;
    o.color = i.color;
    o.far_soft = float2(i.place.w, i.soft.x);
    return o;
}

// render::particles::Lens::distance.
float lens_distance(float d) {
    float ndc = d * 2.0 - 1.0;
    return lens_ortho > 0.5 ? (lens_m23 - ndc) / lens_m22 : lens_m23 / (ndc + lens_m22);
}

float4 ps_particle(SpriteOut i) : SV_Target {
    float r2 = i.st.x * i.st.x + i.st.y * i.st.y;
    if (r2 >= 1.0) discard;
    float dot_ = (1.0 - r2) * (1.0 - r2);
    float d = scene_depth.Load(int3(i.pos.xy, 0));
    float fade = d >= 1.0 ? 1.0 : saturate((lens_distance(d) - i.far_soft.x) * i.far_soft.y);
    return i.color * (dot_ * fade);
}

// ---- gpu/shadow_mask.rs: the depth prepass and the sun's shadow as a picture ----
// With the prepass on, the opaque objects first write only depth (vs_depth,
// no pixel shader), then the sun's share of each visible pixel goes into the
// R8 mask (ps_shadow_mask, depth EQUAL: once a pixel), and the lit pass reads
// it (mask_at). A later pass (ray traced shadows) may write the same picture.

float4 vs_depth(SceneIn i, uint id : OBJECT) : SV_Position {
    return clip_of(instance_of(id), i.pos);
}

float ps_shadow_mask(SceneOut i) : SV_Target {
    return shadows_on > 0.5 ? shadow_lit(i.world, normalize(i.normal)) : 1.0;
}

// ---- gpu/gbuffer.rs and render/gbuffer.rs: each pixel's normal, roughness and motion ----
// When a view or a later pass wants them, the lit pass also writes the
// surface's normal (octahedral, 10 + 10 bits), its roughness (10 bits) and a
// flag (2 bits: 0 nothing drawn, 3 a surface) into R10G10B10A2, and where it
// was on screen the frame before, in pixels, minus where it is (RG16F).

cbuffer Motion : register(b7) {
    row_major float4x4 prev_view_proj;  // this pane's camera the frame before
};
Texture2D<float4> gbuffer_normal : register(t61);
Texture2D<float2> gbuffer_motion : register(t62);

// gbuffer.rs's MOTION_SPAN: the pixels the motion view's colors span, end to end.
static const float MOTION_SPAN = 8.0;
static const float MOTION_STILL = 128.0 / 255.0;

// A unit normal folded onto the octahedron, -1 to 1 (gbuffer.rs's oct_encode).
float2 oct_encode(float3 n) {
    float3 a = abs(n);
    float2 p = n.xy * (1.0 / (a.x + a.y + a.z));
    if (n.z < 0.0) {
        float2 s = float2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0);
        p = (1.0 - abs(p.yx)) * s;
    }
    return p;
}

float3 oct_decode(float2 p) {
    float3 n = float3(p.x, p.y, 1.0 - abs(p.x) - abs(p.y));
    float t = max(-n.z, 0.0);
    n.x += n.x >= 0.0 ? -t : t;
    n.y += n.y >= 0.0 ? -t : t;
    return normalize(n);
}

// The object's placement the frame before (an instance stream of its own) and
// each vertex's position the frame before (a posed mesh's old vertices, else its own).
struct Before {
    float4 model0 : BEFORE0;
    float4 model1 : BEFORE1;
    float4 model2 : BEFORE2;
};

float4 before_clip(Before b, float3 p) {
    float4 q = float4(p, 1.0);
    return mul(prev_view_proj, float4(dot(b.model0, q), dot(b.model1, q), dot(b.model2, q), 1.0));
}

struct SceneMotionOut {
    SceneOut s;
    float4 before : BEFORECLIP;
};

struct TexturedMotionOut {
    TexturedOut t;
    float4 before : BEFORECLIP;
};

SceneMotionOut vs_scene_motion(SceneIn i, uint id : OBJECT, Before b, float3 before_pos : BEFOREPOS) {
    SceneMotionOut m;
    m.s = scene_out(i, instance_of(id));
    m.before = before_clip(b, before_pos);
    return m;
}

TexturedMotionOut vs_textured_motion(SceneIn i, uint id : OBJECT, Before b, float3 before_pos : BEFOREPOS) {
    TexturedMotionOut m;
    m.t = textured_out(i, instance_of(id));
    m.before = before_clip(b, before_pos);
    return m;
}

struct Outputs {
    float4 light : SV_Target0;
    float4 normal : SV_Target1;
    float2 motion : SV_Target2;
};

// The pixel at `pos` lit `light`, its surface `s`; `before` its clip position the frame before.
Outputs outputs_of(float3 light, Surf s, float4 pos, float4 before) {
    Outputs o;
    o.light = float4(light * pre_exposure, 1.0);
    float r = min(max(s.roughness, MIN_ROUGHNESS), 1.0);
    o.normal = float4(oct_encode(s.n) * 0.5 + 0.5, r, 1.0);
    float2 ndc = before.xy / before.w;
    float2 was = float2((ndc.x + 1.0) * 0.5 * width, (1.0 - ndc.y) * 0.5 * height) + origin;
    o.motion = was - pos.xy;
    return o;
}

Outputs ps_lit_gbuffer(SceneMotionOut i) {
    Material m = material_of(i.s);
    Surf s = with_ao(plain_surface(m, albedo_at(i.s.world, m), i.s.normal), i.s.clip);
    return outputs_of(shade(i.s.world, i.s.normal, m, s, mask_at(i.s.clip)), s, i.s.clip, i.before);
}

Outputs ps_textured_gbuffer(TexturedMotionOut i) {
    cut_textured(i.t);
    Surf s = with_ao(textured_surface(i.t, false), i.t.s.clip);
    float3 light = shade(i.t.s.world, i.t.s.normal, material_of(i.t.s), s, mask_at(i.t.s.clip));
    return outputs_of(light, s, i.t.s.clip, i.before);
}

// The normals (view_mode 2), roughness (6) and motion (7) views: the stored
// numbers as colors (gbuffer.rs's color), black where nothing was drawn.
float4 ps_show_gbuffer(float4 pos : SV_Position) : SV_Target {
    int3 at = int3(pos.xy, 0);
    float4 g = gbuffer_normal.Load(at);
    if (g.w == 0.0) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }
    int mode = (int)round(view_mode);
    float3 c;
    if (mode == 2) {
        c = oct_decode(g.xy * 2.0 - 1.0) * 0.5 + 0.5;
    } else if (mode == 6) {
        c = g.zzz;
    } else {
        float2 m = gbuffer_motion.Load(at);
        c = float3(MOTION_STILL + m.x / MOTION_SPAN, MOTION_STILL + m.y / MOTION_SPAN, MOTION_STILL);
    }
    return float4(saturate(c), 1.0);
}

// ---- gpu/objects.rs: changed object rows written into place ----
// Each pair is twelve uint4s: the object's number (x), then its row's eleven float4s.

Buffer<uint4> object_patches : register(t97);
RWBuffer<float4> object_rows_out : register(u4);

cbuffer Patches : register(b12) {
    uint patch_count;
    uint3 patch_pad;
};

[numthreads(64, 1, 1)]
void cs_scatter(uint3 id : SV_DispatchThreadID) {
    if (id.x >= patch_count) {
        return;
    }
    uint from = id.x * 12;
    uint to = object_patches[from].x * 11;
    for (uint k = 0; k < 11; k++) {
        object_rows_out[to + k] = asfloat(object_patches[from + 1 + k]);
    }
}

// ---- gpu/spin.rs: spinning objects' placements from the time ----
// constants.rs's placement: turn = rotation + spin * time, rotation_y *
// rotation_x * rotation_z multiplied out, model = turn * scale, normals =
// turn / scale; the angle first brought into one turn (2 pi in two parts).

Buffer<float4> spin_list : register(t98);   // per spinner: number, rotation, spin, scale, position

cbuffer Spin : register(b13) {
    float spin_count;
    float spin_time;
    float2 spin_pad;
};

[numthreads(64, 1, 1)]
void cs_spin(uint3 id : SV_DispatchThreadID) {
    if (id.x >= (uint)spin_count) {
        return;
    }
    uint e = id.x * 5;
    float object = spin_list[e].x;
    uint to = (uint)object * 11;
    float3 s = spin_list[e + 3].xyz;
    float3 p = spin_list[e + 4].xyz;
    precise float3 r = spin_list[e + 1].xyz + spin_list[e + 2].xyz * spin_time;
    precise float3 k = round(r * 0.159154943);
    precise float3 a = (r - k * 6.28318548) + k * 1.74845553e-7;
    float3 sn, cs;
    sincos(a, sn, cs);
    precise float3 t0 = float3(cs.y * cs.z + sn.y * sn.x * sn.z, -cs.y * sn.z + sn.y * sn.x * cs.z, sn.y * cs.x);
    precise float3 t1 = float3(cs.x * sn.z, cs.x * cs.z, -sn.x);
    precise float3 t2 = float3(-sn.y * cs.z + cs.y * sn.x * sn.z, sn.y * sn.z + cs.y * sn.x * cs.z, cs.y * cs.x);
    object_rows_out[to] = float4(t0 * s, p.x);
    object_rows_out[to + 1] = float4(t1 * s, p.y);
    object_rows_out[to + 2] = float4(t2 * s, p.z);
    object_rows_out[to + 3] = float4(t0 / s, object);
    object_rows_out[to + 4] = float4(t1 / s, 0.0);
    object_rows_out[to + 5] = float4(t2 / s, 0.0);
}

// ---- gpu/culling.rs: culling on the card ----
// The CPU's tests (cull.rs's Frustum, render/casters.rs's Zones::casts) on
// every object's sphere (its row's last two float4s), in the CPU's group
// order (`cull_sorted`): pass 0 is the scene, 1 to 4 the sun's zones. Each
// pass's survivors are packed in that order by a prefix sum (cs_cull_mark,
// cs_cull_blocks, cs_cull_write) and each group's draw arguments follow
// (cs_cull_args), so the draws are DrawIndexedInstancedIndirect.
// Pass 5 is occlusion's (gpu/occlusion.rs). With occlusion on, the mark runs
// twice: before the sun's zones (mode bit 2: the zones, and in pass 5 the
// early list, the scene's objects the pane showed last time, pass 0 empty)
// and after the early list's depth and its pyramid (mode bit 3: pass 0 what
// the pyramid doesn't hide, pass 5 what it hides, no zones). A probe runs the
// second kind alone after the frame's depth. Bits 16-23 of cull_bits: shown
// at the last such run, per pane.

#define CULL_PASSES 6
#define CULL_GROUP 256
#define ROW_FLOAT4S 11

cbuffer Cull : register(b11) {
    float4 cull_planes[6];     // the camera's view volume
    float4 sun_rows[3];        // world to the sun's view, rows x, y, z
    float4 sun_toward;         // xyz: towards the sun
    float4 zone_box[4];        // map center x, y, half size, smallest caster
    float4 zone_depth[4];      // grid bottom, top, depth; w: 1 if drawn this frame
    float4 zone_slice[24];     // six planes per zone (casters.rs's Slice)
    float4 zone_reach[4];      // the slice's lowest corner, pad; z: 1 for a slice that keeps all
    uint cull_count;           // objects in cull_sorted
    uint cull_blocks;          // CULL_GROUP-sized blocks over them
    uint cull_groups;          // groups in cull_groups_table
    uint cull_mode;            // bit 0: culling on, bit 1: a lit view; bits 16-31 hidden layers
    uint cull_zones;           // zones planned (0 without sun shadows)
    uint3 cull_pad;
    row_major float4x4 occl_view_proj;  // occlusion: the pane's view-projection
    float4 occl_area;          // the pane's left, top, width, height in pixels
    uint4 occl_size;           // the pyramid's level 0 width, height, its levels, the pane
};

Buffer<uint> cull_sorted : register(t99);
Buffer<uint4> cull_groups_table : register(t100);   // start, end, index count, 0
// Compute shaders get eight unordered views on feature level 11.0: these share u0-u4.
RWBuffer<uint> cull_prefix : register(u0);          // per pass and object: survivors before it in its block
RWBuffer<uint> cull_block_sums : register(u1);      // per pass and block, then the pass's total
RWBuffer<uint> cull_lists : register(u2);           // per pass: the survivors' numbers, packed
RWBuffer<uint> cull_args : register(u3);            // per pass and group: five whole numbers
RWBuffer<uint> cull_bits : register(u4);            // per object: which passes keep it
// Occlusion only (gpu/occlusion.rs): the depth pyramid, level by level, row
// by row; t25 as the tone map's exposure, never bound with it.
Buffer<float> occl_pyramid : register(t25);

// The pyramid's level `level`: where it starts and its size. Level 0 is half
// the targets' size rounded up, each level half the one below rounded up.
uint occl_at(uint level, out uint2 size) {
    uint at = 0;
    size = occl_size.xy;
    for (uint k = 0; k < level; k++) {
        at += size.x * size.y;
        size = (size + 1) / 2;
    }
    return at;
}

// True unless the box round the sphere (c, r) is wholly behind the pyramid's
// depths over the pixels it covers: its nearest corner farther than the
// farthest depth there. Texel j of level L covers pixels [j, j + 1) << (L + 1),
// so up to 2 x 2 texels of the level where the box spans at most two cover it.
bool occl_shows(float3 c, float r) {
    float2 lo = float2(1e30, 1e30), hi = float2(-1e30, -1e30);
    float nearest = 1.0;
    [unroll] for (uint i = 0; i < 8; i++) {
        float3 p = c + r * float3((i & 1) ? 1.0 : -1.0, (i & 2) ? 1.0 : -1.0, (i & 4) ? 1.0 : -1.0);
        float4 q = mul(occl_view_proj, float4(p, 1.0));
        if (q.w <= 1e-6) {
            return true; // reaches behind the eye
        }
        float3 n = q.xyz / q.w;
        lo = min(lo, n.xy);
        hi = max(hi, n.xy);
        nearest = min(nearest, (n.z + 1.0) * 0.5);
    }
    if (nearest <= 0.0) {
        return true;
    }
    float4 a = occl_area;
    // Pixels, y down, one spare each side.
    float x0 = max(a.x + (lo.x * 0.5 + 0.5) * a.z - 1.0, a.x);
    float x1 = min(a.x + (hi.x * 0.5 + 0.5) * a.z + 1.0, a.x + a.z - 1.0);
    float y0 = max(a.y + (0.5 - hi.y * 0.5) * a.w - 1.0, a.y);
    float y1 = min(a.y + (0.5 - lo.y * 0.5) * a.w + 1.0, a.y + a.w - 1.0);
    if (x1 < x0 || y1 < y0) {
        return true;
    }
    uint2 from = uint2(x0, y0), to = uint2(x1, y1);
    uint level = 0;
    while (level + 1 < occl_size.z
        && (((to.x >> (level + 1)) - (from.x >> (level + 1))) > 1 || ((to.y >> (level + 1)) - (from.y >> (level + 1))) > 1)) {
        level++;
    }
    uint2 size;
    uint at = occl_at(level, size);
    uint2 t0 = min(from >> (level + 1), size - 1), t1 = min(to >> (level + 1), size - 1);
    float deepest = max(max(occl_pyramid[at + t0.y * size.x + t0.x], occl_pyramid[at + t0.y * size.x + t1.x]),
        max(occl_pyramid[at + t1.y * size.x + t0.x], occl_pyramid[at + t1.y * size.x + t1.x]));
    return nearest <= deepest + 1e-6;
}

bool cull_touches(float3 c, float r) {
    precise float m = r + 1e-3 + r * 1e-3;
    for (uint i = 0; i < 6; i++) {
        precise float d = dot(cull_planes[i].xyz, c) + cull_planes[i].w;
        if (d < -m) {
            return false;
        }
    }
    return true;
}

bool zone_casts(uint z, float3 c, float r) {
    if (2.0 * r < zone_box[z].w) {
        return false;
    }
    if ((cull_mode & 1) == 0) {
        return true; // culling off still leaves out the casters too small for a zone
    }
    precise float3 q = float3(dot(sun_rows[0].xyz, c) + sun_rows[0].w, dot(sun_rows[1].xyz, c) + sun_rows[1].w,
        dot(sun_rows[2].xyz, c) + sun_rows[2].w);
    precise float reach = zone_box[z].z + r * 1.001 + 1e-3;
    precise float pad = r * 1.001 + 1e-3 + zone_depth[z].z * 1e-6;
    if (abs(q.x - zone_box[z].x) > reach || abs(q.y - zone_box[z].y) > reach || q.z < zone_depth[z].x - pad
        || q.z > zone_depth[z].y + pad) {
        return false;
    }
    if (zone_reach[z].z > 0.5) {
        return true;
    }
    precise float rr = (r + zone_reach[z].y) * (1.0 + 1e-3) + 1e-3;
    precise float3 bottom = c - sun_toward.xyz * max(dot(c, sun_toward.xyz) - zone_reach[z].x, 0.0);
    for (uint i = 0; i < 6; i++) {
        float4 p = zone_slice[z * 6 + i];
        precise float a = dot(p.xyz, c) + p.w;
        precise float b = dot(p.xyz, bottom) + p.w;
        if (max(a, b) < -rr) {
            return false;
        }
    }
    return true;
}

groupshared uint cull_scan[CULL_PASSES][CULL_GROUP];

[numthreads(CULL_GROUP, 1, 1)]
void cs_cull_mark(uint3 id : SV_DispatchThreadID, uint3 local : SV_GroupThreadID, uint3 group : SV_GroupID) {
    uint k = id.x, t = local.x;
    uint bits = 0;
    if (k < cull_count) {
        uint r = cull_sorted[k] * ROW_FLOAT4S;
        float4 sphere = object_rows[r + 9];
        float4 more = object_rows[r + 10];   // reach, caster, layers, see-through
        uint layers = (uint)more.z;
        bool lit = (cull_mode & 2) != 0;
        bool alone = lit && more.w > 0.5;
        bool hidden = (layers & (cull_mode >> 16)) != 0;
        bool early = (cull_mode & 4) != 0, late = (cull_mode & 8) != 0;
        uint kept = cull_bits[k] & 0xFFFF0000;  // shown last frame, per pane
        uint mine = 0x10000u << occl_size.w;
        if (!alone && !hidden && ((cull_mode & 1) == 0 || cull_touches(sphere.xyz, sphere.w))) {
            bits |= 1;
        }
        if (early) {
            // The early list; pass 0 is listed after the pyramid.
            bits = (bits & 1) && (kept & mine) ? 32 : 0;
        }
        if (late) {
            // Pass 0 what shows, pass 5 what the pyramid hides (its total is the count).
            if ((bits & 1) && !occl_shows(sphere.xyz, sphere.w)) {
                bits = 32;
            }
            kept = (bits & 1) ? kept | mine : kept & ~mine;
        }
        if (more.y > 0.5 && !late) {
            for (uint z = 0; z < cull_zones; z++) {
                if (zone_depth[z].w > 0.5 && zone_casts(z, sphere.xyz, more.x)) {
                    bits |= 2u << z;
                }
            }
        }
        cull_bits[k] = bits | kept;
    }
    [unroll] for (uint p = 0; p < CULL_PASSES; p++) {
        cull_scan[p][t] = (bits >> p) & 1;
    }
    GroupMemoryBarrierWithGroupSync();
    // Hillis-Steele: after the steps each holds the sum of itself and all before it.
    for (uint step = 1; step < CULL_GROUP; step <<= 1) {
        uint add[CULL_PASSES];
        [unroll] for (uint p = 0; p < CULL_PASSES; p++) {
            add[p] = t >= step ? cull_scan[p][t - step] : 0;
        }
        GroupMemoryBarrierWithGroupSync();
        [unroll] for (uint q = 0; q < CULL_PASSES; q++) {
            cull_scan[q][t] += add[q];
        }
        GroupMemoryBarrierWithGroupSync();
    }
    [unroll] for (uint w = 0; w < CULL_PASSES; w++) {
        if (k < cull_count) {
            cull_prefix[w * cull_count + k] = cull_scan[w][t] - ((bits >> w) & 1);
        }
        if (t == CULL_GROUP - 1) {
            cull_block_sums[w * (cull_blocks + 1) + group.x] = cull_scan[w][t];
        }
    }
}

groupshared uint cull_chunks[CULL_GROUP];

// One group per pass: the blocks' totals become the survivors before each block, then the pass's total.
[numthreads(CULL_GROUP, 1, 1)]
void cs_cull_blocks(uint3 local : SV_GroupThreadID, uint3 group : SV_GroupID) {
    uint t = local.x, base = group.x * (cull_blocks + 1);
    uint per = (cull_blocks + CULL_GROUP - 1) / CULL_GROUP;
    uint from = min(t * per, cull_blocks), to = min(from + per, cull_blocks);
    uint sum = 0;
    for (uint b = from; b < to; b++) {
        sum += cull_block_sums[base + b];
    }
    cull_chunks[t] = sum;
    GroupMemoryBarrierWithGroupSync();
    for (uint step = 1; step < CULL_GROUP; step <<= 1) {
        uint add = t >= step ? cull_chunks[t - step] : 0;
        GroupMemoryBarrierWithGroupSync();
        cull_chunks[t] += add;
        GroupMemoryBarrierWithGroupSync();
    }
    uint before = cull_chunks[t] - sum;
    for (uint c = from; c < to; c++) {
        uint n = cull_block_sums[base + c];
        cull_block_sums[base + c] = before;
        before += n;
    }
    if (t == CULL_GROUP - 1) {
        cull_block_sums[base + cull_blocks] = cull_chunks[t];
    }
}

[numthreads(CULL_GROUP, 1, 1)]
void cs_cull_write(uint3 id : SV_DispatchThreadID) {
    uint k = id.x;
    if (k >= cull_count) {
        return;
    }
    uint bits = cull_bits[k], object = cull_sorted[k], block = k / CULL_GROUP;
    for (uint p = 0; p < CULL_PASSES; p++) {
        if ((bits >> p) & 1) {
            uint at = cull_block_sums[p * (cull_blocks + 1) + block] + cull_prefix[p * cull_count + k];
            cull_lists[p * cull_count + at] = object;
        }
    }
}

// Survivors of pass p before sorted place k.
uint cull_before(uint p, uint k) {
    if (k >= cull_count) {
        return cull_block_sums[p * (cull_blocks + 1) + cull_blocks];
    }
    return cull_block_sums[p * (cull_blocks + 1) + k / CULL_GROUP] + cull_prefix[p * cull_count + k];
}

[numthreads(64, 1, 1)]
void cs_cull_args(uint3 id : SV_DispatchThreadID) {
    uint i = id.x;
    if (i >= CULL_PASSES * cull_groups) {
        return;
    }
    uint p = i / cull_groups;
    uint4 g = cull_groups_table[i % cull_groups];
    uint first = cull_before(p, g.x);
    cull_args[i * 5] = g.z;
    cull_args[i * 5 + 1] = cull_before(p, g.y) - first;
    cull_args[i * 5 + 2] = 0;
    cull_args[i * 5 + 3] = 0;
    cull_args[i * 5 + 4] = p * cull_count + first;
}

// ---- gpu/occlusion.rs: occlusion culling's depth pyramid ----

cbuffer OcclStep : register(b9) {
    uint occl_level;        // the first level this cs_occl_hiz writes
    uint occl_count;        // levels it writes, at most OCCL_TILE_LEVELS
    uint2 occl_step_pad;
    uint2 occl_level0;      // level 0's size
    uint2 occl_targets;     // the depth's size
};

#define OCCL_TILE 16
#define OCCL_TILE_LEVELS 5

RWBuffer<float> occl_levels : register(u0);  // the pyramid while it is built (occl_pyramid after)

groupshared float occl_tile[OCCL_TILE][OCCL_TILE];

// Up to five levels in one go: each group's 16 x 16 texels of the first,
// from the level below (or the depth); then 8 x 8, 4 x 4, 2 x 2 and 1 x 1
// from those, kept in the group. A texel is the farthest depth of the 2 x 2
// below it; one past a level's edge is the edge texel itself, left out.
[numthreads(OCCL_TILE, OCCL_TILE, 1)]
void cs_occl_hiz(uint3 id : SV_DispatchThreadID, uint3 local : SV_GroupThreadID, uint3 group : SV_GroupID) {
    uint2 size = occl_level0;
    uint at = 0, below_at = 0;
    uint2 below = occl_targets;
    for (uint k = 0; k < occl_level; k++) {
        below_at = at;
        below = size;
        at += size.x * size.y;
        size = (size + 1) / 2;
    }
    uint2 p = id.xy * 2, last = below - 1;
    uint2 q[4] = { min(p, last), min(p + uint2(1, 0), last), min(p + uint2(0, 1), last), min(p + 1, last) };
    float deepest = 0.0;
    [unroll] for (uint i = 0; i < 4; i++) {
        float d = occl_level == 0 ? scene_depth[q[i]] : occl_levels[below_at + q[i].y * below.x + q[i].x];
        deepest = max(deepest, d);
    }
    if (id.x < size.x && id.y < size.y) {
        occl_levels[at + id.y * size.x + id.x] = deepest;
    }
    occl_tile[local.y][local.x] = deepest;
    uint span = OCCL_TILE;
    for (uint m = 1; m < occl_count; m++) {
        GroupMemoryBarrierWithGroupSync();
        below = size;
        at += size.x * size.y;
        size = (size + 1) / 2;
        span /= 2;
        bool mine = local.x < span && local.y < span;
        uint2 t = local.xy * 2, from = group.xy * span * 2 + t;
        if (mine) {
            deepest = occl_tile[t.y][t.x];
            if (from.x + 1 < below.x) {
                deepest = max(deepest, occl_tile[t.y][t.x + 1]);
            }
            if (from.y + 1 < below.y) {
                deepest = max(deepest, occl_tile[t.y + 1][t.x]);
                if (from.x + 1 < below.x) {
                    deepest = max(deepest, occl_tile[t.y + 1][t.x + 1]);
                }
            }
        }
        GroupMemoryBarrierWithGroupSync();
        uint2 texel = group.xy * span + local.xy;
        if (mine) {
            occl_tile[local.y][local.x] = deepest;
            if (texel.x < size.x && texel.y < size.y) {
                occl_levels[at + texel.y * size.x + texel.x] = deepest;
            }
        }
    }
}

// ---- render/screen_space.rs, ao.rs, contact.rs: the screen's own shadows (gpu/ao.rs) ----
// Full-screen passes over a pane after the depth prepass: ambient occlusion
// (ps_ao into an R8 picture, ps_ao_blur into the one the lit pass reads,
// t65) and contact shadows (ps_contact, multiplied into the sun's shadow
// mask). The same maths as the CPU's, step for step; pixels count from the
// pane's corner (Frame's origin), so the noise matches it.

cbuffer Screen : register(b9) {
    float4 ss_p0;       // projection: sx, sy, cx, cy (screen_space.rs's ScreenSpace)
    float4 ss_p1;       // tx, ty, a, b
    float4 ss_p2;       // c, d, the pane's width and height
    float4 ss_ao;       // radius, thickness, intensity, directions
    float4 ss_ao_steps; // steps, then unused
    float4 ss_sun;      // the unit way to the sun in view space, the march's length
    float4 ss_contact;  // thickness, intensity, steps, 1 if ss_raw_in holds which surfaces cast
};

Texture2D<float> ss_depth_in : register(t63);  // the prepass's depth
Texture2D<float> ss_raw_in : register(t64);    // ps_ao's picture, for the blur; then ps_casters', for ps_contact

static const uint BAYER[16] = { 0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5 };
static const float SECTORS = 32.0;
static const float NEAREST = 2.0;

float2 ss_noise(uint2 p) {
    uint b = BAYER[(p.y & 3) * 4 + (p.x & 3)];
    uint swapped = (b & 3) * 4 + (b >> 2);
    return (float2(b, swapped) + 0.5) / 16.0;
}

float ss_z(float d) {
    float zn = d * 2.0 - 1.0;
    return (ss_p1.w - ss_p2.y * zn) / (ss_p2.x * zn - ss_p1.z);
}

float3 ss_point_at(float2 f, float d) {
    float z = ss_z(d);
    float cw = ss_p2.x * z + ss_p2.y;
    float nx = f.x * 2.0 / ss_p2.z - 1.0;
    float ny = 1.0 - f.y * 2.0 / ss_p2.w;
    return float3((nx * cw - ss_p0.z * z - ss_p1.x) / ss_p0.x, (ny * cw - ss_p0.w * z - ss_p1.y) / ss_p0.y, z);
}

// Where view-space p lands (pixels from the pane's corner), and its clip w.
float3 ss_pixel(float3 p) {
    float cw = ss_p2.x * p.z + ss_p2.y;
    float nx = (ss_p0.x * p.x + ss_p0.z * p.z + ss_p1.x) / cw;
    float ny = (ss_p0.y * p.y + ss_p0.w * p.z + ss_p1.y) / cw;
    return float3((nx + 1.0) * 0.5 * ss_p2.z, (1.0 - ny) * 0.5 * ss_p2.w, cw);
}

float3 ss_eye_way(float3 p) {
    return ss_p2.x == 0.0 ? float3(0.0, 0.0, 1.0) : normalize(-p);
}

float ss_depth(int2 q) {
    return ss_depth_in.Load(int3(q + (int2)origin, 0));
}

bool ss_at(int2 q, out float3 p) {
    p = 0.0;
    if (q.x < 0 || q.y < 0 || q.x >= (int)ss_p2.z || q.y >= (int)ss_p2.w) {
        return false;
    }
    float d = ss_depth(q);
    if (d >= 1.0) {
        return false;
    }
    p = ss_point_at(float2(q) + 0.5, d);
    return true;
}

// screen_space.rs's normal: across and down, each from the nearer side, facing the eye.
bool ss_pick(bool hb, float3 b, bool ha, float3 a, float3 p, out float3 d) {
    d = 0.0;
    if (hb && ha && abs(p.z - b.z) <= abs(a.z - p.z)) {
        d = p - b;
    } else if (ha) {
        d = a - p;
    } else if (hb) {
        d = p - b;
    } else {
        return false;
    }
    return true;
}

float3 ss_normal(int2 q, float3 p) {
    float3 l, r, u, w, across, down;
    bool hl = ss_at(q + int2(-1, 0), l), hr = ss_at(q + int2(1, 0), r);
    bool hu = ss_at(q + int2(0, -1), u), hw = ss_at(q + int2(0, 1), w);
    float3 eye = ss_eye_way(p);
    if (!ss_pick(hl, l, hr, r, p, across) || !ss_pick(hu, u, hw, w, p, down)) {
        return eye;
    }
    float3 n = cross(down, across);
    float len = length(n);
    if (len <= 0.0) {
        return eye;
    }
    n = n * (1.0 / len);
    return dot(n, eye) < 0.0 ? -n : n;
}

float ss_share(float3 d, float3 v, float3 t, float2 normal_angle, float side) {
    float len = length(d);
    float end = side > 0.0 ? 1.0 : 0.0;
    if (len <= 0.0) {
        return end;
    }
    float c = dot(d, v) / len, s = dot(d, t) / len;
    float sin_r = s * normal_angle.x - c * normal_angle.y;
    float cos_r = c * normal_angle.x + s * normal_angle.y;
    return cos_r >= 0.0 ? (sin_r + 1.0) * 0.5 : end;
}

uint ss_bits(float a, float b) {
    float lo = min(a, b), hi = max(a, b);
    uint start = min((uint)(lo * SECTORS + 0.5), 32u);
    uint end = min((uint)(hi * SECTORS + 0.5), 32u);
    uint span = end > start ? end - start : 0u;
    return span == 0u ? 0u : (0xffffffffu >> (32u - span)) << start;
}

// The occlusion of full-size pixel q; nq is the raw picture's pixel it is (the noise turns by it).
float ss_raw(uint2 q, uint2 nq) {
    float d = ss_depth(q);
    if (d >= 1.0) {
        return 1.0;
    }
    float3 p = ss_point_at(float2(q) + 0.5, d);
    float3 v = ss_eye_way(p);
    float3 n = ss_normal(q, p);
    float cw = ss_pixel(p).z;
    float radius = min(ss_ao.x * ss_p0.x * 0.5 * ss_p2.z / cw, 0.25 * ss_p2.w);
    if (radius < NEAREST) {
        return 1.0;
    }
    float2 noise = ss_noise(nq);
    uint slices = max((uint)ss_ao.w, 1u), steps = max((uint)ss_ao_steps.x, 1u);
    float sum = 0.0, weight = 0.0;
    [loop] for (uint i = 0; i < slices; i++) {
        float angle = SKY_PI * ((float)i + noise.x) / (float)slices;
        float sn, cs;
        sincos(angle, sn, cs);
        float3 along = float3(cs, -sn, 0.0);
        float3 t = normalize(along - v * dot(along, v));
        float3 axis = cross(v, t);
        float3 projected = n - axis * dot(n, axis);
        float len = length(projected);
        if (len <= 1e-4) {
            continue;
        }
        float2 normal_angle = float2(dot(projected, v) / len, dot(projected, t) / len);
        uint bits = 0u;
        [unroll] for (int k = 0; k < 2; k++) {
            float side = k == 0 ? 1.0 : -1.0;
            [loop] for (uint j = 0; j < steps; j++) {
                float s = ((float)j + noise.y) / (float)steps;
                float dist = NEAREST + s * s * (radius - NEAREST);
                float2 f = float2(q) + 0.5 + side * float2(cs, sn) * dist;
                if (f.x < 0.0 || f.y < 0.0 || f.x >= ss_p2.z || f.y >= ss_p2.w) {
                    break;
                }
                float dq = ss_depth((int2)f);
                if (dq >= 1.0) {
                    continue;
                }
                float3 front = ss_point_at(f, dq) - p;
                float3 back = front - v * ss_ao.y;
                bits |= ss_bits(ss_share(front, v, t, normal_angle, side), ss_share(back, v, t, normal_angle, side));
            }
        }
        sum += len * (1.0 - (float)countbits(bits) / SECTORS);
        weight += len;
    }
    return weight > 0.0 ? sum / weight : 1.0;
}

// ss_ao_steps.y: pixels per side of one raw sample (1 or 2); at 2 this draws a half-size picture.
float ps_ao(float4 pos : SV_Position) : SV_Target {
    uint2 nq = (uint2)(pos.xy - origin);
    return ss_raw(nq * (uint)ss_ao_steps.y, nq);
}

float ps_ao_blur(float4 pos : SV_Position) : SV_Target {
    int2 q = (int2)(pos.xy - origin);
    float d = ss_depth(q);
    if (d >= 1.0) {
        return 1.0;
    }
    float z = ss_z(d);
    float scale = 10.0 / max(abs(z), 1e-3);
    float sum = 0.0, weight = 0.0;
    // ao.rs's blur: the raw picture's block of samples, each standing for the pixel at its scale.
    int s = (int)ss_ao_steps.y;
    int2 base = (q + s / 2) / s;
    int2 raw_size = ((int2)ss_p2.zw + s - 1) / s;
    [unroll] for (int dy = -2; dy < 2; dy++) {
        [unroll] for (int dx = -2; dx < 2; dx++) {
            int2 o = base + int2(dx, dy);
            if (o.x < 0 || o.y < 0 || o.x >= raw_size.x || o.y >= raw_size.y) {
                continue;
            }
            float dd = ss_depth(o * s);
            if (dd >= 1.0) {
                continue;
            }
            float k = max(1.0 - abs(ss_z(dd) - z) * scale, 0.0);
            sum += k * ss_raw_in.Load(int3(o + (int2)origin, 0));
            weight += k;
        }
    }
    float ao = weight > 0.0 ? sum / weight : 1.0;
    return pow(ao, ss_ao.z);
}

// contact.rs's share: the sun's share this pixel keeps.
float ps_contact(float4 pos : SV_Position) : SV_Target {
    uint2 q = (uint2)(pos.xy - origin);
    float d = ss_depth(q);
    if (d >= 1.0) {
        return 1.0;
    }
    float3 p = ss_point_at(float2(q) + 0.5, d);
    float3 sun = ss_sun.xyz;
    if (dot(ss_normal(q, p), sun) <= 0.0) {
        return 1.0;
    }
    float start = ss_noise(q).x;
    uint steps = max((uint)ss_contact.z, 1u);
    [loop] for (uint j = 0; j < steps; j++) {
        float t = ((float)j + start) / (float)steps;
        float3 at = p + sun * (ss_sun.w * t);
        float3 f = ss_pixel(at);
        if (f.z <= 0.0 || f.x < 0.0 || f.y < 0.0 || f.x >= ss_p2.z || f.y >= ss_p2.w) {
            break;
        }
        uint2 o = (uint2)f.xy;
        float dq = ss_depth(o);
        if ((o.x == q.x && o.y == q.y) || dq >= 1.0) {
            continue;
        }
        // A `shadow off` surface hides nothing (the picture ps_casters drew: 0 where it shows one).
        if (ss_contact.w > 0.5 && ss_raw_in.Load(int3((int2)o + (int2)origin, 0)) < 0.5) {
            continue;
        }
        float ahead = ss_z(dq) - at.z;
        float bias = 0.01 + 0.002 * abs(at.z);
        if (ahead > bias && ahead < ss_contact.x) {
            float fade = min(2.0 - 2.0 * t, 1.0);
            return 1.0 - ss_contact.y * fade;
        }
    }
    return 1.0;
}

// Which surfaces cast shadows, drawn after the prepass's depth (EQUAL) into the
// raw occlusion's picture (cleared to 1) once the blur is done with it: 0 where
// the object shown is `shadow off` (its row's flags, gpu/objects.rs).
struct CasterOut {
    float4 clip : SV_Position;
    nointerpolation float casts : CASTS;
};

CasterOut vs_casters(SceneIn i, uint id : OBJECT) {
    CasterOut o;
    o.clip = clip_of(instance_of(id), i.pos);
    o.casts = object_rows[id * ROW_FLOAT4S + 10].y > 0.0 ? 1.0 : 0.0;
    return o;
}

// Only a `shadow off` surface writes (0) into the picture cleared to 1, so where one lies exactly on
// a casting surface it wins whichever was drawn last, as the CPU's tie rule has it (screen_shadows.rs).
float ps_casters(CasterOut i) : SV_Target {
    if (i.casts > 0.5) {
        discard;
    }
    return 0.0;
}
