// Lumel's graphics card shaders. The lighting, surface patterns and images,
// sky, shadow lookup, debug colors, tone map, auto exposure and anti-aliasing
// are the CPU renderer's, written again in HLSL: src/render/shading.rs,
// surface.rs, sample.rs, sky.rs, shadow.rs, lights.rs, clusters.rs,
// spot_shadows.rs, debug.rs, tone.rs, meter.rs and post.rs.
// Change one side, change the other; the gpu tests compare their pictures.
// The Frame constant buffer and the Instance input match FrameConstants and
// Instance in src/gpu/constants.rs byte for byte. Objects are drawn instanced:
// each instance brings its own placement and material (see Instance).

cbuffer Frame : register(b0) {
    row_major float4x4 view_proj;
    row_major float4x4 light_vp;
    float3 eye;            float shadow_bias;
    float3 sun_dir;        float sun_pad;
    float3 sun_color;      float fog_density;
    float3 zenith;         float shadows_on;
    float3 horizon;        float view_mode;
    float3 ground_bounce;  float shadow_size;
    float3 ray_forward;    float width;
    float3 ray_right;      float height;
    float3 ray_up;         float parallel;   // 1: orthographic, every pixel looks along ray_forward
    float2 origin;         float2 frame_pad; // the viewport's top-left pixel; width and height are its size
    float4 depth_row;      // lights: a world point's depth along the view is dot(depth_row, (p, 1))
    float cluster_near;    float slice_scale;  float light_count;  float cluster_pad;
    float3 ambient;        float ambient_pad;  // the fill light per channel
    float3 sky_reflect;    float reflect_pad;  // what mirrored sky is times
};

// shading.rs's to_eye: the camera position, or for an orthographic camera
// the spot on its plane behind the surface.
float3 to_eye_of(float3 world) {
    float3 to_eye = eye - world;
    return parallel > 0.5 ? ray_forward * dot(to_eye, ray_forward) : to_eye;
}

// One drawn object, read per instance from the instance buffer.
struct Instance {
    float4 model0 : MODEL0;      // the model matrix's top three rows
    float4 model1 : MODEL1;
    float4 model2 : MODEL2;
    float4 normal0 : NORMALMAT0; // xyz: the normal matrix's rows; w: specular, shininess, reflectivity
    float4 normal1 : NORMALMAT1;
    float4 normal2 : NORMALMAT2;
    float4 albedo : ALBEDO;      // w: the pattern: checker tile (above 0), 0 plain, MISSING or IMAGE
    float4 checker : CHECKER;    // the checker's second color, or an image's tile U, V, layer, group
    float4 pick : PICK;          // the objects debug view's color; w: 1 if images go by the mesh's UVs
};

// An object's surface, handed from the vertex to the pixel shader unchanged.
struct Material {
    float3 albedo;         float specular;
    float3 checker_color;  float checker_tile;   // checker_tile is the pattern (see Instance)
    float3 object_color;   float shininess;
    float reflectivity;
    float2 tile;           float layer;  int group;
    bool uv;
};

Texture2D<float> shadow_map : register(t0);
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
static const float NORMAL_OFFSET = 0.05;
static const float DEPTH_HALF_GRAY = 10.0;
static const float3 FACING_AWAY = float3(26.0, 42.0, 85.0) / 255.0;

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

// ---- sky.rs ----

float3 haze_color(float3 dir) {
    float3 base = dir.y >= 0.0 ? lerp(horizon, zenith, sqrt(dir.y)) : lerp(horizon, ground_bounce, min(-dir.y * 4.0, 1.0));
    float toward_sun = max(dot(dir, sun_dir), 0.0);
    float t2 = toward_sun * toward_sun;
    float t8 = t2 * t2 * t2 * t2;
    float t64 = t8 * t8 * t8 * t8 * t8 * t8 * t8 * t8;
    return base + sun_color * (t8 * 0.06 + t64 * 0.25);
}

float3 sky_color(float3 dir) {
    float disc = saturate((dot(dir, sun_dir) - SUN_EDGE_COS) / (SUN_DISC_COS - SUN_EDGE_COS));
    return haze_color(dir) + sun_color * (disc * SUN_DISC_BRIGHTNESS);
}

// ---- shadow.rs: 4x4 texels weighted like a 3x3 box ----

float shadow_lit(float3 world, float3 n) {
    float4 p = mul(light_vp, float4(world + n * NORMAL_OFFSET, 1.0));
    float u = (p.x + 1.0) * 0.5 * shadow_size;
    float v = (1.0 - p.y) * 0.5 * shadow_size;
    float depth = p.z * 0.5 + 0.5;
    if (u < 0.0 || u >= shadow_size || v < 0.0 || v >= shadow_size || depth > 1.0) {
        return 1.0;
    }
    float fx = u - 0.5, fy = v - 0.5;
    float tx = fx - floor(fx), ty = fy - floor(fy);
    float wx[4] = { 1.0 - tx, 1.0, 1.0, tx };
    float wy[4] = { 1.0 - ty, 1.0, 1.0, ty };
    int x0 = (int)floor(fx) - 1, y0 = (int)floor(fy) - 1, last = (int)shadow_size - 1;
    float lit = 0.0;
    [unroll] for (int j = 0; j < 4; j++) {
        int y = clamp(y0 + j, 0, last);
        [unroll] for (int i = 0; i < 4; i++) {
            int x = clamp(x0 + i, 0, last);
            if (depth - shadow_bias <= shadow_map.Load(int3(x, y, 0))) {
                lit += wx[i] * wy[j];
            }
        }
    }
    return lit / 9.0;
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

// ---- lights.rs and clusters.rs: point lights and spotlights, by cluster ----
// lamps: 4 float4 each (gpu/lights.rs): place and 1/range², aim and cone
// scale, color times brightness and cone offset, shadow tile.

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

// What lamp i adds: light for the diffuse part, and the highlight.
void shine(uint i, float3 world, float3 n, float3 v, Material m, inout float3 light, inout float3 highlight) {
    float4 a = lamps[i * 4], b = lamps[i * 4 + 1], c = lamps[i * 4 + 2];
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
    float tile = lamps[i * 4 + 3].x;
    if (tile >= 0.0) {
        k *= spot_lit((uint)tile, world, n, l, d);
        if (k <= 0.0) {
            return;
        }
    }
    float3 e = c.xyz * k;
    float3 h = normalize(l + v);
    highlight += e * (pow(max(dot(n, h), 0.0), m.shininess) * m.specular);
    light += e * n_dot_l;
}

// ---- shading.rs ----

float3 shade(float3 world, float3 normal, Material m, float3 albedo) {
    float3 n = normalize(normal);
    float3 to_eye = to_eye_of(world);
    float dist = max(length(to_eye), 1e-6);
    float3 v = to_eye / dist;

    float n_dot_l = max(dot(n, sun_dir), 0.0);
    float sun = n_dot_l > 0.0 ? (shadows_on > 0.5 ? shadow_lit(world, n) : 1.0) : 0.0;

    float3 sky_ambient = lerp(horizon, zenith, 0.5);
    float3 fill = lerp(ground_bounce, sky_ambient, n.y * 0.5 + 0.5) * ambient;
    float3 diffuse = albedo * (fill + sun_color * (n_dot_l * sun));

    float3 half_dir = normalize(sun_dir + v);
    float3 highlight = sun_color * (pow(max(dot(n, half_dir), 0.0), m.shininess) * m.specular * sun);

    float3 color = diffuse + highlight;
    if (light_count > 0.5) {
        float3 light = 0.0, shine_sum = 0.0;
        uint2 cell = clusters[cluster_of(world)];
        [loop] for (uint j = 0; j < cell.y; j++) {
            shine(cluster_items[cell.x + j], world, n, v, m, light, shine_sum);
        }
        color = color + albedo * light + shine_sum;
    }
    if (m.reflectivity > 0.0) {
        float g = 1.0 - max(dot(n, v), 0.0);
        float grazing = g * g * g * g * g;
        float fresnel = m.reflectivity + (1.0 - m.reflectivity) * grazing;
        color = color * (1.0 - fresnel) + sky_color(reflect(-v, n)) * sky_reflect * fresnel;
    }

    float fog = 1.0 - exp(-dist * fog_density);
    return lerp(color, haze_color(-v), fog);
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
    nointerpolation float4 checker : CHECKER;    // w: specular
    nointerpolation float4 pick : PICK;          // w: shininess
    nointerpolation float reflectivity : REFLECTIVITY;
};

struct TexturedOut {
    SceneOut s;
    float3 local : LOCAL;                        // object-frame position (surface.rs), or the UV
    float3 local_normal : LOCALNORMAL;           // object-frame normal, to a positive scale
    nointerpolation float4 image : IMAGE;        // tile U, V, layer, group
    nointerpolation float uv : UVMODE;           // 1 if UVs place images
};

// The model matrix (its last row is always 0, 0, 0, 1) applied to a point.
float4 place(Instance o, float3 p) {
    float4 q = float4(p, 1.0);
    return float4(dot(o.model0, q), dot(o.model1, q), dot(o.model2, q), 1.0);
}

SceneOut vs_scene(SceneIn i, Instance o) {
    SceneOut s;
    float4 world = place(o, i.pos);
    s.world = world.xyz;
    s.normal = float3(dot(o.normal0.xyz, i.normal), dot(o.normal1.xyz, i.normal), dot(o.normal2.xyz, i.normal));
    s.clip = to_d3d_clip(mul(view_proj, world));
    s.albedo = o.albedo;
    s.checker = float4(o.checker.xyz, o.normal0.w);
    s.pick = float4(o.pick.xyz, o.normal1.w);
    s.reflectivity = o.normal2.w;
    return s;
}

TexturedOut vs_textured(SceneIn i, Instance o) {
    TexturedOut t;
    t.s = vs_scene(i, o);
    // surface.rs's LocalFrame: the position times the object's size (each model column's length).
    float3 size = float3(length(float3(o.model0.x, o.model1.x, o.model2.x)),
        length(float3(o.model0.y, o.model1.y, o.model2.y)), length(float3(o.model0.z, o.model1.z, o.model2.z)));
    t.local = o.pick.w > 0.5 ? float3(i.uv, 0.0) : i.pos * size;
    t.local_normal = i.normal * float3(size.y * size.z, size.x * size.z, size.x * size.y);
    t.image = o.checker;
    t.uv = o.pick.w;
    return t;
}

float4 vs_shadow(SceneIn i, Instance o) : SV_Position {
    return to_d3d_clip(mul(light_vp, place(o, i.pos)));
}

Material material_of(SceneOut i) {
    Material m;
    m.albedo = i.albedo.xyz;
    m.checker_tile = i.albedo.w;
    m.checker_color = i.checker.xyz;
    m.specular = i.checker.w;
    m.object_color = i.pick.xyz;
    m.shininess = i.pick.w;
    m.reflectivity = i.reflectivity;
    m.tile = float2(1.0, 1.0);
    m.layer = 0.0;
    m.group = 0;
    m.uv = false;
    return m;
}

float4 ps_lit(SceneOut i) : SV_Target {
    Material m = material_of(i);
    return float4(shade(i.world, i.normal, m, albedo_at(i.world, m)), 1.0);
}

float4 ps_textured(TexturedOut t) : SV_Target {
    // raster/textured.rs: the steps within each 2x2 block, before any branch.
    float3 dx = ddx_fine(t.local), dy = ddy_fine(t.local);
    Material m = material_of(t.s);
    m.tile = t.image.xy;
    m.layer = t.image.z;
    m.group = (int)t.image.w;
    m.uv = t.uv > 0.5;
    float3 albedo = surface_albedo(t.s.world, t.local, t.local_normal, dx, dy, m);
    return float4(shade(t.s.world, t.s.normal, m, albedo), 1.0);
}

// debug.rs: view_mode 1 depth, 2 normals, 3 shadow, 4 objects.
float4 ps_debug(SceneOut i) : SV_Target {
    int mode = (int)round(view_mode);
    float3 c = i.pick.xyz;
    if (mode == 1) {
        c = 1.0 / (1.0 + length(to_eye_of(i.world)) / DEPTH_HALF_GRAY);
    } else if (mode == 2) {
        c = normalize(i.normal) * 0.5 + 0.5;
    } else if (mode == 3) {
        float3 n = normalize(i.normal);
        float lit = shadows_on > 0.5 ? shadow_lit(i.world, n) : 1.0;
        lit = any(sun_color != 0.0) ? lit : 0.0; // the sun is off: no sun reaches it
        c = dot(n, sun_dir) <= 0.0 ? FACING_AWAY : float3(lit, lit, lit);
    }
    return float4(saturate(c), 1.0);
}

// One triangle that covers the screen, at the far plane.
float4 vs_full(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 1.0, 1.0);
}

float4 ps_sky(float4 pos : SV_Position) : SV_Target {
    float ndc_x = 2.0 * (pos.x - origin.x) / width - 1.0;
    float ndc_y = 1.0 - 2.0 * (pos.y - origin.y) / height;
    return float4(sky_color(normalize(ray_forward + ray_right * ndc_x + ray_up * ndc_y)), 1.0);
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
    uint tone_curve;       // 0 aces, 1 neutral, 2 none
    uint auto_on;          // 1: times 2^ev, ev from exposure_state[meter_slot]
    uint meter_slot;       // this view's place in exposure_state
    uint meter_steps;      // world steps since its last frame; 0xffffffff snaps to the target
    float ev_min;          float ev_max;     float step_up;     float step_down;
    float log_target;      float3 tone_pad;
};

Buffer<float> exposure_state : register(t25);
RWBuffer<uint> meter_bins : register(u0);
RWBuffer<float> meter_state : register(u1);

static const int METER_BINS = 64;
static const int LOG_MIN = -10;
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

float4 ps_tone(float4 pos : SV_Position) : SV_Target {
    float3 c = scene_color.Load(int3(int2(pos.xy), 0)).rgb;
    precise float3 m = float3(
        c.r * tone_row0.x + c.g * tone_row0.y + c.b * tone_row0.z,
        c.r * tone_row1.x + c.g * tone_row1.y + c.b * tone_row1.z,
        c.r * tone_row2.x + c.g * tone_row2.y + c.b * tone_row2.z);
    if (auto_on != 0) {
        m *= exp2(exposure_state[meter_slot]);
    }
    float3 a = tone_curve == 0 ? aces(m) : tone_curve == 1 ? neutral(m) : saturate(m);
    a = saturate(a); // NaN to 0, as the CPU's table does
    return float4(a <= 0.0031308 ? 12.92 * a : 1.055 * pow(a, 1.0 / 2.4) - 0.055, 1.0);
}

// meter.rs's bin: the exponent and top two mantissa bits of the luminance.
uint meter_bin(float lum) {
    if (!(lum > 0.0)) {
        return 0;
    }
    int b = (int)(asuint(lum) >> 21) - (127 + LOG_MIN) * PER_STOP;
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
        target = log_target - metered;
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
