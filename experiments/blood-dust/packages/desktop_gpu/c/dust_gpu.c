#define _POSIX_C_SOURCE 200809L

#include "dust_gpu.h"

#include <math.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <webgpu/webgpu.h>
#include <webgpu/wgpu.h>

#define DUST_GPU_MAGIC 0x44535055u /* "DSPU" */
#define DUST_GPU_PARAM_SIZE 16u
#define DUST_GPU_BG_PARAM_SIZE 32u
#define DUST_GPU_AFFINE_PARAM_SIZE 64u
#define DUST_GPU_BG_PALETTE_BYTES 512u
#define DUST_GPU_OBJ_PARAM_SIZE 16u
#define DUST_GPU_GEOM_PAL_PARAM_SIZE 32u
#define DUST_GPU_FOG_PARAM_SIZE 32u
#define DUST_GPU_EDGE_PARAM_SIZE 32u
#define DUST_GPU_BRIGHTNESS_PARAM_SIZE 16u
#define DUST_GPU_BLEND_PARAM_SIZE 16u
#define DUST_GPU_OBJ_SEMI_INTERNAL 0x10000u

typedef struct {
    float rect[4];
    uint32_t meta[4];
} obj_instance;
_Static_assert(sizeof(obj_instance) == 32u, "obj_instance must be 32 bytes");

typedef struct {
    float rect[4];
    uint32_t meta[4];
    int32_t mat[4];
    int32_t center[2];
    uint32_t pad[2];
} obj_affine_instance;
_Static_assert(sizeof(obj_affine_instance) == 64u, "obj_affine_instance must be 64 bytes");

typedef struct {
    dust_gpu_vertex_3d v;
    uint32_t id;
} edge_vertex;
_Static_assert(sizeof(edge_vertex) == 44u, "edge_vertex must be 44 bytes");

typedef struct {
    float color[4];
    float depth_threshold;
    uint32_t width;
    uint32_t height;
    uint32_t enabled;
} edge_uniform;
_Static_assert(sizeof(edge_uniform) == 32u, "edge_uniform must be 32 bytes");

struct dust_gpu_context {
    uint32_t magic;
    WGPUInstance instance;
    WGPUAdapter adapter;
    WGPUDevice device;
    WGPUQueue queue;
    WGPUSampler sampler;
    WGPUBuffer quad_params;
    WGPUShaderModule quad_shader;
    WGPUBindGroupLayout quad_bgl;
    WGPUPipelineLayout quad_layout;
    WGPURenderPipeline quad_pipeline_rgba;
    WGPURenderPipeline quad_pipeline_bgra;
    WGPUShaderModule tile_shader;
    WGPUBindGroupLayout tile_bgl;
    WGPUPipelineLayout tile_layout;
    WGPURenderPipeline tile_pipeline_rgba;
    WGPURenderPipeline tile_pipeline_bgra;
    WGPUBuffer bg_params;
    WGPUShaderModule bg_shader;
    WGPUBindGroupLayout bg_bgl;
    WGPUPipelineLayout bg_layout;
    WGPURenderPipeline bg_pipeline_rgba;
    WGPURenderPipeline bg_pipeline_bgra;
    WGPUBuffer affine_params;
    WGPUShaderModule affine_shader;
    WGPUBindGroupLayout affine_bgl;
    WGPUPipelineLayout affine_layout;
    WGPURenderPipeline affine_pipeline_rgba;
    WGPURenderPipeline affine_pipeline_bgra;
    WGPUBuffer obj_params;
    WGPUShaderModule obj_shader;
    WGPUBindGroupLayout obj_bgl;
    WGPUPipelineLayout obj_layout;
    WGPURenderPipeline obj_pipeline_rgba;
    WGPURenderPipeline obj_pipeline_bgra;
    WGPUShaderModule obj_affine_shader;
    WGPURenderPipeline obj_affine_pipeline_rgba;
    WGPURenderPipeline obj_affine_pipeline_bgra;
    WGPUShaderModule geom_shader;
    WGPUBindGroupLayout geom_bgl;
    WGPUPipelineLayout geom_layout_solid;
    WGPUPipelineLayout geom_layout_tex;
    // [cull][textured][blend][bgra]
    WGPURenderPipeline geom_pipeline[3][2][2][2];
    WGPUBuffer geom_fog_params;
    WGPUShaderModule geom_fog_shader;
    WGPUBindGroupLayout geom_fog_solid_bgl;
    WGPUBindGroupLayout geom_fog_tex_bgl;
    WGPUPipelineLayout geom_fog_layout_solid;
    WGPUPipelineLayout geom_fog_layout_tex;
    // [cull][textured][blend][bgra]
    WGPURenderPipeline geom_fog_pipeline[3][2][2][2];
    WGPUBuffer geom_pal_params;
    WGPUShaderModule geom_pal_shader;
    WGPUBindGroupLayout geom_pal_bgl;
    WGPUPipelineLayout geom_pal_layout;
    // [cull][blend][bgra]
    WGPURenderPipeline geom_pal_pipeline[3][2][2];
    WGPUShaderModule geom_pal_fog_shader;
    WGPUBindGroupLayout geom_pal_fog_bgl;
    WGPUPipelineLayout geom_pal_fog_layout;
    // [cull][blend][bgra]
    WGPURenderPipeline geom_pal_fog_pipeline[3][2][2];
    WGPUShaderModule geom_fog_edge_shader;
    // [cull][textured][blend][bgra] edge+fog geometry pipelines
    WGPURenderPipeline geom_fog_edge_pipeline[3][2][2][2];
    WGPUShaderModule geom_pal_fog_edge_shader;
    // [cull][blend][bgra] paletted edge+fog pipelines
    WGPURenderPipeline geom_pal_fog_edge_pipeline[3][2][2];
    // [cull][textured][blend][bgra] and [cull][blend][bgra] edge-marking pipelines
    WGPURenderPipeline geom_edge_pipeline[3][2][2][2];
    WGPURenderPipeline geom_pal_edge_pipeline[3][2][2];
    WGPUBuffer edge_params;
    WGPUShaderModule edge_shader;
    WGPUBindGroupLayout edge_bgl;
    WGPUPipelineLayout edge_layout;
    WGPURenderPipeline edge_pipeline_rgba;
    WGPURenderPipeline edge_pipeline_bgra;
    WGPUBuffer brightness_params;
    WGPUShaderModule brightness_shader;
    WGPUBindGroupLayout brightness_bgl;
    WGPUPipelineLayout brightness_layout;
    WGPURenderPipeline brightness_pipeline_rgba;
    WGPURenderPipeline brightness_pipeline_bgra;
    WGPUBuffer blend_params;
    WGPUShaderModule bg_blend_shader;
    WGPUBindGroupLayout bg_blend_bgl;
    WGPUPipelineLayout bg_blend_layout;
    WGPURenderPipeline bg_blend_pipeline_rgba;
    WGPURenderPipeline bg_blend_pipeline_bgra;
    WGPUShaderModule affine_blend_shader;
    WGPUBindGroupLayout affine_blend_bgl;
    WGPUPipelineLayout affine_blend_layout;
    WGPURenderPipeline affine_blend_pipeline_rgba;
    WGPURenderPipeline affine_blend_pipeline_bgra;
    WGPUShaderModule obj_blend_shader;
    WGPUBindGroupLayout obj_blend_bgl;
    WGPUPipelineLayout obj_blend_layout;
    WGPURenderPipeline obj_blend_pipeline_rgba;
    WGPURenderPipeline obj_blend_pipeline_bgra;
    WGPUShaderModule obj_affine_blend_shader;
    WGPURenderPipeline obj_affine_blend_pipeline_rgba;
    WGPURenderPipeline obj_affine_blend_pipeline_bgra;
    char error[512];
};

static const char *const DUST_GPU_QUAD_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var uv = array<vec2f, 3>(vec2f(0.0, 1.0), vec2f(2.0, 1.0), vec2f(0.0, -1.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  out.uv = uv[vi];\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  rot: u32,\n"
    "  p0: u32,\n"
    "  p1: u32,\n"
    "  p2: u32,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var samp: sampler;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let r = params.rot;\n"
    "  var uv = in.uv;\n"
    "  if (r == 1u) {\n"
    "    uv = vec2f(in.uv.y, 1.0 - in.uv.x);\n"
    "  } else if (r == 2u) {\n"
    "    uv = vec2f(1.0 - in.uv.x, 1.0 - in.uv.y);\n"
    "  } else if (r == 3u) {\n"
    "    uv = vec2f(1.0 - in.uv.y, in.uv.x);\n"
    "  }\n"
    "  return textureSample(tex, samp, uv);\n"
    "}\n";

static const char *const DUST_GPU_TILE_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @builtin(vertex_index) vi: u32,\n"
    "  @location(0) rect: vec4f,\n"
    "  @location(1) uvrect: vec4f\n"
    ") -> VOut {\n"
    "  var corners = array<vec2f, 6>(\n"
    "    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),\n"
    "    vec2f(1.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0));\n"
    "  let c = corners[vi];\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(mix(rect.x, rect.z, c.x), mix(rect.y, rect.w, c.y), 0.0, 1.0);\n"
    "  out.uv = mix(uvrect.xy, uvrect.zw, c);\n"
    "  return out;\n"
    "}\n"
    "@group(0) @binding(0) var tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var samp: sampler;\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  return textureSample(tex, samp, in.uv);\n"
    "}\n";

static const char *const DUST_GPU_BG_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  map_width: u32,\n"
    "  map_height: u32,\n"
    "  scroll_x: u32,\n"
    "  scroll_y: u32,\n"
    "  backdrop: u32,\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<storage, read> map_data: array<u32>;\n"
    "@group(0) @binding(3) var<uniform> params: Params;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn map_entry(idx: u32) -> u32 {\n"
    "  let w = map_data[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let px = mosaic_coord(u32(in.pos.x), params.pad1, 0u);\n"
    "  let py = mosaic_coord(u32(in.pos.y), params.pad1, 8u);\n"
    "  let mw = params.map_width * 8u;\n"
    "  let mh = params.map_height * 8u;\n"
    "  let wx = (px + params.scroll_x % mw) % mw;\n"
    "  let wy = (py + params.scroll_y % mh) % mh;\n"
    "  let tx = wx / 8u;\n"
    "  let ty = wy / 8u;\n"
    "  let entry = map_entry(ty * params.map_width + tx);\n"
    "  let tile = entry & 0x3ffu;\n"
    "  var lx = wx % 8u;\n"
    "  var ly = wy % 8u;\n"
    "  if ((entry & 0x400u) != 0u) { lx = 7u - lx; }\n"
    "  if ((entry & 0x800u) != 0u) { ly = 7u - ly; }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ly * 8u + lx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ly * 4u + (lx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (lx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) {\n"
    "    if (params.pad0 != 0u) { discard; }\n"
    "    return bgr555_rgba(params.backdrop);\n"
    "  }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((entry >> 12u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  return bgr555_rgba(palette_entry(pal_idx));\n"
    "}\n";

static const char *const DUST_GPU_AFFINE_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  pa: i32,\n"
    "  pb: i32,\n"
    "  pc: i32,\n"
    "  pd: i32,\n"
    "  ref_x: i32,\n"
    "  ref_y: i32,\n"
    "  map_width: u32,\n"
    "  map_height: u32,\n"
    "  dst_width: u32,\n"
    "  dst_height: u32,\n"
    "  backdrop: u32,\n"
    "  bpp8: u32,\n"
    "  map_mode: u32,\n"
    "  pad: u32,\n"
    "  mosaic: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<storage, read> map_data: array<u32>;\n"
    "@group(0) @binding(3) var<uniform> params: Params;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn map_entry(idx: u32) -> u32 {\n"
    "  let w = map_data[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn floor_div256(v: i32) -> i32 {\n"
    "  if (v >= 0) { return v / 256; }\n"
    "  return -(((-v) + 255) / 256);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "fn wrap_mod(v: i32, m: u32) -> u32 {\n"
    "  let mi = i32(m);\n"
    "  var r = v % mi;\n"
    "  if (r < 0) { r = r + mi; }\n"
    "  return u32(r);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let px = i32(mosaic_coord(u32(in.pos.x), params.mosaic, 0u));\n"
    "  let py = i32(mosaic_coord(u32(in.pos.y), params.mosaic, 8u));\n"
    "  let cx = i32(params.dst_width / 2u);\n"
    "  let cy = i32(params.dst_height / 2u);\n"
    "  let dx = px - cx;\n"
    "  let dy = py - cy;\n"
    "  let sx_f = params.pa * dx + params.pb * dy + params.ref_x;\n"
    "  let sy_f = params.pc * dx + params.pd * dy + params.ref_y;\n"
    "  let sx = floor_div256(sx_f);\n"
    "  let sy = floor_div256(sy_f);\n"
    "  let mw = params.map_width * 8u;\n"
    "  let mh = params.map_height * 8u;\n"
    "  var wx: u32;\n"
    "  var wy: u32;\n"
    "  if (params.map_mode == 0u) {\n"
    "    wx = wrap_mod(sx, mw);\n"
    "    wy = wrap_mod(sy, mh);\n"
    "  } else {\n"
    "    wx = u32(max(min(sx, i32(mw) - 1), 0));\n"
    "    wy = u32(max(min(sy, i32(mh) - 1), 0));\n"
    "  }\n"
    "  let tx = wx / 8u;\n"
    "  let ty = wy / 8u;\n"
    "  let entry = map_entry(ty * params.map_width + tx);\n"
    "  let tile = entry & 0x3ffu;\n"
    "  var lx = wx % 8u;\n"
    "  var ly = wy % 8u;\n"
    "  if ((entry & 0x400u) != 0u) { lx = 7u - lx; }\n"
    "  if ((entry & 0x800u) != 0u) { ly = 7u - ly; }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ly * 8u + lx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ly * 4u + (lx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (lx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) {\n"
    "    if (params.pad != 0u) { discard; }\n"
    "    return bgr555_rgba(params.backdrop);\n"
    "  }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((entry >> 12u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  return bgr555_rgba(palette_entry(pal_idx));\n"
    "}\n";

static const char *const DUST_GPU_OBJ_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) uv: vec2f,\n"
    "  @location(1) @interpolate(flat) info: vec4u,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @builtin(vertex_index) vi: u32,\n"
    "  @location(0) rect: vec4f,\n"
    "  @location(1) info: vec4u\n"
    ") -> VOut {\n"
    "  var corners = array<vec2f, 6>(\n"
    "    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),\n"
    "    vec2f(1.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0));\n"
    "  let c = corners[vi];\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(mix(rect.x, rect.z, c.x), mix(rect.y, rect.w, c.y), 0.0, 1.0);\n"
    "  out.uv = vec2f(c.x * f32(info.y), c.y * f32(info.z));\n"
    "  out.info = info;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let tile_base = in.info.x;\n"
    "  let w = in.info.y;\n"
    "  let h = in.info.z;\n"
    "  let flags = in.info.w;\n"
    "  let px = u32(in.pos.x);\n"
    "  let py = u32(in.pos.y);\n"
    "  let mh = params.pad0 & 0xffu;\n"
    "  let mv = (params.pad0 >> 8u) & 0xffu;\n"
    "  var lx = u32(floor(in.uv.x));\n"
    "  var ly = u32(floor(in.uv.y));\n"
    "  if (mh > 1u) {\n"
    "    let off = px % mh;\n"
    "    if (lx < off) { discard; }\n"
    "    lx -= off;\n"
    "    if (lx >= w) { discard; }\n"
    "  } else {\n"
    "    lx = min(lx, w - 1u);\n"
    "  }\n"
    "  if (mv > 1u) {\n"
    "    let off = py % mv;\n"
    "    if (ly < off) { discard; }\n"
    "    ly -= off;\n"
    "    if (ly >= h) { discard; }\n"
    "  } else {\n"
    "    ly = min(ly, h - 1u);\n"
    "  }\n"
    "  if ((flags & 1u) != 0u) { lx = w - 1u - lx; }\n"
    "  if ((flags & 2u) != 0u) { ly = h - 1u - ly; }\n"
    "  let tile = tile_base + (ly / 8u) * (w / 8u) + (lx / 8u);\n"
    "  let tx = lx & 7u;\n"
    "  let ty = ly & 7u;\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ty * 8u + tx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ty * 4u + (tx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (tx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((flags >> 8u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  var out = bgr555_rgba(palette_entry(pal_idx));\n"
    "  if ((flags & 0x10000u) != 0u) { out.a = 0.5; }\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_OBJ_AFFINE_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) @interpolate(flat) info: vec4u,\n"
    "  @location(1) @interpolate(flat) matv: vec4i,\n"
    "  @location(2) @interpolate(flat) center: vec2i,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @builtin(vertex_index) vi: u32,\n"
    "  @location(0) rect: vec4f,\n"
    "  @location(1) info: vec4u,\n"
    "  @location(2) matv: vec4i,\n"
    "  @location(3) center: vec2i\n"
    ") -> VOut {\n"
    "  var corners = array<vec2f, 6>(\n"
    "    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),\n"
    "    vec2f(1.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0));\n"
    "  let c = corners[vi];\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(mix(rect.x, rect.z, c.x), mix(rect.y, rect.w, c.y), 0.0, 1.0);\n"
    "  out.info = info;\n"
    "  out.matv = matv;\n"
    "  out.center = center;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn floor_div256(v: i32) -> i32 {\n"
    "  if (v >= 0) { return v / 256; }\n"
    "  return -(((-v) + 255) / 256);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let tile_base = in.info.x;\n"
    "  let w = in.info.y;\n"
    "  let h = in.info.z;\n"
    "  let flags = in.info.w;\n"
    "  let px = i32(mosaic_coord(u32(in.pos.x), params.pad0, 0u));\n"
    "  let py = i32(mosaic_coord(u32(in.pos.y), params.pad0, 8u));\n"
    "  let dx = px - in.center.x;\n"
    "  let dy = py - in.center.y;\n"
    "  let lx_f = in.matv.x * dx + in.matv.y * dy + i32(w / 2u) * 256;\n"
    "  let ly_f = in.matv.z * dx + in.matv.w * dy + i32(h / 2u) * 256;\n"
    "  var lx = floor_div256(lx_f);\n"
    "  var ly = floor_div256(ly_f);\n"
    "  let wi = i32(w);\n"
    "  let hi = i32(h);\n"
    "  if (lx < 0 || lx >= wi || ly < 0 || ly >= hi) { discard; }\n"
    "  if ((flags & 1u) != 0u) { lx = wi - 1 - lx; }\n"
    "  if ((flags & 2u) != 0u) { ly = hi - 1 - ly; }\n"
    "  let ux = u32(lx);\n"
    "  let uy = u32(ly);\n"
    "  let tile = tile_base + (uy / 8u) * (w / 8u) + (ux / 8u);\n"
    "  let tx = ux & 7u;\n"
    "  let ty = uy & 7u;\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ty * 8u + tx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ty * 4u + (tx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (tx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((flags >> 8u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  var out = bgr555_rgba(palette_entry(pal_idx));\n"
    "  if ((flags & 0x10000u) != 0u) { out.a = 0.5; }\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_BG_BLEND_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  map_width: u32,\n"
    "  map_height: u32,\n"
    "  scroll_x: u32,\n"
    "  scroll_y: u32,\n"
    "  backdrop: u32,\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "};\n"
    "struct BlendParams {\n"
    "  eva: u32,\n"
    "  evb: u32,\n"
    "  force_alpha_blend: u32,\n"
    "  pad: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<storage, read> map_data: array<u32>;\n"
    "@group(0) @binding(3) var<uniform> params: Params;\n"
    "@group(0) @binding(4) var dst_tex: texture_2d<f32>;\n"
    "@group(0) @binding(5) var<uniform> blend_params: BlendParams;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn map_entry(idx: u32) -> u32 {\n"
    "  let w = map_data[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn to8(v: f32) -> u32 {\n"
    "  return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);\n"
    "}\n"
    "fn blend_channel(s: f32, d: f32) -> u32 {\n"
    "  let si = to8(s);\n"
    "  let di = to8(d);\n"
    "  return min((si * blend_params.eva + di * blend_params.evb) / 16u, 255u);\n"
    "}\n"
    "fn blend_over(src: vec4f, dst: vec4f) -> vec4f {\n"
    "  let r = blend_channel(src.r, dst.r);\n"
    "  let g = blend_channel(src.g, dst.g);\n"
    "  let b = blend_channel(src.b, dst.b);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let px = mosaic_coord(u32(in.pos.x), params.pad1, 0u);\n"
    "  let py = mosaic_coord(u32(in.pos.y), params.pad1, 8u);\n"
    "  let mw = params.map_width * 8u;\n"
    "  let mh = params.map_height * 8u;\n"
    "  let wx = (px + params.scroll_x % mw) % mw;\n"
    "  let wy = (py + params.scroll_y % mh) % mh;\n"
    "  let tx = wx / 8u;\n"
    "  let ty = wy / 8u;\n"
    "  let entry = map_entry(ty * params.map_width + tx);\n"
    "  let tile = entry & 0x3ffu;\n"
    "  var lx = wx % 8u;\n"
    "  var ly = wy % 8u;\n"
    "  if ((entry & 0x400u) != 0u) { lx = 7u - lx; }\n"
    "  if ((entry & 0x800u) != 0u) { ly = 7u - ly; }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ly * 8u + lx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ly * 4u + (lx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (lx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) {\n"
    "    if (params.pad0 != 0u) { discard; }\n"
    "    return bgr555_rgba(params.backdrop);\n"
    "  }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((entry >> 12u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  let dst = textureLoad(dst_tex, vec2i(i32(in.pos.x), i32(in.pos.y)), 0);\n"
    "  return blend_over(bgr555_rgba(palette_entry(pal_idx)), dst);\n"
    "}\n";

static const char *const DUST_GPU_AFFINE_BLEND_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  pa: i32,\n"
    "  pb: i32,\n"
    "  pc: i32,\n"
    "  pd: i32,\n"
    "  ref_x: i32,\n"
    "  ref_y: i32,\n"
    "  map_width: u32,\n"
    "  map_height: u32,\n"
    "  dst_width: u32,\n"
    "  dst_height: u32,\n"
    "  backdrop: u32,\n"
    "  bpp8: u32,\n"
    "  map_mode: u32,\n"
    "  pad: u32,\n"
    "  mosaic: u32,\n"
    "};\n"
    "struct BlendParams {\n"
    "  eva: u32,\n"
    "  evb: u32,\n"
    "  force_alpha_blend: u32,\n"
    "  pad: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<storage, read> map_data: array<u32>;\n"
    "@group(0) @binding(3) var<uniform> params: Params;\n"
    "@group(0) @binding(4) var dst_tex: texture_2d<f32>;\n"
    "@group(0) @binding(5) var<uniform> blend_params: BlendParams;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn map_entry(idx: u32) -> u32 {\n"
    "  let w = map_data[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn floor_div256(v: i32) -> i32 {\n"
    "  if (v >= 0) { return v / 256; }\n"
    "  return -(((-v) + 255) / 256);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "fn wrap_mod(v: i32, m: u32) -> u32 {\n"
    "  let mi = i32(m);\n"
    "  var r = v % mi;\n"
    "  if (r < 0) { r = r + mi; }\n"
    "  return u32(r);\n"
    "}\n"
    "fn to8(v: f32) -> u32 {\n"
    "  return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);\n"
    "}\n"
    "fn blend_channel(s: f32, d: f32) -> u32 {\n"
    "  let si = to8(s);\n"
    "  let di = to8(d);\n"
    "  return min((si * blend_params.eva + di * blend_params.evb) / 16u, 255u);\n"
    "}\n"
    "fn blend_over(src: vec4f, dst: vec4f) -> vec4f {\n"
    "  let r = blend_channel(src.r, dst.r);\n"
    "  let g = blend_channel(src.g, dst.g);\n"
    "  let b = blend_channel(src.b, dst.b);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let px = i32(mosaic_coord(u32(in.pos.x), params.mosaic, 0u));\n"
    "  let py = i32(mosaic_coord(u32(in.pos.y), params.mosaic, 8u));\n"
    "  let cx = i32(params.dst_width / 2u);\n"
    "  let cy = i32(params.dst_height / 2u);\n"
    "  let dx = px - cx;\n"
    "  let dy = py - cy;\n"
    "  let sx_f = params.pa * dx + params.pb * dy + params.ref_x;\n"
    "  let sy_f = params.pc * dx + params.pd * dy + params.ref_y;\n"
    "  let sx = floor_div256(sx_f);\n"
    "  let sy = floor_div256(sy_f);\n"
    "  let mw = params.map_width * 8u;\n"
    "  let mh = params.map_height * 8u;\n"
    "  var wx: u32;\n"
    "  var wy: u32;\n"
    "  if (params.map_mode == 0u) {\n"
    "    wx = wrap_mod(sx, mw);\n"
    "    wy = wrap_mod(sy, mh);\n"
    "  } else {\n"
    "    wx = u32(max(min(sx, i32(mw) - 1), 0));\n"
    "    wy = u32(max(min(sy, i32(mh) - 1), 0));\n"
    "  }\n"
    "  let tx = wx / 8u;\n"
    "  let ty = wy / 8u;\n"
    "  let entry = map_entry(ty * params.map_width + tx);\n"
    "  let tile = entry & 0x3ffu;\n"
    "  var lx = wx % 8u;\n"
    "  var ly = wy % 8u;\n"
    "  if ((entry & 0x400u) != 0u) { lx = 7u - lx; }\n"
    "  if ((entry & 0x800u) != 0u) { ly = 7u - ly; }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ly * 8u + lx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ly * 4u + (lx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (lx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) {\n"
    "    if (params.pad != 0u) { discard; }\n"
    "    return bgr555_rgba(params.backdrop);\n"
    "  }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((entry >> 12u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  let dst = textureLoad(dst_tex, vec2i(i32(in.pos.x), i32(in.pos.y)), 0);\n"
    "  return blend_over(bgr555_rgba(palette_entry(pal_idx)), dst);\n"
    "}\n";

static const char *const DUST_GPU_OBJ_BLEND_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) uv: vec2f,\n"
    "  @location(1) @interpolate(flat) info: vec4u,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @builtin(vertex_index) vi: u32,\n"
    "  @location(0) rect: vec4f,\n"
    "  @location(1) info: vec4u\n"
    ") -> VOut {\n"
    "  var corners = array<vec2f, 6>(\n"
    "    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),\n"
    "    vec2f(1.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0));\n"
    "  let c = corners[vi];\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(mix(rect.x, rect.z, c.x), mix(rect.y, rect.w, c.y), 0.0, 1.0);\n"
    "  out.uv = vec2f(c.x * f32(info.y), c.y * f32(info.z));\n"
    "  out.info = info;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "struct BlendParams {\n"
    "  eva: u32,\n"
    "  evb: u32,\n"
    "  force_alpha_blend: u32,\n"
    "  pad: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "@group(0) @binding(3) var dst_tex: texture_2d<f32>;\n"
    "@group(0) @binding(4) var<uniform> blend_params: BlendParams;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn to8(v: f32) -> u32 {\n"
    "  return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);\n"
    "}\n"
    "fn blend_channel(s: u32, d: u32) -> u32 {\n"
    "  return min((s * blend_params.eva + d * blend_params.evb) / 16u, 255u);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let tile_base = in.info.x;\n"
    "  let w = in.info.y;\n"
    "  let h = in.info.z;\n"
    "  let flags = in.info.w;\n"
    "  let px = u32(in.pos.x);\n"
    "  let py = u32(in.pos.y);\n"
    "  let mh = params.pad0 & 0xffu;\n"
    "  let mv = (params.pad0 >> 8u) & 0xffu;\n"
    "  var lx = u32(floor(in.uv.x));\n"
    "  var ly = u32(floor(in.uv.y));\n"
    "  if (mh > 1u) {\n"
    "    let off = px % mh;\n"
    "    if (lx < off) { discard; }\n"
    "    lx -= off;\n"
    "    if (lx >= w) { discard; }\n"
    "  } else {\n"
    "    lx = min(lx, w - 1u);\n"
    "  }\n"
    "  if (mv > 1u) {\n"
    "    let off = py % mv;\n"
    "    if (ly < off) { discard; }\n"
    "    ly -= off;\n"
    "    if (ly >= h) { discard; }\n"
    "  } else {\n"
    "    ly = min(ly, h - 1u);\n"
    "  }\n"
    "  if ((flags & 1u) != 0u) { lx = w - 1u - lx; }\n"
    "  if ((flags & 2u) != 0u) { ly = h - 1u - ly; }\n"
    "  let tile = tile_base + (ly / 8u) * (w / 8u) + (lx / 8u);\n"
    "  let tx = lx & 7u;\n"
    "  let ty = ly & 7u;\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ty * 8u + tx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ty * 4u + (tx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (tx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((flags >> 8u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  let src = bgr555_rgba(palette_entry(pal_idx));\n"
    "  let dst = textureLoad(dst_tex, vec2i(i32(in.pos.x), i32(in.pos.y)), 0);\n"
    "  let sr = to8(src.r);\n"
    "  let sg = to8(src.g);\n"
    "  let sb = to8(src.b);\n"
    "  let dr = to8(dst.r);\n"
    "  let dg = to8(dst.g);\n"
    "  let db = to8(dst.b);\n"
    "  var r: u32;\n"
    "  var g: u32;\n"
    "  var b: u32;\n"
    "  if ((flags & 0x10000u) != 0u && blend_params.force_alpha_blend != 0u) {\n"
    "    r = (sr + dr + 1u) / 2u;\n"
    "    g = (sg + dg + 1u) / 2u;\n"
    "    b = (sb + db + 1u) / 2u;\n"
    "  } else {\n"
    "    r = blend_channel(sr, dr);\n"
    "    g = blend_channel(sg, dg);\n"
    "    b = blend_channel(sb, db);\n"
    "  }\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n";

static const char *const DUST_GPU_OBJ_AFFINE_BLEND_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) @interpolate(flat) info: vec4u,\n"
    "  @location(1) @interpolate(flat) matv: vec4i,\n"
    "  @location(2) @interpolate(flat) center: vec2i,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @builtin(vertex_index) vi: u32,\n"
    "  @location(0) rect: vec4f,\n"
    "  @location(1) info: vec4u,\n"
    "  @location(2) matv: vec4i,\n"
    "  @location(3) center: vec2i\n"
    ") -> VOut {\n"
    "  var corners = array<vec2f, 6>(\n"
    "    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),\n"
    "    vec2f(1.0, 0.0), vec2f(1.0, 1.0), vec2f(0.0, 1.0));\n"
    "  let c = corners[vi];\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(mix(rect.x, rect.z, c.x), mix(rect.y, rect.w, c.y), 0.0, 1.0);\n"
    "  out.info = info;\n"
    "  out.matv = matv;\n"
    "  out.center = center;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  bpp8: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "struct BlendParams {\n"
    "  eva: u32,\n"
    "  evb: u32,\n"
    "  force_alpha_blend: u32,\n"
    "  pad: u32,\n"
    "};\n"
    "@group(0) @binding(0) var<storage, read> tile_data: array<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "@group(0) @binding(3) var dst_tex: texture_2d<f32>;\n"
    "@group(0) @binding(4) var<uniform> blend_params: BlendParams;\n"
    "fn tile_byte(off: u32) -> u32 {\n"
    "  return (tile_data[off >> 2u] >> ((off & 3u) * 8u)) & 0xffu;\n"
    "}\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn to8(v: f32) -> u32 {\n"
    "  return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);\n"
    "}\n"
    "fn blend_channel(s: u32, d: u32) -> u32 {\n"
    "  return min((s * blend_params.eva + d * blend_params.evb) / 16u, 255u);\n"
    "}\n"
    "fn floor_div256(v: i32) -> i32 {\n"
    "  if (v >= 0) { return v / 256; }\n"
    "  return -(((-v) + 255) / 256);\n"
    "}\n"
    "fn mosaic_coord(p: u32, packed: u32, shift: u32) -> u32 {\n"
    "  let sz = (packed >> shift) & 0xffu;\n"
    "  if (sz <= 1u) { return p; }\n"
    "  return p - (p % sz);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let tile_base = in.info.x;\n"
    "  let w = in.info.y;\n"
    "  let h = in.info.z;\n"
    "  let flags = in.info.w;\n"
    "  let px = i32(mosaic_coord(u32(in.pos.x), params.pad0, 0u));\n"
    "  let py = i32(mosaic_coord(u32(in.pos.y), params.pad0, 8u));\n"
    "  let dx = px - in.center.x;\n"
    "  let dy = py - in.center.y;\n"
    "  let lx_f = in.matv.x * dx + in.matv.y * dy + i32(w / 2u) * 256;\n"
    "  let ly_f = in.matv.z * dx + in.matv.w * dy + i32(h / 2u) * 256;\n"
    "  var lx = floor_div256(lx_f);\n"
    "  var ly = floor_div256(ly_f);\n"
    "  let wi = i32(w);\n"
    "  let hi = i32(h);\n"
    "  if (lx < 0 || lx >= wi || ly < 0 || ly >= hi) { discard; }\n"
    "  if ((flags & 1u) != 0u) { lx = wi - 1 - lx; }\n"
    "  if ((flags & 2u) != 0u) { ly = hi - 1 - ly; }\n"
    "  let ux = u32(lx);\n"
    "  let uy = u32(ly);\n"
    "  let tile = tile_base + (uy / 8u) * (w / 8u) + (ux / 8u);\n"
    "  let tx = ux & 7u;\n"
    "  let ty = uy & 7u;\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = tile_byte(tile * 64u + ty * 8u + tx);\n"
    "  } else {\n"
    "    let b = tile_byte(tile * 32u + ty * 4u + (tx >> 1u));\n"
    "    idx = select(b & 0xfu, b >> 4u, (tx & 1u) != 0u);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = ((flags >> 8u) & 15u) * 16u + idx;\n"
    "  }\n"
    "  let src = bgr555_rgba(palette_entry(pal_idx));\n"
    "  let dst = textureLoad(dst_tex, vec2i(i32(in.pos.x), i32(in.pos.y)), 0);\n"
    "  let sr = to8(src.r);\n"
    "  let sg = to8(src.g);\n"
    "  let sb = to8(src.b);\n"
    "  let dr = to8(dst.r);\n"
    "  let dg = to8(dst.g);\n"
    "  let db = to8(dst.b);\n"
    "  var r: u32;\n"
    "  var g: u32;\n"
    "  var b: u32;\n"
    "  if ((flags & 0x10000u) != 0u && blend_params.force_alpha_blend != 0u) {\n"
    "    r = (sr + dr + 1u) / 2u;\n"
    "    g = (sg + dg + 1u) / 2u;\n"
    "    b = (sb + db + 1u) / 2u;\n"
    "  } else {\n"
    "    r = blend_channel(sr, dr);\n"
    "    g = blend_channel(sg, dg);\n"
    "    b = blend_channel(sb, db);\n"
    "  }\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n";

static const char *const DUST_GPU_GEOM_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f\n"
    ") -> VOut {\n"
    "  var out: VOut;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  return out;\n"
    "}\n"
    "@group(0) @binding(0) var tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var samp: sampler;\n"
    "@fragment fn fs_solid(in: VOut) -> @location(0) vec4f {\n"
    "  return in.color;\n"
    "}\n"
    "@fragment fn fs_textured(in: VOut) -> @location(0) vec4f {\n"
    "  return in.color * textureSample(tex, samp, in.uv);\n"
    "}\n"
    "struct VEdge {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "  @location(2) @interpolate(flat) id: u32,\n"
    "};\n"
    "struct FEdge {\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) id: u32,\n"
    "  @location(2) depth: f32,\n"
    "};\n"
    "@vertex fn vs_edge(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f,\n"
    "  @location(3) id: u32\n"
    ") -> VEdge {\n"
    "  var out: VEdge;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  out.id = id;\n"
    "  return out;\n"
    "}\n"
    "@fragment fn fs_solid_edge(in: VEdge) -> FEdge {\n"
    "  var out: FEdge;\n"
    "  out.color = in.color;\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n"
    "@fragment fn fs_textured_edge(in: VEdge) -> FEdge {\n"
    "  var out: FEdge;\n"
    "  out.color = in.color * textureSample(tex, samp, in.uv);\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_GEOM_FOG_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f\n"
    ") -> VOut {\n"
    "  var out: VOut;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  return out;\n"
    "}\n"
    "struct Fog {\n"
    "  color: vec4f,\n"
    "  range: vec4f,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var samp: sampler;\n"
    "@group(0) @binding(2) var<uniform> fog: Fog;\n"
    "fn apply_fog(c: vec4f, depth: f32) -> vec4f {\n"
    "  if (fog.color.a <= 0.0) { return c; }\n"
    "  let t = clamp((depth - fog.range.x) / (fog.range.y - fog.range.x), 0.0, 1.0) * fog.color.a;\n"
    "  return vec4f(mix(c.rgb, fog.color.rgb, t), c.a);\n"
    "}\n"
    "@fragment fn fs_solid(in: VOut) -> @location(0) vec4f {\n"
    "  return apply_fog(in.color, in.pos.z);\n"
    "}\n"
    "@fragment fn fs_textured(in: VOut) -> @location(0) vec4f {\n"
    "  return apply_fog(in.color * textureSample(tex, samp, in.uv), in.pos.z);\n"
    "}\n";

static const char *const DUST_GPU_GEOM_PAL_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f\n"
    ") -> VOut {\n"
    "  var out: VOut;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  width: u32,\n"
    "  height: u32,\n"
    "  bpp8: u32,\n"
    "  bank: u32,\n"
    "  wrap: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn wrap_coord(v: i32, size: i32) -> i32 {\n"
    "  return ((v % size) + size) % size;\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let w = i32(params.width);\n"
    "  let h = i32(params.height);\n"
    "  let rx = i32(floor(in.uv.x * f32(w)));\n"
    "  let ry = i32(floor(in.uv.y * f32(h)));\n"
    "  var ix: i32;\n"
    "  var iy: i32;\n"
    "  if (params.wrap != 0u) {\n"
    "    ix = wrap_coord(rx, w);\n"
    "    iy = wrap_coord(ry, h);\n"
    "  } else {\n"
    "    ix = clamp(rx, 0, w - 1);\n"
    "    iy = clamp(ry, 0, h - 1);\n"
    "  }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = textureLoad(tex, vec2i(ix, iy), 0).x;\n"
    "  } else {\n"
    "    let b = textureLoad(tex, vec2i(ix >> 1, iy), 0).x;\n"
    "    idx = select(b & 0xfu, b >> 4u, (ix & 1) != 0);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = params.bank * 16u + idx;\n"
    "  }\n"
    "  return in.color * bgr555_rgba(palette_entry(pal_idx));\n"
    "}\n"
    "struct VEdge {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "  @location(2) @interpolate(flat) id: u32,\n"
    "};\n"
    "struct FEdge {\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) id: u32,\n"
    "  @location(2) depth: f32,\n"
    "};\n"
    "@vertex fn vs_edge(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f,\n"
    "  @location(3) id: u32\n"
    ") -> VEdge {\n"
    "  var out: VEdge;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  out.id = id;\n"
    "  return out;\n"
    "}\n"
    "@fragment fn fs_edge(in: VEdge) -> FEdge {\n"
    "  let w = i32(params.width);\n"
    "  let h = i32(params.height);\n"
    "  let rx = i32(floor(in.uv.x * f32(w)));\n"
    "  let ry = i32(floor(in.uv.y * f32(h)));\n"
    "  var ix: i32;\n"
    "  var iy: i32;\n"
    "  if (params.wrap != 0u) {\n"
    "    ix = wrap_coord(rx, w);\n"
    "    iy = wrap_coord(ry, h);\n"
    "  } else {\n"
    "    ix = clamp(rx, 0, w - 1);\n"
    "    iy = clamp(ry, 0, h - 1);\n"
    "  }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = textureLoad(tex, vec2i(ix, iy), 0).x;\n"
    "  } else {\n"
    "    let b = textureLoad(tex, vec2i(ix >> 1, iy), 0).x;\n"
    "    idx = select(b & 0xfu, b >> 4u, (ix & 1) != 0);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = params.bank * 16u + idx;\n"
    "  }\n"
    "  var out: FEdge;\n"
    "  out.color = in.color * bgr555_rgba(palette_entry(pal_idx));\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_GEOM_PAL_FOG_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "};\n"
    "@vertex fn vs(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f\n"
    ") -> VOut {\n"
    "  var out: VOut;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  return out;\n"
    "}\n"
    "struct Params {\n"
    "  width: u32,\n"
    "  height: u32,\n"
    "  bpp8: u32,\n"
    "  bank: u32,\n"
    "  wrap: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "struct Fog {\n"
    "  color: vec4f,\n"
    "  range: vec4f,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "@group(0) @binding(3) var<uniform> fog: Fog;\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn wrap_coord(v: i32, size: i32) -> i32 {\n"
    "  return ((v % size) + size) % size;\n"
    "}\n"
    "fn apply_fog(c: vec4f, depth: f32) -> vec4f {\n"
    "  if (fog.color.a <= 0.0) { return c; }\n"
    "  let t = clamp((depth - fog.range.x) / (fog.range.y - fog.range.x), 0.0, 1.0) * fog.color.a;\n"
    "  return vec4f(mix(c.rgb, fog.color.rgb, t), c.a);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let w = i32(params.width);\n"
    "  let h = i32(params.height);\n"
    "  let rx = i32(floor(in.uv.x * f32(w)));\n"
    "  let ry = i32(floor(in.uv.y * f32(h)));\n"
    "  var ix: i32;\n"
    "  var iy: i32;\n"
    "  if (params.wrap != 0u) {\n"
    "    ix = wrap_coord(rx, w);\n"
    "    iy = wrap_coord(ry, h);\n"
    "  } else {\n"
    "    ix = clamp(rx, 0, w - 1);\n"
    "    iy = clamp(ry, 0, h - 1);\n"
    "  }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = textureLoad(tex, vec2i(ix, iy), 0).x;\n"
    "  } else {\n"
    "    let b = textureLoad(tex, vec2i(ix >> 1, iy), 0).x;\n"
    "    idx = select(b & 0xfu, b >> 4u, (ix & 1) != 0);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = params.bank * 16u + idx;\n"
    "  }\n"
    "  return apply_fog(in.color * bgr555_rgba(palette_entry(pal_idx)), in.pos.z);\n"
    "}\n";

static const char *const DUST_GPU_GEOM_FOG_EDGE_WGSL =
    "struct VEdge {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "  @location(2) @interpolate(flat) id: u32,\n"
    "};\n"
    "struct FEdge {\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) id: u32,\n"
    "  @location(2) depth: f32,\n"
    "};\n"
    "struct Fog {\n"
    "  color: vec4f,\n"
    "  range: vec4f,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var samp: sampler;\n"
    "@group(0) @binding(2) var<uniform> fog: Fog;\n"
    "@vertex fn vs_edge(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f,\n"
    "  @location(3) id: u32\n"
    ") -> VEdge {\n"
    "  var out: VEdge;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  out.id = id;\n"
    "  return out;\n"
    "}\n"
    "fn apply_fog(c: vec4f, depth: f32) -> vec4f {\n"
    "  if (fog.color.a <= 0.0) { return c; }\n"
    "  let t = clamp((depth - fog.range.x) / (fog.range.y - fog.range.x), 0.0, 1.0) * fog.color.a;\n"
    "  return vec4f(mix(c.rgb, fog.color.rgb, t), c.a);\n"
    "}\n"
    "@fragment fn fs_solid_edge(in: VEdge) -> FEdge {\n"
    "  var out: FEdge;\n"
    "  out.color = apply_fog(in.color, in.pos.z);\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n"
    "@fragment fn fs_textured_edge(in: VEdge) -> FEdge {\n"
    "  var out: FEdge;\n"
    "  out.color = apply_fog(in.color * textureSample(tex, samp, in.uv), in.pos.z);\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_GEOM_PAL_FOG_EDGE_WGSL =
    "struct VEdge {\n"
    "  @builtin(position) pos: vec4f,\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) uv: vec2f,\n"
    "  @location(2) @interpolate(flat) id: u32,\n"
    "};\n"
    "struct FEdge {\n"
    "  @location(0) color: vec4f,\n"
    "  @location(1) id: u32,\n"
    "  @location(2) depth: f32,\n"
    "};\n"
    "struct Params {\n"
    "  width: u32,\n"
    "  height: u32,\n"
    "  bpp8: u32,\n"
    "  bank: u32,\n"
    "  wrap: u32,\n"
    "  pad0: u32,\n"
    "  pad1: u32,\n"
    "  pad2: u32,\n"
    "};\n"
    "struct Fog {\n"
    "  color: vec4f,\n"
    "  range: vec4f,\n"
    "};\n"
    "@group(0) @binding(0) var tex: texture_2d<u32>;\n"
    "@group(0) @binding(1) var<storage, read> palette: array<u32>;\n"
    "@group(0) @binding(2) var<uniform> params: Params;\n"
    "@group(0) @binding(3) var<uniform> fog: Fog;\n"
    "fn palette_entry(idx: u32) -> u32 {\n"
    "  let w = palette[idx >> 1u];\n"
    "  return select(w & 0xffffu, w >> 16u, (idx & 1u) != 0u);\n"
    "}\n"
    "fn bgr555_rgba(c: u32) -> vec4f {\n"
    "  let r5 = c & 31u;\n"
    "  let g5 = (c >> 5u) & 31u;\n"
    "  let b5 = (c >> 10u) & 31u;\n"
    "  let r = (r5 << 3u) | (r5 >> 2u);\n"
    "  let g = (g5 << 3u) | (g5 >> 2u);\n"
    "  let b = (b5 << 3u) | (b5 >> 2u);\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, 1.0);\n"
    "}\n"
    "fn wrap_coord(v: i32, size: i32) -> i32 {\n"
    "  return ((v % size) + size) % size;\n"
    "}\n"
    "fn apply_fog(c: vec4f, depth: f32) -> vec4f {\n"
    "  if (fog.color.a <= 0.0) { return c; }\n"
    "  let t = clamp((depth - fog.range.x) / (fog.range.y - fog.range.x), 0.0, 1.0) * fog.color.a;\n"
    "  return vec4f(mix(c.rgb, fog.color.rgb, t), c.a);\n"
    "}\n"
    "@vertex fn vs_edge(\n"
    "  @location(0) pos: vec4f,\n"
    "  @location(1) color: vec4f,\n"
    "  @location(2) uv: vec2f,\n"
    "  @location(3) id: u32\n"
    ") -> VEdge {\n"
    "  var out: VEdge;\n"
    "  out.pos = pos;\n"
    "  out.color = color;\n"
    "  out.uv = uv;\n"
    "  out.id = id;\n"
    "  return out;\n"
    "}\n"
    "@fragment fn fs_edge(in: VEdge) -> FEdge {\n"
    "  let w = i32(params.width);\n"
    "  let h = i32(params.height);\n"
    "  let rx = i32(floor(in.uv.x * f32(w)));\n"
    "  let ry = i32(floor(in.uv.y * f32(h)));\n"
    "  var ix: i32;\n"
    "  var iy: i32;\n"
    "  if (params.wrap != 0u) {\n"
    "    ix = wrap_coord(rx, w);\n"
    "    iy = wrap_coord(ry, h);\n"
    "  } else {\n"
    "    ix = clamp(rx, 0, w - 1);\n"
    "    iy = clamp(ry, 0, h - 1);\n"
    "  }\n"
    "  var idx: u32;\n"
    "  if (params.bpp8 != 0u) {\n"
    "    idx = textureLoad(tex, vec2i(ix, iy), 0).x;\n"
    "  } else {\n"
    "    let b = textureLoad(tex, vec2i(ix >> 1, iy), 0).x;\n"
    "    idx = select(b & 0xfu, b >> 4u, (ix & 1) != 0);\n"
    "  }\n"
    "  if (idx == 0u) { discard; }\n"
    "  var pal_idx = idx;\n"
    "  if (params.bpp8 == 0u) {\n"
    "    pal_idx = params.bank * 16u + idx;\n"
    "  }\n"
    "  var out: FEdge;\n"
    "  out.color = apply_fog(in.color * bgr555_rgba(palette_entry(pal_idx)), in.pos.z);\n"
    "  out.id = in.id;\n"
    "  out.depth = in.pos.z;\n"
    "  return out;\n"
    "}\n";

static const char *const DUST_GPU_EDGE_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct EdgeParams {\n"
    "  color: vec4f,\n"
    "  depth_threshold: f32,\n"
    "  width: u32,\n"
    "  height: u32,\n"
    "  enabled: u32,\n"
    "};\n"
    "@group(0) @binding(0) var color_tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var id_tex: texture_2d<u32>;\n"
    "@group(0) @binding(2) var depth_tex: texture_2d<f32>;\n"
    "@group(0) @binding(3) var<uniform> params: EdgeParams;\n"
    "fn differs(np: vec2i, cid: u32, cd: f32) -> bool {\n"
    "  let nid = textureLoad(id_tex, np, 0).x;\n"
    "  if (nid == 0u || nid != cid) { return true; }\n"
    "  let nd = textureLoad(depth_tex, np, 0).x;\n"
    "  return abs(nd - cd) > params.depth_threshold;\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let p = vec2i(i32(in.pos.x), i32(in.pos.y));\n"
    "  let base = textureLoad(color_tex, p, 0);\n"
    "  let cid = textureLoad(id_tex, p, 0).x;\n"
    "  if (params.enabled == 0u || cid == 0u) { return base; }\n"
    "  let cd = textureLoad(depth_tex, p, 0).x;\n"
    "  let iw = i32(params.width);\n"
    "  let ih = i32(params.height);\n"
    "  var diff = 0u;\n"
    "  if (p.x > 0 && differs(vec2i(p.x - 1, p.y), cid, cd)) { diff = diff + 1u; }\n"
    "  if (p.x + 1 < iw && differs(vec2i(p.x + 1, p.y), cid, cd)) { diff = diff + 1u; }\n"
    "  if (p.y > 0 && differs(vec2i(p.x, p.y - 1), cid, cd)) { diff = diff + 1u; }\n"
    "  if (p.y + 1 < ih && differs(vec2i(p.x, p.y + 1), cid, cd)) { diff = diff + 1u; }\n"
    "  if (diff == 0u) { return base; }\n"
    "  let coverage = f32(diff) * 0.25;\n"
    "  let eff = clamp(params.color.a * coverage, 0.0, 1.0);\n"
    "  let rgb = mix(base.rgb, params.color.rgb, eff);\n"
    "  let a = base.a + eff * (1.0 - base.a);\n"
    "  return vec4f(rgb, a);\n"
    "}\n";

static const char *const DUST_GPU_BRIGHTNESS_WGSL =
    "struct VOut {\n"
    "  @builtin(position) pos: vec4f,\n"
    "};\n"
    "@vertex fn vs(@builtin(vertex_index) vi: u32) -> VOut {\n"
    "  var pos = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));\n"
    "  var out: VOut;\n"
    "  out.pos = vec4f(pos[vi], 0.0, 1.0);\n"
    "  return out;\n"
    "}\n"
    "struct BrightParams {\n"
    "  mode: u32,\n"
    "  evy: u32,\n"
    "  width: u32,\n"
    "  height: u32,\n"
    "};\n"
    "@group(0) @binding(0) var src_tex: texture_2d<f32>;\n"
    "@group(0) @binding(1) var<uniform> params: BrightParams;\n"
    "fn adjust(c: u32) -> u32 {\n"
    "  if (params.mode == 1u) {\n"
    "    return c + ((255u - c) * params.evy) / 16u;\n"
    "  }\n"
    "  if (params.mode == 2u) {\n"
    "    return c - (c * params.evy) / 16u;\n"
    "  }\n"
    "  return c;\n"
    "}\n"
    "fn to8(v: f32) -> u32 {\n"
    "  return u32(clamp(v, 0.0, 1.0) * 255.0 + 0.5);\n"
    "}\n"
    "@fragment fn fs(in: VOut) -> @location(0) vec4f {\n"
    "  let p = vec2i(i32(in.pos.x), i32(in.pos.y));\n"
    "  let t = textureLoad(src_tex, p, 0);\n"
    "  let r = adjust(to8(t.r));\n"
    "  let g = adjust(to8(t.g));\n"
    "  let b = adjust(to8(t.b));\n"
    "  return vec4f(f32(r) / 255.0, f32(g) / 255.0, f32(b) / 255.0, t.a);\n"
    "}\n";

static struct dust_gpu_context *ctx_from_handle(dust_gpu_handle h) {
    struct dust_gpu_context *ctx = (struct dust_gpu_context *)(uintptr_t)h;
    if (!ctx || ctx->magic != DUST_GPU_MAGIC) return NULL;
    return ctx;
}

static WGPUStringView sv(const char *s) {
    return (WGPUStringView){ .data = s, .length = s ? strlen(s) : 0 };
}

static void copy_message(char *dst, size_t cap, WGPUStringView msg) {
    if (!dst || cap == 0) return;
    size_t n = msg.data ? msg.length : 0;
    if (n >= cap) n = cap - 1;
    if (n > 0) memcpy(dst, msg.data, n);
    dst[n] = '\0';
}

static void set_error(struct dust_gpu_context *ctx, const char *msg) {
    if (!ctx) return;
    snprintf(ctx->error, sizeof(ctx->error), "%s", msg ? msg : "unknown error");
}

typedef struct {
    WGPUAdapter adapter;
    WGPURequestAdapterStatus status;
    bool done;
    char message[256];
} AdapterWait;

static void on_adapter(
    WGPURequestAdapterStatus status, WGPUAdapter adapter,
    WGPUStringView message, void *userdata1, void *userdata2
) {
    (void)userdata2;
    AdapterWait *w = (AdapterWait *)userdata1;
    w->status = status;
    w->adapter = adapter;
    copy_message(w->message, sizeof(w->message), message);
    w->done = true;
}

typedef struct {
    WGPUDevice device;
    WGPURequestDeviceStatus status;
    bool done;
    char message[256];
} DeviceWait;

static void on_device(
    WGPURequestDeviceStatus status, WGPUDevice device,
    WGPUStringView message, void *userdata1, void *userdata2
) {
    (void)userdata2;
    DeviceWait *w = (DeviceWait *)userdata1;
    w->status = status;
    w->device = device;
    copy_message(w->message, sizeof(w->message), message);
    w->done = true;
}

typedef struct {
    WGPUMapAsyncStatus status;
    bool done;
    char message[256];
} MapWait;

static void on_map(
    WGPUMapAsyncStatus status, WGPUStringView message,
    void *userdata1, void *userdata2
) {
    (void)userdata2;
    MapWait *w = (MapWait *)userdata1;
    w->status = status;
    copy_message(w->message, sizeof(w->message), message);
    w->done = true;
}

static void on_uncaptured_error(
    WGPUDevice const *device, WGPUErrorType type,
    WGPUStringView message, void *userdata1, void *userdata2
) {
    (void)device;
    (void)userdata1;
    (void)userdata2;
    char msg[256];
    copy_message(msg, sizeof(msg), message);
    fprintf(stderr, "dust_gpu: uncaptured error %d: %s\n", (int)type, msg);
}

static void sleep_one_ms(void) {
    struct timespec ts = { .tv_sec = 0, .tv_nsec = 1000000L };
    nanosleep(&ts, NULL);
}

static bool wait_events(WGPUInstance instance, bool *done) {
    for (int i = 0; i < 2000 && !*done; i++) {
        wgpuInstanceProcessEvents(instance);
        if (!*done) sleep_one_ms();
    }
    return *done;
}

static WGPUTextureFormat texture_format_for(dust_gpu_pixel_format format) {
    return format == DUST_GPU_PIXEL_BGRA8
        ? WGPUTextureFormat_BGRA8Unorm
        : WGPUTextureFormat_RGBA8Unorm;
}

static bool valid_format(dust_gpu_pixel_format format) {
    return format == DUST_GPU_PIXEL_RGBA8 || format == DUST_GPU_PIXEL_BGRA8;
}

static bool image_dims_in_range(uint32_t width, uint32_t height) {
    if (width == 0u || height == 0u ||
        width > DUST_GPU_MAX_IMAGE_DIM || height > DUST_GPU_MAX_IMAGE_DIM) {
        return false;
    }
    uint64_t pixels = (uint64_t)width * (uint64_t)height;
    return pixels <= DUST_GPU_MAX_IMAGE_BYTES / 4u &&
           pixels <= (uint64_t)SIZE_MAX / 4u;
}

static bool valid_cull_mode(uint32_t cull_mode) {
    return cull_mode <= (uint32_t)DUST_GPU_CULL_FRONT;
}

static WGPUCullMode cull_mode_for(uint32_t cull_mode) {
    switch ((dust_gpu_cull_mode)cull_mode) {
        case DUST_GPU_CULL_BACK: return WGPUCullMode_Back;
        case DUST_GPU_CULL_FRONT: return WGPUCullMode_Front;
        case DUST_GPU_CULL_NONE:
        default: return WGPUCullMode_None;
    }
}

static WGPUTexture create_texture(
    struct dust_gpu_context *ctx, uint32_t width, uint32_t height,
    WGPUTextureFormat format, WGPUTextureUsage usage
) {
    WGPUTextureDescriptor desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    desc.usage = usage;
    desc.dimension = WGPUTextureDimension_2D;
    desc.size = (WGPUExtent3D){ .width = width, .height = height, .depthOrArrayLayers = 1 };
    desc.format = format;
    desc.mipLevelCount = 1;
    desc.sampleCount = 1;
    return wgpuDeviceCreateTexture(ctx->device, &desc);
}

static WGPUShaderModule create_shader(struct dust_gpu_context *ctx, const char *wgsl_code) {
    WGPUShaderSourceWGSL wgsl = WGPU_SHADER_SOURCE_WGSL_INIT;
    wgsl.chain.sType = WGPUSType_ShaderSourceWGSL;
    wgsl.code = sv(wgsl_code);
    WGPUShaderModuleDescriptor desc = WGPU_SHADER_MODULE_DESCRIPTOR_INIT;
    desc.nextInChain = &wgsl.chain;
    return wgpuDeviceCreateShaderModule(ctx->device, &desc);
}

static WGPURenderPipeline create_quad_pipeline(
    WGPUDevice device, WGPUShaderModule shader,
    WGPUPipelineLayout layout, WGPUTextureFormat format
) {
    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv("fs");
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = WGPUCullMode_None;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static WGPURenderPipeline create_tile_pipeline(
    WGPUDevice device, WGPUShaderModule shader,
    WGPUPipelineLayout layout, WGPUTextureFormat format
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;
    target.blend = &blend;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv("fs");
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPUVertexAttribute attrs[2];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Float32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Instance;
    vertex_buffer.arrayStride = 32;
    vertex_buffer.attributeCount = 2;
    vertex_buffer.attributes = attrs;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = WGPUCullMode_None;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static bool create_layouts(
    struct dust_gpu_context *ctx, WGPUBindGroupLayout *out_bgl,
    WGPUPipelineLayout *out_layout, bool with_params
) {
    WGPUBindGroupLayoutEntry entries[3];
    size_t count = 0;

    entries[count] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[count].binding = 0;
    entries[count].visibility = WGPUShaderStage_Fragment;
    entries[count].texture.sampleType = WGPUTextureSampleType_Float;
    entries[count].texture.viewDimension = WGPUTextureViewDimension_2D;
    count++;

    entries[count] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[count].binding = 1;
    entries[count].visibility = WGPUShaderStage_Fragment;
    entries[count].sampler.type = WGPUSamplerBindingType_Filtering;
    count++;

    if (with_params) {
        entries[count] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
        entries[count].binding = 2;
        entries[count].visibility = WGPUShaderStage_Fragment;
        entries[count].buffer.type = WGPUBufferBindingType_Uniform;
        entries[count].buffer.minBindingSize = DUST_GPU_PARAM_SIZE;
        count++;
    }

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = count;
    bgl_desc.entries = entries;
    *out_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!*out_bgl) return false;

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = out_bgl;
    *out_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    return *out_layout != NULL;
}

static bool create_bg_layouts(
    struct dust_gpu_context *ctx, WGPUBindGroupLayout *out_bgl,
    WGPUPipelineLayout *out_layout, uint32_t param_size
) {
    WGPUBindGroupLayoutEntry entries[4];
    for (size_t i = 0; i < 4; i++) {
        entries[i] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
        entries[i].visibility = WGPUShaderStage_Fragment;
    }
    entries[0].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[3].buffer.type = WGPUBufferBindingType_Uniform;
    entries[3].buffer.minBindingSize = param_size;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 4;
    bgl_desc.entries = entries;
    *out_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!*out_bgl) return false;

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = out_bgl;
    *out_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    return *out_layout != NULL;
}

static bool create_obj_layouts(
    struct dust_gpu_context *ctx, WGPUBindGroupLayout *out_bgl,
    WGPUPipelineLayout *out_layout
) {
    WGPUBindGroupLayoutEntry entries[3];
    for (size_t i = 0; i < 3; i++) {
        entries[i] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
        entries[i].visibility = WGPUShaderStage_Fragment;
    }
    entries[0].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2].buffer.type = WGPUBufferBindingType_Uniform;
    entries[2].buffer.minBindingSize = DUST_GPU_OBJ_PARAM_SIZE;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 3;
    bgl_desc.entries = entries;
    *out_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!*out_bgl) return false;

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = out_bgl;
    *out_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    return *out_layout != NULL;
}

static bool create_bg_blend_layouts(
    struct dust_gpu_context *ctx, WGPUBindGroupLayout *out_bgl,
    WGPUPipelineLayout *out_layout, uint32_t param_size
) {
    WGPUBindGroupLayoutEntry entries[6];
    for (size_t i = 0; i < 6; i++) {
        entries[i] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
        entries[i].visibility = WGPUShaderStage_Fragment;
    }
    entries[0].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[3].buffer.type = WGPUBufferBindingType_Uniform;
    entries[3].buffer.minBindingSize = param_size;
    entries[4].texture.sampleType = WGPUTextureSampleType_Float;
    entries[4].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[5].buffer.type = WGPUBufferBindingType_Uniform;
    entries[5].buffer.minBindingSize = DUST_GPU_BLEND_PARAM_SIZE;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 6;
    bgl_desc.entries = entries;
    *out_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!*out_bgl) return false;

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = out_bgl;
    *out_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    return *out_layout != NULL;
}

static bool create_obj_blend_layouts(
    struct dust_gpu_context *ctx, WGPUBindGroupLayout *out_bgl,
    WGPUPipelineLayout *out_layout
) {
    WGPUBindGroupLayoutEntry entries[5];
    for (size_t i = 0; i < 5; i++) {
        entries[i] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
        entries[i].visibility = WGPUShaderStage_Fragment;
    }
    entries[0].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2].buffer.type = WGPUBufferBindingType_Uniform;
    entries[2].buffer.minBindingSize = DUST_GPU_OBJ_PARAM_SIZE;
    entries[3].texture.sampleType = WGPUTextureSampleType_Float;
    entries[3].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[4].buffer.type = WGPUBufferBindingType_Uniform;
    entries[4].buffer.minBindingSize = DUST_GPU_BLEND_PARAM_SIZE;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 5;
    bgl_desc.entries = entries;
    *out_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!*out_bgl) return false;

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = out_bgl;
    *out_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    return *out_layout != NULL;
}

static WGPURenderPipeline create_obj_pipeline(
    WGPUDevice device, WGPUShaderModule shader, WGPUPipelineLayout layout,
    WGPUTextureFormat format, bool alpha_blend
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv("fs");
    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;
    target.blend = alpha_blend ? &blend : NULL;
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPUVertexAttribute attrs[2];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Uint32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Instance;
    vertex_buffer.arrayStride = 32;
    vertex_buffer.attributeCount = 2;
    vertex_buffer.attributes = attrs;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = WGPUCullMode_None;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static WGPURenderPipeline create_obj_affine_pipeline(
    WGPUDevice device, WGPUShaderModule shader, WGPUPipelineLayout layout,
    WGPUTextureFormat format, bool alpha_blend
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv("fs");
    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;
    target.blend = alpha_blend ? &blend : NULL;
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPUVertexAttribute attrs[4];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Uint32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;
    attrs[2] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[2].format = WGPUVertexFormat_Sint32x4;
    attrs[2].offset = 32;
    attrs[2].shaderLocation = 2;
    attrs[3] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[3].format = WGPUVertexFormat_Sint32x2;
    attrs[3].offset = 48;
    attrs[3].shaderLocation = 3;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Instance;
    vertex_buffer.arrayStride = 64;
    vertex_buffer.attributeCount = 4;
    vertex_buffer.attributes = attrs;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = WGPUCullMode_None;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static bool create_geom_layouts(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry entries[2];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Float;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].sampler.type = WGPUSamplerBindingType_Filtering;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 2;
    bgl_desc.entries = entries;
    ctx->geom_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->geom_bgl) return false;

    WGPUPipelineLayoutDescriptor tex_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    tex_desc.bindGroupLayoutCount = 1;
    tex_desc.bindGroupLayouts = &ctx->geom_bgl;
    ctx->geom_layout_tex = wgpuDeviceCreatePipelineLayout(ctx->device, &tex_desc);
    if (!ctx->geom_layout_tex) return false;

    WGPUPipelineLayoutDescriptor solid_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    solid_desc.bindGroupLayoutCount = 0;
    solid_desc.bindGroupLayouts = NULL;
    ctx->geom_layout_solid = wgpuDeviceCreatePipelineLayout(ctx->device, &solid_desc);
    return ctx->geom_layout_solid != NULL;
}

static bool create_geom_fog_layouts(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry solid_entry =
        (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    solid_entry.binding = 2;
    solid_entry.visibility = WGPUShaderStage_Fragment;
    solid_entry.buffer.type = WGPUBufferBindingType_Uniform;
    WGPUBindGroupLayoutDescriptor solid_bgl_desc =
        WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    solid_bgl_desc.entryCount = 1;
    solid_bgl_desc.entries = &solid_entry;
    ctx->geom_fog_solid_bgl =
        wgpuDeviceCreateBindGroupLayout(ctx->device, &solid_bgl_desc);
    if (!ctx->geom_fog_solid_bgl) return false;

    WGPUBindGroupLayoutEntry entries[3];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Float;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].sampler.type = WGPUSamplerBindingType_Filtering;
    entries[2] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[2].binding = 2;
    entries[2].visibility = WGPUShaderStage_Fragment;
    entries[2].buffer.type = WGPUBufferBindingType_Uniform;
    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 3;
    bgl_desc.entries = entries;
    ctx->geom_fog_tex_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->geom_fog_tex_bgl) return false;

    WGPUPipelineLayoutDescriptor desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    desc.bindGroupLayoutCount = 1;
    desc.bindGroupLayouts = &ctx->geom_fog_solid_bgl;
    ctx->geom_fog_layout_solid = wgpuDeviceCreatePipelineLayout(ctx->device, &desc);
    if (!ctx->geom_fog_layout_solid) return false;
    desc.bindGroupLayouts = &ctx->geom_fog_tex_bgl;
    ctx->geom_fog_layout_tex = wgpuDeviceCreatePipelineLayout(ctx->device, &desc);
    return ctx->geom_fog_layout_tex != NULL;
}

static WGPURenderPipeline create_geom_pipeline(
    WGPUDevice device, WGPUShaderModule shader, WGPUPipelineLayout layout,
    WGPUTextureFormat format, bool textured, bool blend_enabled, uint32_t cull_mode
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;
    target.blend = blend_enabled ? &blend : NULL;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv(textured ? "fs_textured" : "fs_solid");
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPUVertexAttribute attrs[3];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Float32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;
    attrs[2] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[2].format = WGPUVertexFormat_Float32x2;
    attrs[2].offset = 32;
    attrs[2].shaderLocation = 2;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Vertex;
    vertex_buffer.arrayStride = 40;
    vertex_buffer.attributeCount = 3;
    vertex_buffer.attributes = attrs;

    WGPUDepthStencilState depth = WGPU_DEPTH_STENCIL_STATE_INIT;
    depth.format = WGPUTextureFormat_Depth32Float;
    depth.depthWriteEnabled = WGPUOptionalBool_True;
    depth.depthCompare = WGPUCompareFunction_Less;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = cull_mode_for(cull_mode);
    desc.depthStencil = &depth;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static WGPURenderPipeline create_geom_edge_pipeline(
    WGPUDevice device, WGPUShaderModule shader, WGPUPipelineLayout layout,
    WGPUTextureFormat format, const char *fs_entry, bool blend_enabled, uint32_t cull_mode
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUColorTargetState targets[3];
    targets[0] = (WGPUColorTargetState)WGPU_COLOR_TARGET_STATE_INIT;
    targets[0].format = format;
    targets[0].blend = blend_enabled ? &blend : NULL;
    targets[1] = (WGPUColorTargetState)WGPU_COLOR_TARGET_STATE_INIT;
    targets[1].format = WGPUTextureFormat_R32Uint;
    targets[2] = (WGPUColorTargetState)WGPU_COLOR_TARGET_STATE_INIT;
    targets[2].format = WGPUTextureFormat_R32Float;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv(fs_entry);
    fragment.targetCount = 3;
    fragment.targets = targets;

    WGPUVertexAttribute attrs[4];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Float32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;
    attrs[2] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[2].format = WGPUVertexFormat_Float32x2;
    attrs[2].offset = 32;
    attrs[2].shaderLocation = 2;
    attrs[3] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[3].format = WGPUVertexFormat_Uint32;
    attrs[3].offset = 40;
    attrs[3].shaderLocation = 3;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Vertex;
    vertex_buffer.arrayStride = 44;
    vertex_buffer.attributeCount = 4;
    vertex_buffer.attributes = attrs;

    WGPUDepthStencilState depth = WGPU_DEPTH_STENCIL_STATE_INIT;
    depth.format = WGPUTextureFormat_Depth32Float;
    depth.depthWriteEnabled = WGPUOptionalBool_True;
    depth.depthCompare = WGPUCompareFunction_Less;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs_edge");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = cull_mode_for(cull_mode);
    desc.depthStencil = &depth;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

static bool create_edge_layouts(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry entries[4];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Float;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].texture.sampleType = WGPUTextureSampleType_Uint;
    entries[1].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[2] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[2].binding = 2;
    entries[2].visibility = WGPUShaderStage_Fragment;
    entries[2].texture.sampleType = WGPUTextureSampleType_UnfilterableFloat;
    entries[2].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[3] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[3].binding = 3;
    entries[3].visibility = WGPUShaderStage_Fragment;
    entries[3].buffer.type = WGPUBufferBindingType_Uniform;
    entries[3].buffer.minBindingSize = DUST_GPU_EDGE_PARAM_SIZE;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 4;
    bgl_desc.entries = entries;
    ctx->edge_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->edge_bgl) return false;

    WGPUPipelineLayoutDescriptor layout_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    layout_desc.bindGroupLayoutCount = 1;
    layout_desc.bindGroupLayouts = &ctx->edge_bgl;
    ctx->edge_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &layout_desc);
    return ctx->edge_layout != NULL;
}

static bool create_brightness_layouts(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry entries[2];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Float;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].buffer.type = WGPUBufferBindingType_Uniform;
    entries[1].buffer.minBindingSize = DUST_GPU_BRIGHTNESS_PARAM_SIZE;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 2;
    bgl_desc.entries = entries;
    ctx->brightness_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->brightness_bgl) return false;

    WGPUPipelineLayoutDescriptor layout_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    layout_desc.bindGroupLayoutCount = 1;
    layout_desc.bindGroupLayouts = &ctx->brightness_bgl;
    ctx->brightness_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &layout_desc);
    return ctx->brightness_layout != NULL;
}

static bool create_geom_pal_layout(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry entries[3];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Uint;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[2].binding = 2;
    entries[2].visibility = WGPUShaderStage_Fragment;
    entries[2].buffer.type = WGPUBufferBindingType_Uniform;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 3;
    bgl_desc.entries = entries;
    ctx->geom_pal_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->geom_pal_bgl) return false;

    WGPUPipelineLayoutDescriptor layout_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    layout_desc.bindGroupLayoutCount = 1;
    layout_desc.bindGroupLayouts = &ctx->geom_pal_bgl;
    ctx->geom_pal_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &layout_desc);
    return ctx->geom_pal_layout != NULL;
}

static bool create_geom_pal_fog_layout(struct dust_gpu_context *ctx) {
    WGPUBindGroupLayoutEntry entries[4];
    entries[0] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Uint;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].buffer.type = WGPUBufferBindingType_ReadOnlyStorage;
    entries[2] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[2].binding = 2;
    entries[2].visibility = WGPUShaderStage_Fragment;
    entries[2].buffer.type = WGPUBufferBindingType_Uniform;
    entries[3] = (WGPUBindGroupLayoutEntry)WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[3].binding = 3;
    entries[3].visibility = WGPUShaderStage_Fragment;
    entries[3].buffer.type = WGPUBufferBindingType_Uniform;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 4;
    bgl_desc.entries = entries;
    ctx->geom_pal_fog_bgl = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->geom_pal_fog_bgl) return false;

    WGPUPipelineLayoutDescriptor layout_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    layout_desc.bindGroupLayoutCount = 1;
    layout_desc.bindGroupLayouts = &ctx->geom_pal_fog_bgl;
    ctx->geom_pal_fog_layout =
        wgpuDeviceCreatePipelineLayout(ctx->device, &layout_desc);
    return ctx->geom_pal_fog_layout != NULL;
}

static bool fog_valid(const dust_gpu_fog *fog) {
    if (!(fog->alpha >= 0.0f && fog->alpha <= 1.0f)) return false;
    if (!isfinite(fog->near_depth) || !isfinite(fog->far_depth)) return false;
    return fog->far_depth > fog->near_depth;
}

static bool edge_valid(const dust_gpu_edge *edge) {
    if (edge->enabled > 1u) return false;
    if (!(edge->alpha >= 0.0f && edge->alpha <= 1.0f)) return false;
    return isfinite(edge->depth_threshold) && edge->depth_threshold >= 0.0f;
}

static void write_fog_uniform(struct dust_gpu_context *ctx, const dust_gpu_fog *fog) {
    float params[8] = { 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f };
    if (fog) {
        uint32_t c = fog->color_bgr555 & 0x7FFFu;
        uint32_t r5 = c & 31u;
        uint32_t g5 = (c >> 5u) & 31u;
        uint32_t b5 = (c >> 10u) & 31u;
        params[0] = (float)((r5 << 3u) | (r5 >> 2u)) / 255.0f;
        params[1] = (float)((g5 << 3u) | (g5 >> 2u)) / 255.0f;
        params[2] = (float)((b5 << 3u) | (b5 >> 2u)) / 255.0f;
        params[3] = fog->alpha;
        params[4] = fog->near_depth;
        params[5] = fog->far_depth;
    }
    wgpuQueueWriteBuffer(ctx->queue, ctx->geom_fog_params, 0, params, sizeof(params));
}

static WGPURenderPipeline create_geom_pal_pipeline(
    WGPUDevice device, WGPUShaderModule shader, WGPUPipelineLayout layout,
    WGPUTextureFormat format, bool blend_enabled, uint32_t cull_mode
) {
    WGPUBlendState blend = WGPU_BLEND_STATE_INIT;
    blend.color.operation = WGPUBlendOperation_Add;
    blend.color.srcFactor = WGPUBlendFactor_SrcAlpha;
    blend.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
    blend.alpha.operation = WGPUBlendOperation_Add;
    blend.alpha.srcFactor = WGPUBlendFactor_One;
    blend.alpha.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;

    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = format;
    target.blend = blend_enabled ? &blend : NULL;

    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = shader;
    fragment.entryPoint = sv("fs");
    fragment.targetCount = 1;
    fragment.targets = &target;

    WGPUVertexAttribute attrs[3];
    attrs[0] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[0].format = WGPUVertexFormat_Float32x4;
    attrs[0].offset = 0;
    attrs[0].shaderLocation = 0;
    attrs[1] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[1].format = WGPUVertexFormat_Float32x4;
    attrs[1].offset = 16;
    attrs[1].shaderLocation = 1;
    attrs[2] = (WGPUVertexAttribute)WGPU_VERTEX_ATTRIBUTE_INIT;
    attrs[2].format = WGPUVertexFormat_Float32x2;
    attrs[2].offset = 32;
    attrs[2].shaderLocation = 2;

    WGPUVertexBufferLayout vertex_buffer = WGPU_VERTEX_BUFFER_LAYOUT_INIT;
    vertex_buffer.stepMode = WGPUVertexStepMode_Vertex;
    vertex_buffer.arrayStride = 40;
    vertex_buffer.attributeCount = 3;
    vertex_buffer.attributes = attrs;

    WGPUDepthStencilState depth = WGPU_DEPTH_STENCIL_STATE_INIT;
    depth.format = WGPUTextureFormat_Depth32Float;
    depth.depthWriteEnabled = WGPUOptionalBool_True;
    depth.depthCompare = WGPUCompareFunction_Less;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    desc.layout = layout;
    desc.vertex.module = shader;
    desc.vertex.entryPoint = sv("vs");
    desc.vertex.bufferCount = 1;
    desc.vertex.buffers = &vertex_buffer;
    desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
    desc.primitive.frontFace = WGPUFrontFace_CCW;
    desc.primitive.cullMode = cull_mode_for(cull_mode);
    desc.depthStencil = &depth;
    desc.multisample.count = 1;
    desc.fragment = &fragment;
    return wgpuDeviceCreateRenderPipeline(device, &desc);
}

dust_gpu_handle dust_gpu_create(void) {
    struct dust_gpu_context *ctx = calloc(1, sizeof(*ctx));
    if (!ctx) return 0;

    WGPUInstanceExtras extras;
    memset(&extras, 0, sizeof(extras));
    extras.chain.sType = (WGPUSType)WGPUSType_InstanceExtras;
    extras.backends = WGPUInstanceBackend_All;
    extras.flags = WGPUInstanceFlag_Default |
                   WGPUInstanceFlag_AllowUnderlyingNoncompliantAdapter |
                   WGPUInstanceFlag_WithEnv;

    WGPUInstanceDescriptor instance_desc = WGPU_INSTANCE_DESCRIPTOR_INIT;
    instance_desc.nextInChain = &extras.chain;
    ctx->instance = wgpuCreateInstance(&instance_desc);
    if (!ctx->instance) {
        set_error(ctx, "failed to create WGPUInstance");
        goto fail;
    }

    WGPURequestAdapterOptions adapter_opts = WGPU_REQUEST_ADAPTER_OPTIONS_INIT;
    adapter_opts.backendType = WGPUBackendType_Undefined;
    adapter_opts.powerPreference = WGPUPowerPreference_HighPerformance;

    AdapterWait adapter_wait;
    memset(&adapter_wait, 0, sizeof(adapter_wait));
    WGPURequestAdapterCallbackInfo adapter_cb = WGPU_REQUEST_ADAPTER_CALLBACK_INFO_INIT;
    adapter_cb.mode = WGPUCallbackMode_AllowProcessEvents;
    adapter_cb.callback = on_adapter;
    adapter_cb.userdata1 = &adapter_wait;
    wgpuInstanceRequestAdapter(ctx->instance, &adapter_opts, adapter_cb);
    if (!wait_events(ctx->instance, &adapter_wait.done) || !adapter_wait.adapter) {
        set_error(ctx, adapter_wait.message[0] ? adapter_wait.message : "no WGPU adapter available");
        goto fail;
    }
    ctx->adapter = adapter_wait.adapter;

    WGPUDeviceDescriptor device_desc = WGPU_DEVICE_DESCRIPTOR_INIT;
    device_desc.uncapturedErrorCallbackInfo.callback = on_uncaptured_error;

    DeviceWait device_wait;
    memset(&device_wait, 0, sizeof(device_wait));
    WGPURequestDeviceCallbackInfo device_cb = WGPU_REQUEST_DEVICE_CALLBACK_INFO_INIT;
    device_cb.mode = WGPUCallbackMode_AllowProcessEvents;
    device_cb.callback = on_device;
    device_cb.userdata1 = &device_wait;
    wgpuAdapterRequestDevice(ctx->adapter, &device_desc, device_cb);
    if (!wait_events(ctx->instance, &device_wait.done) || !device_wait.device) {
        set_error(ctx, device_wait.message[0] ? device_wait.message : "failed to create WGPU device");
        goto fail;
    }
    ctx->device = device_wait.device;
    ctx->queue = wgpuDeviceGetQueue(ctx->device);
    if (!ctx->queue) {
        set_error(ctx, "failed to get WGPU queue");
        goto fail;
    }

    WGPUSamplerDescriptor sampler_desc = WGPU_SAMPLER_DESCRIPTOR_INIT;
    sampler_desc.addressModeU = WGPUAddressMode_ClampToEdge;
    sampler_desc.addressModeV = WGPUAddressMode_ClampToEdge;
    sampler_desc.addressModeW = WGPUAddressMode_ClampToEdge;
    sampler_desc.magFilter = WGPUFilterMode_Nearest;
    sampler_desc.minFilter = WGPUFilterMode_Nearest;
    sampler_desc.mipmapFilter = WGPUMipmapFilterMode_Nearest;
    ctx->sampler = wgpuDeviceCreateSampler(ctx->device, &sampler_desc);
    if (!ctx->sampler) {
        set_error(ctx, "failed to create sampler");
        goto fail;
    }

    WGPUBufferDescriptor params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    params_desc.size = DUST_GPU_PARAM_SIZE;
    ctx->quad_params = wgpuDeviceCreateBuffer(ctx->device, &params_desc);
    if (!ctx->quad_params) {
        set_error(ctx, "failed to create quad parameter buffer");
        goto fail;
    }
    params_desc.size = DUST_GPU_GEOM_PAL_PARAM_SIZE;
    ctx->geom_pal_params = wgpuDeviceCreateBuffer(ctx->device, &params_desc);
    if (!ctx->geom_pal_params) {
        set_error(ctx, "failed to create 3D paletted parameter buffer");
        goto fail;
    }
    params_desc.size = DUST_GPU_FOG_PARAM_SIZE;
    ctx->geom_fog_params = wgpuDeviceCreateBuffer(ctx->device, &params_desc);
    if (!ctx->geom_fog_params) {
        set_error(ctx, "failed to create 3D fog parameter buffer");
        goto fail;
    }

    ctx->quad_shader = create_shader(ctx, DUST_GPU_QUAD_WGSL);
    if (!ctx->quad_shader) {
        set_error(ctx, "failed to create quad WGSL shader module");
        goto fail;
    }
    if (!create_layouts(ctx, &ctx->quad_bgl, &ctx->quad_layout, true)) {
        set_error(ctx, "failed to create quad bind group/pipeline layout");
        goto fail;
    }
    ctx->quad_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->quad_shader, ctx->quad_layout, WGPUTextureFormat_RGBA8Unorm);
    ctx->quad_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->quad_shader, ctx->quad_layout, WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->quad_pipeline_rgba || !ctx->quad_pipeline_bgra) {
        set_error(ctx, "failed to create quad render pipelines");
        goto fail;
    }

    ctx->tile_shader = create_shader(ctx, DUST_GPU_TILE_WGSL);
    if (!ctx->tile_shader) {
        set_error(ctx, "failed to create tile WGSL shader module");
        goto fail;
    }
    if (!create_layouts(ctx, &ctx->tile_bgl, &ctx->tile_layout, false)) {
        set_error(ctx, "failed to create tile bind group/pipeline layout");
        goto fail;
    }
    ctx->tile_pipeline_rgba = create_tile_pipeline(
        ctx->device, ctx->tile_shader, ctx->tile_layout, WGPUTextureFormat_RGBA8Unorm);
    ctx->tile_pipeline_bgra = create_tile_pipeline(
        ctx->device, ctx->tile_shader, ctx->tile_layout, WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->tile_pipeline_rgba || !ctx->tile_pipeline_bgra) {
        set_error(ctx, "failed to create tile render pipelines");
        goto fail;
    }

    WGPUBufferDescriptor bg_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    bg_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    bg_params_desc.size = DUST_GPU_BG_PARAM_SIZE;
    ctx->bg_params = wgpuDeviceCreateBuffer(ctx->device, &bg_params_desc);
    if (!ctx->bg_params) {
        set_error(ctx, "failed to create bg parameter buffer");
        goto fail;
    }
    ctx->bg_shader = create_shader(ctx, DUST_GPU_BG_WGSL);
    if (!ctx->bg_shader) {
        set_error(ctx, "failed to create bg WGSL shader module");
        goto fail;
    }
    if (!create_bg_layouts(ctx, &ctx->bg_bgl, &ctx->bg_layout, DUST_GPU_BG_PARAM_SIZE)) {
        set_error(ctx, "failed to create bg bind group/pipeline layout");
        goto fail;
    }
    ctx->bg_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->bg_shader, ctx->bg_layout, WGPUTextureFormat_RGBA8Unorm);
    ctx->bg_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->bg_shader, ctx->bg_layout, WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->bg_pipeline_rgba || !ctx->bg_pipeline_bgra) {
        set_error(ctx, "failed to create bg render pipelines");
        goto fail;
    }

    WGPUBufferDescriptor affine_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    affine_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    affine_params_desc.size = DUST_GPU_AFFINE_PARAM_SIZE;
    ctx->affine_params = wgpuDeviceCreateBuffer(ctx->device, &affine_params_desc);
    if (!ctx->affine_params) {
        set_error(ctx, "failed to create affine parameter buffer");
        goto fail;
    }
    ctx->affine_shader = create_shader(ctx, DUST_GPU_AFFINE_WGSL);
    if (!ctx->affine_shader) {
        set_error(ctx, "failed to create affine WGSL shader module");
        goto fail;
    }
    if (!create_bg_layouts(ctx, &ctx->affine_bgl, &ctx->affine_layout, DUST_GPU_AFFINE_PARAM_SIZE)) {
        set_error(ctx, "failed to create affine bind group/pipeline layout");
        goto fail;
    }
    ctx->affine_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->affine_shader, ctx->affine_layout, WGPUTextureFormat_RGBA8Unorm);
    ctx->affine_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->affine_shader, ctx->affine_layout, WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->affine_pipeline_rgba || !ctx->affine_pipeline_bgra) {
        set_error(ctx, "failed to create affine render pipelines");
        goto fail;
    }

    WGPUBufferDescriptor obj_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    obj_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    obj_params_desc.size = DUST_GPU_OBJ_PARAM_SIZE;
    ctx->obj_params = wgpuDeviceCreateBuffer(ctx->device, &obj_params_desc);
    if (!ctx->obj_params) {
        set_error(ctx, "failed to create obj parameter buffer");
        goto fail;
    }
    ctx->obj_shader = create_shader(ctx, DUST_GPU_OBJ_WGSL);
    if (!ctx->obj_shader) {
        set_error(ctx, "failed to create obj WGSL shader module");
        goto fail;
    }
    if (!create_obj_layouts(ctx, &ctx->obj_bgl, &ctx->obj_layout)) {
        set_error(ctx, "failed to create obj bind group/pipeline layout");
        goto fail;
    }
    ctx->obj_pipeline_rgba = create_obj_pipeline(
        ctx->device, ctx->obj_shader, ctx->obj_layout,
        WGPUTextureFormat_RGBA8Unorm, true);
    ctx->obj_pipeline_bgra = create_obj_pipeline(
        ctx->device, ctx->obj_shader, ctx->obj_layout,
        WGPUTextureFormat_BGRA8Unorm, true);
    if (!ctx->obj_pipeline_rgba || !ctx->obj_pipeline_bgra) {
        set_error(ctx, "failed to create obj render pipelines");
        goto fail;
    }
    ctx->obj_affine_shader = create_shader(ctx, DUST_GPU_OBJ_AFFINE_WGSL);
    if (!ctx->obj_affine_shader) {
        set_error(ctx, "failed to create affine obj WGSL shader module");
        goto fail;
    }
    ctx->obj_affine_pipeline_rgba = create_obj_affine_pipeline(
        ctx->device, ctx->obj_affine_shader, ctx->obj_layout,
        WGPUTextureFormat_RGBA8Unorm, true);
    ctx->obj_affine_pipeline_bgra = create_obj_affine_pipeline(
        ctx->device, ctx->obj_affine_shader, ctx->obj_layout,
        WGPUTextureFormat_BGRA8Unorm, true);
    if (!ctx->obj_affine_pipeline_rgba || !ctx->obj_affine_pipeline_bgra) {
        set_error(ctx, "failed to create affine obj render pipelines");
        goto fail;
    }

    ctx->geom_shader = create_shader(ctx, DUST_GPU_GEOM_WGSL);
    if (!ctx->geom_shader) {
        set_error(ctx, "failed to create 3D geometry WGSL shader module");
        goto fail;
    }
    if (!create_geom_layouts(ctx)) {
        set_error(ctx, "failed to create 3D geometry bind group/pipeline layouts");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            WGPUPipelineLayout layout = t ? ctx->geom_layout_tex : ctx->geom_layout_solid;
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    WGPUTextureFormat format = f
                        ? WGPUTextureFormat_BGRA8Unorm
                        : WGPUTextureFormat_RGBA8Unorm;
                    ctx->geom_pipeline[cu][t][b][f] = create_geom_pipeline(
                        ctx->device, ctx->geom_shader, layout, format, t != 0, b != 0, (uint32_t)cu);
                    if (!ctx->geom_pipeline[cu][t][b][f]) {
                        set_error(ctx, "failed to create 3D geometry render pipelines");
                        goto fail;
                    }
                }
            }
        }
    }

    ctx->geom_fog_shader = create_shader(ctx, DUST_GPU_GEOM_FOG_WGSL);
    if (!ctx->geom_fog_shader) {
        set_error(ctx, "failed to create 3D fog WGSL shader module");
        goto fail;
    }
    if (!create_geom_fog_layouts(ctx)) {
        set_error(ctx, "failed to create 3D fog bind group/pipeline layouts");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            WGPUPipelineLayout layout = t
                ? ctx->geom_fog_layout_tex : ctx->geom_fog_layout_solid;
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    WGPUTextureFormat format = f
                        ? WGPUTextureFormat_BGRA8Unorm
                        : WGPUTextureFormat_RGBA8Unorm;
                    ctx->geom_fog_pipeline[cu][t][b][f] = create_geom_pipeline(
                        ctx->device, ctx->geom_fog_shader, layout, format, t != 0, b != 0, (uint32_t)cu);
                    if (!ctx->geom_fog_pipeline[cu][t][b][f]) {
                        set_error(ctx, "failed to create 3D fog render pipelines");
                        goto fail;
                    }
                }
            }
        }
    }

    ctx->geom_pal_shader = create_shader(ctx, DUST_GPU_GEOM_PAL_WGSL);
    if (!ctx->geom_pal_shader) {
        set_error(ctx, "failed to create 3D paletted WGSL shader module");
        goto fail;
    }
    if (!create_geom_pal_layout(ctx)) {
        set_error(ctx, "failed to create 3D paletted bind group/pipeline layout");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                WGPUTextureFormat format = f
                    ? WGPUTextureFormat_BGRA8Unorm
                    : WGPUTextureFormat_RGBA8Unorm;
                ctx->geom_pal_pipeline[cu][b][f] = create_geom_pal_pipeline(
                    ctx->device, ctx->geom_pal_shader, ctx->geom_pal_layout,
                    format, b != 0, (uint32_t)cu);
                if (!ctx->geom_pal_pipeline[cu][b][f]) {
                    set_error(ctx, "failed to create 3D paletted render pipelines");
                    goto fail;
                }
            }
        }
    }

    ctx->geom_pal_fog_shader = create_shader(ctx, DUST_GPU_GEOM_PAL_FOG_WGSL);
    if (!ctx->geom_pal_fog_shader) {
        set_error(ctx, "failed to create 3D paletted fog WGSL shader module");
        goto fail;
    }
    if (!create_geom_pal_fog_layout(ctx)) {
        set_error(ctx, "failed to create 3D paletted fog bind group/pipeline layout");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                WGPUTextureFormat format = f
                    ? WGPUTextureFormat_BGRA8Unorm
                    : WGPUTextureFormat_RGBA8Unorm;
                ctx->geom_pal_fog_pipeline[cu][b][f] = create_geom_pal_pipeline(
                    ctx->device, ctx->geom_pal_fog_shader, ctx->geom_pal_fog_layout,
                    format, b != 0, (uint32_t)cu);
                if (!ctx->geom_pal_fog_pipeline[cu][b][f]) {
                    set_error(ctx, "failed to create 3D paletted fog render pipelines");
                    goto fail;
                }
            }
        }
    }

    WGPUBufferDescriptor edge_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    edge_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    edge_params_desc.size = DUST_GPU_EDGE_PARAM_SIZE;
    ctx->edge_params = wgpuDeviceCreateBuffer(ctx->device, &edge_params_desc);
    if (!ctx->edge_params) {
        set_error(ctx, "failed to create edge parameter buffer");
        goto fail;
    }
    ctx->edge_shader = create_shader(ctx, DUST_GPU_EDGE_WGSL);
    if (!ctx->edge_shader) {
        set_error(ctx, "failed to create 3D edge WGSL shader module");
        goto fail;
    }
    if (!create_edge_layouts(ctx)) {
        set_error(ctx, "failed to create 3D edge bind group/pipeline layout");
        goto fail;
    }
    ctx->edge_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->edge_shader, ctx->edge_layout,
        WGPUTextureFormat_RGBA8Unorm);
    ctx->edge_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->edge_shader, ctx->edge_layout,
        WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->edge_pipeline_rgba || !ctx->edge_pipeline_bgra) {
        set_error(ctx, "failed to create 3D edge post-process pipelines");
        goto fail;
    }

    WGPUBufferDescriptor brightness_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    brightness_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    brightness_params_desc.size = DUST_GPU_BRIGHTNESS_PARAM_SIZE;
    ctx->brightness_params = wgpuDeviceCreateBuffer(ctx->device, &brightness_params_desc);
    if (!ctx->brightness_params) {
        set_error(ctx, "failed to create brightness parameter buffer");
        goto fail;
    }
    ctx->brightness_shader = create_shader(ctx, DUST_GPU_BRIGHTNESS_WGSL);
    if (!ctx->brightness_shader) {
        set_error(ctx, "failed to create brightness WGSL shader module");
        goto fail;
    }
    if (!create_brightness_layouts(ctx)) {
        set_error(ctx, "failed to create brightness bind group/pipeline layout");
        goto fail;
    }
    ctx->brightness_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->brightness_shader, ctx->brightness_layout,
        WGPUTextureFormat_RGBA8Unorm);
    ctx->brightness_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->brightness_shader, ctx->brightness_layout,
        WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->brightness_pipeline_rgba || !ctx->brightness_pipeline_bgra) {
        set_error(ctx, "failed to create brightness post-process pipelines");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            WGPUPipelineLayout layout = t ? ctx->geom_layout_tex : ctx->geom_layout_solid;
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    WGPUTextureFormat format = f
                        ? WGPUTextureFormat_BGRA8Unorm
                        : WGPUTextureFormat_RGBA8Unorm;
                    ctx->geom_edge_pipeline[cu][t][b][f] = create_geom_edge_pipeline(
                        ctx->device, ctx->geom_shader, layout, format,
                        t ? "fs_textured_edge" : "fs_solid_edge", b != 0, (uint32_t)cu);
                    if (!ctx->geom_edge_pipeline[cu][t][b][f]) {
                        set_error(ctx, "failed to create 3D edge geometry pipelines");
                        goto fail;
                    }
                }
            }
        }
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                WGPUTextureFormat format = f
                    ? WGPUTextureFormat_BGRA8Unorm
                    : WGPUTextureFormat_RGBA8Unorm;
                ctx->geom_pal_edge_pipeline[cu][b][f] = create_geom_edge_pipeline(
                    ctx->device, ctx->geom_pal_shader, ctx->geom_pal_layout, format,
                    "fs_edge", b != 0, (uint32_t)cu);
                if (!ctx->geom_pal_edge_pipeline[cu][b][f]) {
                    set_error(ctx, "failed to create 3D paletted edge pipelines");
                    goto fail;
                }
            }
        }
    }

    ctx->geom_fog_edge_shader = create_shader(ctx, DUST_GPU_GEOM_FOG_EDGE_WGSL);
    if (!ctx->geom_fog_edge_shader) {
        set_error(ctx, "failed to create 3D fog edge WGSL shader module");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            WGPUPipelineLayout layout = t
                ? ctx->geom_fog_layout_tex : ctx->geom_fog_layout_solid;
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    WGPUTextureFormat format = f
                        ? WGPUTextureFormat_BGRA8Unorm
                        : WGPUTextureFormat_RGBA8Unorm;
                    ctx->geom_fog_edge_pipeline[cu][t][b][f] = create_geom_edge_pipeline(
                        ctx->device, ctx->geom_fog_edge_shader, layout, format,
                        t ? "fs_textured_edge" : "fs_solid_edge", b != 0, (uint32_t)cu);
                    if (!ctx->geom_fog_edge_pipeline[cu][t][b][f]) {
                        set_error(ctx, "failed to create 3D fog edge geometry pipelines");
                        goto fail;
                    }
                }
            }
        }
    }
    ctx->geom_pal_fog_edge_shader =
        create_shader(ctx, DUST_GPU_GEOM_PAL_FOG_EDGE_WGSL);
    if (!ctx->geom_pal_fog_edge_shader) {
        set_error(ctx, "failed to create 3D paletted fog edge WGSL shader module");
        goto fail;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                WGPUTextureFormat format = f
                    ? WGPUTextureFormat_BGRA8Unorm
                    : WGPUTextureFormat_RGBA8Unorm;
                ctx->geom_pal_fog_edge_pipeline[cu][b][f] = create_geom_edge_pipeline(
                    ctx->device, ctx->geom_pal_fog_edge_shader,
                    ctx->geom_pal_fog_layout, format, "fs_edge", b != 0, (uint32_t)cu);
                if (!ctx->geom_pal_fog_edge_pipeline[cu][b][f]) {
                    set_error(ctx, "failed to create 3D paletted fog edge pipelines");
                    goto fail;
                }
            }
        }
    }

    WGPUBufferDescriptor blend_params_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    blend_params_desc.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    blend_params_desc.size = DUST_GPU_BLEND_PARAM_SIZE;
    ctx->blend_params = wgpuDeviceCreateBuffer(ctx->device, &blend_params_desc);
    if (!ctx->blend_params) {
        set_error(ctx, "failed to create blend parameter buffer");
        goto fail;
    }
    ctx->bg_blend_shader = create_shader(ctx, DUST_GPU_BG_BLEND_WGSL);
    if (!ctx->bg_blend_shader) {
        set_error(ctx, "failed to create BG blend WGSL shader module");
        goto fail;
    }
    if (!create_bg_blend_layouts(ctx, &ctx->bg_blend_bgl,
                                 &ctx->bg_blend_layout, DUST_GPU_BG_PARAM_SIZE)) {
        set_error(ctx, "failed to create BG blend bind group/pipeline layout");
        goto fail;
    }
    ctx->bg_blend_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->bg_blend_shader, ctx->bg_blend_layout,
        WGPUTextureFormat_RGBA8Unorm);
    ctx->bg_blend_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->bg_blend_shader, ctx->bg_blend_layout,
        WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->bg_blend_pipeline_rgba || !ctx->bg_blend_pipeline_bgra) {
        set_error(ctx, "failed to create BG blend render pipelines");
        goto fail;
    }
    ctx->affine_blend_shader = create_shader(ctx, DUST_GPU_AFFINE_BLEND_WGSL);
    if (!ctx->affine_blend_shader) {
        set_error(ctx, "failed to create affine BG blend WGSL shader module");
        goto fail;
    }
    if (!create_bg_blend_layouts(ctx, &ctx->affine_blend_bgl,
                                 &ctx->affine_blend_layout,
                                 DUST_GPU_AFFINE_PARAM_SIZE)) {
        set_error(ctx, "failed to create affine BG blend bind group/pipeline layout");
        goto fail;
    }
    ctx->affine_blend_pipeline_rgba = create_quad_pipeline(
        ctx->device, ctx->affine_blend_shader, ctx->affine_blend_layout,
        WGPUTextureFormat_RGBA8Unorm);
    ctx->affine_blend_pipeline_bgra = create_quad_pipeline(
        ctx->device, ctx->affine_blend_shader, ctx->affine_blend_layout,
        WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->affine_blend_pipeline_rgba || !ctx->affine_blend_pipeline_bgra) {
        set_error(ctx, "failed to create affine BG blend render pipelines");
        goto fail;
    }
    ctx->obj_blend_shader = create_shader(ctx, DUST_GPU_OBJ_BLEND_WGSL);
    if (!ctx->obj_blend_shader) {
        set_error(ctx, "failed to create OBJ blend WGSL shader module");
        goto fail;
    }
    if (!create_obj_blend_layouts(ctx, &ctx->obj_blend_bgl, &ctx->obj_blend_layout)) {
        set_error(ctx, "failed to create OBJ blend bind group/pipeline layout");
        goto fail;
    }
    ctx->obj_blend_pipeline_rgba = create_obj_pipeline(
        ctx->device, ctx->obj_blend_shader, ctx->obj_blend_layout,
        WGPUTextureFormat_RGBA8Unorm, false);
    ctx->obj_blend_pipeline_bgra = create_obj_pipeline(
        ctx->device, ctx->obj_blend_shader, ctx->obj_blend_layout,
        WGPUTextureFormat_BGRA8Unorm, false);
    if (!ctx->obj_blend_pipeline_rgba || !ctx->obj_blend_pipeline_bgra) {
        set_error(ctx, "failed to create OBJ blend render pipelines");
        goto fail;
    }
    ctx->obj_affine_blend_shader =
        create_shader(ctx, DUST_GPU_OBJ_AFFINE_BLEND_WGSL);
    if (!ctx->obj_affine_blend_shader) {
        set_error(ctx, "failed to create affine OBJ blend WGSL shader module");
        goto fail;
    }
    ctx->obj_affine_blend_pipeline_rgba = create_obj_affine_pipeline(
        ctx->device, ctx->obj_affine_blend_shader, ctx->obj_blend_layout,
        WGPUTextureFormat_RGBA8Unorm, false);
    ctx->obj_affine_blend_pipeline_bgra = create_obj_affine_pipeline(
        ctx->device, ctx->obj_affine_blend_shader, ctx->obj_blend_layout,
        WGPUTextureFormat_BGRA8Unorm, false);
    if (!ctx->obj_affine_blend_pipeline_rgba ||
        !ctx->obj_affine_blend_pipeline_bgra) {
        set_error(ctx, "failed to create affine OBJ blend render pipelines");
        goto fail;
    }

    ctx->magic = DUST_GPU_MAGIC;
    return (dust_gpu_handle)(uintptr_t)ctx;

fail:
    dust_gpu_destroy((dust_gpu_handle)(uintptr_t)ctx);
    return 0;
}

void dust_gpu_destroy(dust_gpu_handle gpu) {
    struct dust_gpu_context *ctx = (struct dust_gpu_context *)(uintptr_t)gpu;
    if (!ctx) return;
    if (ctx->magic != DUST_GPU_MAGIC && ctx->device == NULL) {
        free(ctx);
        return;
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    if (ctx->geom_edge_pipeline[cu][t][b][f]) {
                        wgpuRenderPipelineRelease(ctx->geom_edge_pipeline[cu][t][b][f]);
                    }
                }
            }
        }
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                if (ctx->geom_pal_edge_pipeline[cu][b][f]) {
                    wgpuRenderPipelineRelease(ctx->geom_pal_edge_pipeline[cu][b][f]);
                }
                if (ctx->geom_pal_fog_edge_pipeline[cu][b][f]) {
                    wgpuRenderPipelineRelease(ctx->geom_pal_fog_edge_pipeline[cu][b][f]);
                }
            }
        }
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    if (ctx->geom_fog_edge_pipeline[cu][t][b][f]) {
                        wgpuRenderPipelineRelease(ctx->geom_fog_edge_pipeline[cu][t][b][f]);
                    }
                }
            }
        }
    }
    if (ctx->geom_pal_fog_edge_shader) wgpuShaderModuleRelease(ctx->geom_pal_fog_edge_shader);
    if (ctx->geom_fog_edge_shader) wgpuShaderModuleRelease(ctx->geom_fog_edge_shader);
    if (ctx->obj_affine_blend_pipeline_bgra) wgpuRenderPipelineRelease(ctx->obj_affine_blend_pipeline_bgra);
    if (ctx->obj_affine_blend_pipeline_rgba) wgpuRenderPipelineRelease(ctx->obj_affine_blend_pipeline_rgba);
    if (ctx->obj_affine_blend_shader) wgpuShaderModuleRelease(ctx->obj_affine_blend_shader);
    if (ctx->obj_blend_pipeline_bgra) wgpuRenderPipelineRelease(ctx->obj_blend_pipeline_bgra);
    if (ctx->obj_blend_pipeline_rgba) wgpuRenderPipelineRelease(ctx->obj_blend_pipeline_rgba);
    if (ctx->obj_blend_layout) wgpuPipelineLayoutRelease(ctx->obj_blend_layout);
    if (ctx->obj_blend_bgl) wgpuBindGroupLayoutRelease(ctx->obj_blend_bgl);
    if (ctx->obj_blend_shader) wgpuShaderModuleRelease(ctx->obj_blend_shader);
    if (ctx->affine_blend_pipeline_bgra) wgpuRenderPipelineRelease(ctx->affine_blend_pipeline_bgra);
    if (ctx->affine_blend_pipeline_rgba) wgpuRenderPipelineRelease(ctx->affine_blend_pipeline_rgba);
    if (ctx->affine_blend_layout) wgpuPipelineLayoutRelease(ctx->affine_blend_layout);
    if (ctx->affine_blend_bgl) wgpuBindGroupLayoutRelease(ctx->affine_blend_bgl);
    if (ctx->affine_blend_shader) wgpuShaderModuleRelease(ctx->affine_blend_shader);
    if (ctx->bg_blend_pipeline_bgra) wgpuRenderPipelineRelease(ctx->bg_blend_pipeline_bgra);
    if (ctx->bg_blend_pipeline_rgba) wgpuRenderPipelineRelease(ctx->bg_blend_pipeline_rgba);
    if (ctx->bg_blend_layout) wgpuPipelineLayoutRelease(ctx->bg_blend_layout);
    if (ctx->bg_blend_bgl) wgpuBindGroupLayoutRelease(ctx->bg_blend_bgl);
    if (ctx->bg_blend_shader) wgpuShaderModuleRelease(ctx->bg_blend_shader);
    if (ctx->blend_params) wgpuBufferRelease(ctx->blend_params);
    if (ctx->brightness_pipeline_bgra) wgpuRenderPipelineRelease(ctx->brightness_pipeline_bgra);
    if (ctx->brightness_pipeline_rgba) wgpuRenderPipelineRelease(ctx->brightness_pipeline_rgba);
    if (ctx->brightness_layout) wgpuPipelineLayoutRelease(ctx->brightness_layout);
    if (ctx->brightness_bgl) wgpuBindGroupLayoutRelease(ctx->brightness_bgl);
    if (ctx->brightness_shader) wgpuShaderModuleRelease(ctx->brightness_shader);
    if (ctx->brightness_params) wgpuBufferRelease(ctx->brightness_params);
    if (ctx->edge_pipeline_bgra) wgpuRenderPipelineRelease(ctx->edge_pipeline_bgra);
    if (ctx->edge_pipeline_rgba) wgpuRenderPipelineRelease(ctx->edge_pipeline_rgba);
    if (ctx->edge_layout) wgpuPipelineLayoutRelease(ctx->edge_layout);
    if (ctx->edge_bgl) wgpuBindGroupLayoutRelease(ctx->edge_bgl);
    if (ctx->edge_shader) wgpuShaderModuleRelease(ctx->edge_shader);
    if (ctx->edge_params) wgpuBufferRelease(ctx->edge_params);
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    if (ctx->geom_pipeline[cu][t][b][f]) {
                        wgpuRenderPipelineRelease(ctx->geom_pipeline[cu][t][b][f]);
                    }
                }
            }
        }
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int t = 0; t < 2; t++) {
            for (int b = 0; b < 2; b++) {
                for (int f = 0; f < 2; f++) {
                    if (ctx->geom_fog_pipeline[cu][t][b][f]) {
                        wgpuRenderPipelineRelease(ctx->geom_fog_pipeline[cu][t][b][f]);
                    }
                }
            }
        }
    }
    for (int cu = 0; cu < 3; cu++) {
        for (int b = 0; b < 2; b++) {
            for (int f = 0; f < 2; f++) {
                if (ctx->geom_pal_pipeline[cu][b][f]) {
                    wgpuRenderPipelineRelease(ctx->geom_pal_pipeline[cu][b][f]);
                }
                if (ctx->geom_pal_fog_pipeline[cu][b][f]) {
                    wgpuRenderPipelineRelease(ctx->geom_pal_fog_pipeline[cu][b][f]);
                }
            }
        }
    }
    if (ctx->geom_pal_fog_layout) wgpuPipelineLayoutRelease(ctx->geom_pal_fog_layout);
    if (ctx->geom_pal_fog_bgl) wgpuBindGroupLayoutRelease(ctx->geom_pal_fog_bgl);
    if (ctx->geom_pal_fog_shader) wgpuShaderModuleRelease(ctx->geom_pal_fog_shader);
    if (ctx->geom_pal_layout) wgpuPipelineLayoutRelease(ctx->geom_pal_layout);
    if (ctx->geom_pal_bgl) wgpuBindGroupLayoutRelease(ctx->geom_pal_bgl);
    if (ctx->geom_pal_shader) wgpuShaderModuleRelease(ctx->geom_pal_shader);
    if (ctx->geom_pal_params) wgpuBufferRelease(ctx->geom_pal_params);
    if (ctx->geom_fog_layout_tex) wgpuPipelineLayoutRelease(ctx->geom_fog_layout_tex);
    if (ctx->geom_fog_layout_solid) wgpuPipelineLayoutRelease(ctx->geom_fog_layout_solid);
    if (ctx->geom_fog_tex_bgl) wgpuBindGroupLayoutRelease(ctx->geom_fog_tex_bgl);
    if (ctx->geom_fog_solid_bgl) wgpuBindGroupLayoutRelease(ctx->geom_fog_solid_bgl);
    if (ctx->geom_fog_shader) wgpuShaderModuleRelease(ctx->geom_fog_shader);
    if (ctx->geom_fog_params) wgpuBufferRelease(ctx->geom_fog_params);
    if (ctx->geom_layout_tex) wgpuPipelineLayoutRelease(ctx->geom_layout_tex);
    if (ctx->geom_layout_solid) wgpuPipelineLayoutRelease(ctx->geom_layout_solid);
    if (ctx->geom_bgl) wgpuBindGroupLayoutRelease(ctx->geom_bgl);
    if (ctx->geom_shader) wgpuShaderModuleRelease(ctx->geom_shader);
    if (ctx->affine_pipeline_bgra) wgpuRenderPipelineRelease(ctx->affine_pipeline_bgra);
    if (ctx->affine_pipeline_rgba) wgpuRenderPipelineRelease(ctx->affine_pipeline_rgba);
    if (ctx->affine_layout) wgpuPipelineLayoutRelease(ctx->affine_layout);
    if (ctx->affine_bgl) wgpuBindGroupLayoutRelease(ctx->affine_bgl);
    if (ctx->affine_shader) wgpuShaderModuleRelease(ctx->affine_shader);
    if (ctx->affine_params) wgpuBufferRelease(ctx->affine_params);
    if (ctx->obj_affine_pipeline_bgra) wgpuRenderPipelineRelease(ctx->obj_affine_pipeline_bgra);
    if (ctx->obj_affine_pipeline_rgba) wgpuRenderPipelineRelease(ctx->obj_affine_pipeline_rgba);
    if (ctx->obj_affine_shader) wgpuShaderModuleRelease(ctx->obj_affine_shader);
    if (ctx->obj_pipeline_bgra) wgpuRenderPipelineRelease(ctx->obj_pipeline_bgra);
    if (ctx->obj_pipeline_rgba) wgpuRenderPipelineRelease(ctx->obj_pipeline_rgba);
    if (ctx->obj_layout) wgpuPipelineLayoutRelease(ctx->obj_layout);
    if (ctx->obj_bgl) wgpuBindGroupLayoutRelease(ctx->obj_bgl);
    if (ctx->obj_shader) wgpuShaderModuleRelease(ctx->obj_shader);
    if (ctx->obj_params) wgpuBufferRelease(ctx->obj_params);
    if (ctx->bg_pipeline_bgra) wgpuRenderPipelineRelease(ctx->bg_pipeline_bgra);
    if (ctx->bg_pipeline_rgba) wgpuRenderPipelineRelease(ctx->bg_pipeline_rgba);
    if (ctx->bg_layout) wgpuPipelineLayoutRelease(ctx->bg_layout);
    if (ctx->bg_bgl) wgpuBindGroupLayoutRelease(ctx->bg_bgl);
    if (ctx->bg_shader) wgpuShaderModuleRelease(ctx->bg_shader);
    if (ctx->bg_params) wgpuBufferRelease(ctx->bg_params);
    if (ctx->tile_pipeline_bgra) wgpuRenderPipelineRelease(ctx->tile_pipeline_bgra);
    if (ctx->tile_pipeline_rgba) wgpuRenderPipelineRelease(ctx->tile_pipeline_rgba);
    if (ctx->tile_layout) wgpuPipelineLayoutRelease(ctx->tile_layout);
    if (ctx->tile_bgl) wgpuBindGroupLayoutRelease(ctx->tile_bgl);
    if (ctx->tile_shader) wgpuShaderModuleRelease(ctx->tile_shader);
    if (ctx->quad_pipeline_bgra) wgpuRenderPipelineRelease(ctx->quad_pipeline_bgra);
    if (ctx->quad_pipeline_rgba) wgpuRenderPipelineRelease(ctx->quad_pipeline_rgba);
    if (ctx->quad_layout) wgpuPipelineLayoutRelease(ctx->quad_layout);
    if (ctx->quad_bgl) wgpuBindGroupLayoutRelease(ctx->quad_bgl);
    if (ctx->quad_shader) wgpuShaderModuleRelease(ctx->quad_shader);
    if (ctx->quad_params) wgpuBufferRelease(ctx->quad_params);
    if (ctx->sampler) wgpuSamplerRelease(ctx->sampler);
    if (ctx->queue) wgpuQueueRelease(ctx->queue);
    if (ctx->device) wgpuDeviceRelease(ctx->device);
    if (ctx->adapter) wgpuAdapterRelease(ctx->adapter);
    if (ctx->instance) wgpuInstanceRelease(ctx->instance);
    ctx->magic = 0;
    free(ctx);
}

static int submit_and_readback(
    struct dust_gpu_context *ctx,
    WGPUCommandEncoder encoder,
    WGPUTexture dst_tex,
    uint8_t *dst_pixels,
    uint32_t dst_width,
    uint32_t dst_height
) {
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    WGPUBuffer readback = NULL;
    WGPUCommandBuffer commands = NULL;
    bool readback_mapped = false;
    int rc = -1;

    uint32_t bytes_per_row = ((dst_width * 4u + 255u) / 256u) * 256u;
    uint64_t readback_size = (uint64_t)bytes_per_row * dst_height;

    WGPUBufferDescriptor rb_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    rb_desc.usage = WGPUBufferUsage_CopyDst | WGPUBufferUsage_MapRead;
    rb_desc.size = readback_size;
    readback = wgpuDeviceCreateBuffer(ctx->device, &rb_desc);
    if (!readback) {
        set_error(ctx, "failed to create readback buffer");
        goto done;
    }

    WGPUTexelCopyTextureInfo copy_src = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    copy_src.texture = dst_tex;
    WGPUTexelCopyBufferInfo copy_dst = WGPU_TEXEL_COPY_BUFFER_INFO_INIT;
    copy_dst.buffer = readback;
    copy_dst.layout.offset = 0;
    copy_dst.layout.bytesPerRow = bytes_per_row;
    copy_dst.layout.rowsPerImage = dst_height;
    WGPUExtent3D copy_extent = { .width = dst_width, .height = dst_height, .depthOrArrayLayers = 1 };
    wgpuCommandEncoderCopyTextureToBuffer(encoder, &copy_src, &copy_dst, &copy_extent);

    commands = wgpuCommandEncoderFinish(encoder, NULL);
    if (!commands) {
        set_error(ctx, "failed to finish command buffer");
        goto done;
    }
    wgpuQueueSubmit(ctx->queue, 1, &commands);

    MapWait map_wait;
    memset(&map_wait, 0, sizeof(map_wait));
    WGPUBufferMapCallbackInfo map_cb = WGPU_BUFFER_MAP_CALLBACK_INFO_INIT;
    map_cb.mode = WGPUCallbackMode_AllowSpontaneous;
    map_cb.callback = on_map;
    map_cb.userdata1 = &map_wait;
    wgpuBufferMapAsync(readback, WGPUMapMode_Read, 0, (size_t)readback_size, map_cb);
    wgpuDevicePoll(ctx->device, true, NULL);
    if (!map_wait.done || map_wait.status != WGPUMapAsyncStatus_Success) {
        set_error(ctx, map_wait.message[0] ? map_wait.message : "failed to map readback buffer");
        goto done;
    }
    readback_mapped = true;

    const uint8_t *mapped = (const uint8_t *)wgpuBufferGetConstMappedRange(readback, 0, (size_t)readback_size);
    if (!mapped) {
        set_error(ctx, "failed to access mapped readback buffer");
        goto done;
    }
    for (uint32_t y = 0; y < dst_height; y++) {
        memcpy(dst_pixels + (size_t)y * dst_width * 4u,
               mapped + (size_t)y * bytes_per_row,
               (size_t)dst_width * 4u);
    }
    rc = 0;

done:
    if (readback_mapped && readback) wgpuBufferUnmap(readback);
    if (commands) wgpuCommandBufferRelease(commands);
    if (readback) wgpuBufferRelease(readback);
    return rc;
}

static int render_textured_quad(
    struct dust_gpu_context *ctx,
    const uint8_t *src_pixels,
    uint32_t src_width,
    uint32_t src_height,
    dust_gpu_pixel_format src_format,
    uint8_t *dst_pixels,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t rotation,
    bool use_viewport,
    uint32_t vp_x,
    uint32_t vp_y,
    uint32_t vp_width,
    uint32_t vp_height
) {
    if (!image_dims_in_range(src_width, src_height) ||
        !image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    int rc = -1;
    WGPUTexture src_tex = NULL;
    WGPUTextureView src_view = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    uint32_t params[4] = { rotation, 0, 0, 0 };
    wgpuQueueWriteBuffer(ctx->queue, ctx->quad_params, 0, params, sizeof(params));

    WGPUTextureFormat src_tex_format = texture_format_for(src_format);
    WGPUTextureFormat dst_tex_format = texture_format_for(dst_format);

    src_tex = create_texture(
        ctx, src_width, src_height, src_tex_format,
        WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
    if (!src_tex) {
        set_error(ctx, "failed to create source texture");
        goto done;
    }
    src_view = wgpuTextureCreateView(src_tex, NULL);
    if (!src_view) {
        set_error(ctx, "failed to create source texture view");
        goto done;
    }

    uint64_t src_need = (uint64_t)src_width * (uint64_t)src_height * 4u;
    WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    upload_dst.texture = src_tex;
    WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    upload_layout.offset = 0;
    upload_layout.bytesPerRow = src_width * 4u;
    upload_layout.rowsPerImage = src_height;
    WGPUExtent3D upload_extent = { .width = src_width, .height = src_height, .depthOrArrayLayers = 1 };
    wgpuQueueWriteTexture(ctx->queue, &upload_dst, src_pixels, (size_t)src_need, &upload_layout, &upload_extent);

    WGPUBindGroupEntry bind_entries[3];
    bind_entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[0].binding = 0;
    bind_entries[0].textureView = src_view;
    bind_entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[1].binding = 1;
    bind_entries[1].sampler = ctx->sampler;
    bind_entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[2].binding = 2;
    bind_entries[2].buffer = ctx->quad_params;
    bind_entries[2].offset = 0;
    bind_entries[2].size = DUST_GPU_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->quad_bgl;
    bg_desc.entryCount = 3;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create quad bind group");
        goto done;
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, dst_tex_format,
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->quad_pipeline_bgra
        : ctx->quad_pipeline_rgba;

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){ .r = 0.0, .g = 0.0, .b = 0.0, .a = 1.0 };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin render pass");
        goto done;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    if (use_viewport) {
        wgpuRenderPassEncoderSetViewport(
            pass, (float)vp_x, (float)vp_y, (float)vp_width, (float)vp_height, 0.0f, 1.0f);
        wgpuRenderPassEncoderSetScissorRect(pass, vp_x, vp_y, vp_width, vp_height);
    }
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (src_view) wgpuTextureViewRelease(src_view);
    if (src_tex) { wgpuTextureDestroy(src_tex); wgpuTextureRelease(src_tex); }
    return rc;
}

int dust_gpu_render_fullscreen_quad(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t src_width,
    uint32_t src_height,
    dust_gpu_pixel_format src_format,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!src_pixels || !dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!image_dims_in_range(src_width, src_height) ||
        !image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    if (!valid_format(src_format) || !valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    uint64_t src_need = (uint64_t)src_width * (uint64_t)src_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (src_len < src_need || dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    return render_textured_quad(
        ctx, src_pixels, src_width, src_height, src_format,
        dst_pixels, dst_width, dst_height, dst_format,
        0u, false, 0u, 0u, dst_width, dst_height);
}

int dust_gpu_present_framebuffer(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t src_width,
    uint32_t src_height,
    dust_gpu_pixel_format src_format,
    uint32_t rotation,
    uint32_t scale,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!src_pixels || !dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!image_dims_in_range(src_width, src_height) ||
        !image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    if (!valid_format(src_format) || !valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (rotation > DUST_GPU_ROTATION_270 || scale == 0) {
        set_error(ctx, "invalid rotation or scale");
        return -6;
    }
    uint64_t src_need = (uint64_t)src_width * (uint64_t)src_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (src_len < src_need || dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }

    bool swaps_axes = rotation == DUST_GPU_ROTATION_90 || rotation == DUST_GPU_ROTATION_270;
    uint64_t rot_w = swaps_axes ? src_height : src_width;
    uint64_t rot_h = swaps_axes ? src_width : src_height;
    uint64_t content_w = rot_w * scale;
    uint64_t content_h = rot_h * scale;
    if (content_w > dst_width || content_h > dst_height) {
        set_error(ctx, "scaled framebuffer does not fit destination target");
        return -6;
    }

    uint32_t vp_x = (uint32_t)((dst_width - content_w) / 2u);
    uint32_t vp_y = (uint32_t)((dst_height - content_h) / 2u);
    return render_textured_quad(
        ctx, src_pixels, src_width, src_height, src_format,
        dst_pixels, dst_width, dst_height, dst_format,
        rotation, true, vp_x, vp_y, (uint32_t)content_w, (uint32_t)content_h);
}

int dust_gpu_render_tiles(
    dust_gpu_handle gpu,
    const uint8_t *tile_pixels,
    size_t tile_len,
    uint32_t tile_width,
    uint32_t tile_height,
    dust_gpu_pixel_format tile_format,
    const dust_gpu_tile *tiles,
    size_t tile_count,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!tile_pixels || !dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (tile_width == 0 || tile_height == 0 || dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(tile_format) || !valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (!image_dims_in_range(tile_width, tile_height) ||
        !image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    uint64_t tile_need = (uint64_t)tile_width * (uint64_t)tile_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (tile_len < tile_need || dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    if (tile_count > 0 && !tiles) {
        set_error(ctx, "null tile list");
        return -2;
    }
    if (tile_count > UINT32_MAX || tile_count > SIZE_MAX / 32u) {
        set_error(ctx, "tile count overflow");
        return -5;
    }
    for (size_t i = 0; i < tile_count; i++) {
        const dust_gpu_tile *t = &tiles[i];
        if (t->w == 0 || t->h == 0 || t->sw == 0 || t->sh == 0) {
            set_error(ctx, "zero tile dimension");
            return -6;
        }
        if (t->x < 0 || t->y < 0 ||
            (uint64_t)t->x + t->w > dst_width ||
            (uint64_t)t->y + t->h > dst_height) {
            set_error(ctx, "tile destination rect outside target");
            return -6;
        }
        if ((uint64_t)t->sx + t->sw > tile_width ||
            (uint64_t)t->sy + t->sh > tile_height) {
            set_error(ctx, "tile source rect outside atlas");
            return -6;
        }
    }

    int rc = -1;
    float *instances = NULL;
    WGPUBuffer instance_buffer = NULL;
    WGPUTexture atlas_tex = NULL;
    WGPUTextureView atlas_view = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    if (tile_count > 0) {
        instances = malloc(tile_count * 8u * sizeof(float));
        if (!instances) {
            set_error(ctx, "out of memory for tile instances");
            goto done;
        }
        for (size_t i = 0; i < tile_count; i++) {
            const dust_gpu_tile *t = &tiles[i];
            float *v = instances + i * 8u;
            v[0] = 2.0f * (float)t->x / (float)dst_width - 1.0f;
            v[1] = 1.0f - 2.0f * (float)t->y / (float)dst_height;
            v[2] = 2.0f * ((float)t->x + (float)t->w) / (float)dst_width - 1.0f;
            v[3] = 1.0f - 2.0f * ((float)t->y + (float)t->h) / (float)dst_height;
            v[4] = (float)t->sx / (float)tile_width;
            v[5] = (float)t->sy / (float)tile_height;
            v[6] = ((float)t->sx + (float)t->sw) / (float)tile_width;
            v[7] = ((float)t->sy + (float)t->sh) / (float)tile_height;
        }
    }

    atlas_tex = create_texture(
        ctx, tile_width, tile_height, texture_format_for(tile_format),
        WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
    if (!atlas_tex) {
        set_error(ctx, "failed to create tile atlas texture");
        goto done;
    }
    atlas_view = wgpuTextureCreateView(atlas_tex, NULL);
    if (!atlas_view) {
        set_error(ctx, "failed to create tile atlas view");
        goto done;
    }

    WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    upload_dst.texture = atlas_tex;
    WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    upload_layout.offset = 0;
    upload_layout.bytesPerRow = tile_width * 4u;
    upload_layout.rowsPerImage = tile_height;
    WGPUExtent3D upload_extent = { .width = tile_width, .height = tile_height, .depthOrArrayLayers = 1 };
    wgpuQueueWriteTexture(ctx->queue, &upload_dst, tile_pixels, (size_t)tile_need, &upload_layout, &upload_extent);

    WGPUBindGroupEntry bind_entries[2];
    bind_entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[0].binding = 0;
    bind_entries[0].textureView = atlas_view;
    bind_entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[1].binding = 1;
    bind_entries[1].sampler = ctx->sampler;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->tile_bgl;
    bg_desc.entryCount = 2;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create tile bind group");
        goto done;
    }

    if (tile_count > 0) {
        WGPUBufferDescriptor ib_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        ib_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
        ib_desc.size = tile_count * 8u * sizeof(float);
        instance_buffer = wgpuDeviceCreateBuffer(ctx->device, &ib_desc);
        if (!instance_buffer) {
            set_error(ctx, "failed to create tile instance buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, instance_buffer, 0, instances, (size_t)ib_desc.size);
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->tile_pipeline_bgra
        : ctx->tile_pipeline_rgba;

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){
        .r = (double)((clear_rgba >> 24) & 0xFFu) / 255.0,
        .g = (double)((clear_rgba >> 16) & 0xFFu) / 255.0,
        .b = (double)((clear_rgba >> 8) & 0xFFu) / 255.0,
        .a = (double)(clear_rgba & 0xFFu) / 255.0,
    };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin render pass");
        goto done;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    if (tile_count > 0) {
        wgpuRenderPassEncoderSetVertexBuffer(pass, 0, instance_buffer, 0, (uint64_t)tile_count * 32u);
        wgpuRenderPassEncoderDraw(pass, 6, (uint32_t)tile_count, 0, 0);
    }
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    free(instances);
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (instance_buffer) wgpuBufferRelease(instance_buffer);
    if (atlas_view) wgpuTextureViewRelease(atlas_view);
    if (atlas_tex) { wgpuTextureDestroy(atlas_tex); wgpuTextureRelease(atlas_tex); }
    return rc;
}

int dust_gpu_render_bg_tilemap(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!tile_data || !palette || !map || !dst_pixels) {
        set_error(ctx, "null tilemap buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (bpp != DUST_GPU_TILE_BPP_4 && bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported tile bpp");
        return -6;
    }
    uint64_t tile_bytes = bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (tile_data_len == 0 || (uint64_t)tile_data_len % tile_bytes != 0) {
        set_error(ctx, "tile data length not a multiple of tile size");
        return -5;
    }
    if (palette_len != 256u) {
        set_error(ctx, "palette must have 256 entries");
        return -6;
    }
    if (map_width == 0 || map_height == 0 || map_width > 0x1FFFFFFFu || map_height > 0x1FFFFFFFu) {
        set_error(ctx, "invalid map dimensions");
        return -6;
    }
    uint64_t map_need = (uint64_t)map_width * (uint64_t)map_height;
    if (map_need > SIZE_MAX / 2u || (uint64_t)map_len != map_need) {
        set_error(ctx, "map entry count does not match map dimensions");
        return -5;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    uint64_t tile_count = (uint64_t)tile_data_len / tile_bytes;
    for (size_t i = 0; i < map_len; i++) {
        if ((uint64_t)(map[i] & 0x3FFu) >= tile_count) {
            set_error(ctx, "map tile index out of range");
            return -6;
        }
    }

    int rc = -1;
    uint8_t *map_padded = NULL;
    WGPUBuffer tile_buf = NULL;
    WGPUBuffer palette_buf = NULL;
    WGPUBuffer map_buf = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    uint64_t map_bytes = map_need * 2u;
    uint64_t map_padded_bytes = (map_bytes + 3u) & ~(uint64_t)3u;
    map_padded = calloc(1, (size_t)map_padded_bytes);
    if (!map_padded) {
        set_error(ctx, "out of memory for tilemap padding");
        goto done;
    }
    memcpy(map_padded, map, (size_t)map_bytes);

    uint32_t params[8] = {
        map_width, map_height, scroll_x, scroll_y,
        (uint32_t)backdrop_bgr555,
        bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u, 0u, 0u,
    };
    wgpuQueueWriteBuffer(ctx->queue, ctx->bg_params, 0, params, sizeof(params));

    WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;

    buf_desc.size = (uint64_t)tile_data_len;
    tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!tile_buf) {
        set_error(ctx, "failed to create tile data buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, tile_buf, 0, tile_data, tile_data_len);

    buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!palette_buf) {
        set_error(ctx, "failed to create palette buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, palette_buf, 0, palette, DUST_GPU_BG_PALETTE_BYTES);

    buf_desc.size = map_padded_bytes;
    map_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!map_buf) {
        set_error(ctx, "failed to create tilemap buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, map_buf, 0, map_padded, (size_t)map_padded_bytes);

    WGPUBindGroupEntry bind_entries[4];
    for (size_t i = 0; i < 4; i++) {
        bind_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entries[i].binding = (uint32_t)i;
        bind_entries[i].offset = 0;
    }
    bind_entries[0].buffer = tile_buf;
    bind_entries[0].size = (uint64_t)tile_data_len;
    bind_entries[1].buffer = palette_buf;
    bind_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    bind_entries[2].buffer = map_buf;
    bind_entries[2].size = map_padded_bytes;
    bind_entries[3].buffer = ctx->bg_params;
    bind_entries[3].size = DUST_GPU_BG_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->bg_bgl;
    bg_desc.entryCount = 4;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create bg bind group");
        goto done;
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->bg_pipeline_bgra
        : ctx->bg_pipeline_rgba;

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){ .r = 0.0, .g = 0.0, .b = 0.0, .a = 1.0 };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin render pass");
        goto done;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    free(map_padded);
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (map_buf) wgpuBufferRelease(map_buf);
    if (palette_buf) wgpuBufferRelease(palette_buf);
    if (tile_buf) wgpuBufferRelease(tile_buf);
    return rc;
}

int dust_gpu_render_bg_affine(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!tile_data || !palette || !map || !dst_pixels) {
        set_error(ctx, "null tilemap buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (bpp != DUST_GPU_TILE_BPP_4 && bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported tile bpp");
        return -6;
    }
    if (map_mode > DUST_GPU_AFFINE_CLAMP) {
        set_error(ctx, "invalid affine map mode");
        return -6;
    }
    uint64_t tile_bytes = bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (tile_data_len == 0 || (uint64_t)tile_data_len % tile_bytes != 0) {
        set_error(ctx, "tile data length not a multiple of tile size");
        return -5;
    }
    if (palette_len != 256u) {
        set_error(ctx, "palette must have 256 entries");
        return -6;
    }
    if (map_width == 0 || map_height == 0 || map_width > 0x1FFFFFFFu || map_height > 0x1FFFFFFFu) {
        set_error(ctx, "invalid map dimensions");
        return -6;
    }
    uint64_t map_need = (uint64_t)map_width * (uint64_t)map_height;
    if (map_need > SIZE_MAX / 2u || (uint64_t)map_len != map_need) {
        set_error(ctx, "map entry count does not match map dimensions");
        return -5;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    uint64_t tile_count = (uint64_t)tile_data_len / tile_bytes;
    for (size_t i = 0; i < map_len; i++) {
        if ((uint64_t)(map[i] & 0x3FFu) >= tile_count) {
            set_error(ctx, "map tile index out of range");
            return -6;
        }
    }

    int rc = -1;
    uint8_t *map_padded = NULL;
    WGPUBuffer tile_buf = NULL;
    WGPUBuffer palette_buf = NULL;
    WGPUBuffer map_buf = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    uint64_t map_bytes = map_need * 2u;
    uint64_t map_padded_bytes = (map_bytes + 3u) & ~(uint64_t)3u;
    map_padded = calloc(1, (size_t)map_padded_bytes);
    if (!map_padded) {
        set_error(ctx, "out of memory for tilemap padding");
        goto done;
    }
    memcpy(map_padded, map, (size_t)map_bytes);

    uint32_t params[16] = {
        (uint32_t)pa, (uint32_t)pb, (uint32_t)pc, (uint32_t)pd,
        (uint32_t)ref_x, (uint32_t)ref_y,
        map_width, map_height,
        dst_width, dst_height,
        (uint32_t)backdrop_bgr555,
        bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
        map_mode, 0u,
    };
    wgpuQueueWriteBuffer(ctx->queue, ctx->affine_params, 0, params, sizeof(params));

    WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;

    buf_desc.size = (uint64_t)tile_data_len;
    tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!tile_buf) {
        set_error(ctx, "failed to create tile data buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, tile_buf, 0, tile_data, tile_data_len);

    buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!palette_buf) {
        set_error(ctx, "failed to create palette buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, palette_buf, 0, palette, DUST_GPU_BG_PALETTE_BYTES);

    buf_desc.size = map_padded_bytes;
    map_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!map_buf) {
        set_error(ctx, "failed to create tilemap buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, map_buf, 0, map_padded, (size_t)map_padded_bytes);

    WGPUBindGroupEntry bind_entries[4];
    for (size_t i = 0; i < 4; i++) {
        bind_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entries[i].binding = (uint32_t)i;
    }
    bind_entries[0].buffer = tile_buf;
    bind_entries[0].size = (uint64_t)tile_data_len;
    bind_entries[1].buffer = palette_buf;
    bind_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    bind_entries[2].buffer = map_buf;
    bind_entries[2].size = map_padded_bytes;
    bind_entries[3].buffer = ctx->affine_params;
    bind_entries[3].size = DUST_GPU_AFFINE_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->affine_bgl;
    bg_desc.entryCount = 4;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create affine bg bind group");
        goto done;
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->affine_pipeline_bgra
        : ctx->affine_pipeline_rgba;

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){ .r = 0.0, .g = 0.0, .b = 0.0, .a = 1.0 };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin render pass");
        goto done;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    free(map_padded);
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (map_buf) wgpuBufferRelease(map_buf);
    if (palette_buf) wgpuBufferRelease(palette_buf);
    if (tile_buf) wgpuBufferRelease(tile_buf);
    return rc;
}

static int render_obj_scene(
    struct dust_gpu_context *ctx,
    bool with_bg,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    if (!dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }

    uint64_t bg_tile_count = 0;
    uint64_t map_need = 0;
    if (with_bg) {
        if (!bg_tile_data || !bg_palette || !map) {
            set_error(ctx, "null tilemap buffer");
            return -2;
        }
        if (bg_bpp != DUST_GPU_TILE_BPP_4 && bg_bpp != DUST_GPU_TILE_BPP_8) {
            set_error(ctx, "unsupported BG tile bpp");
            return -6;
        }
        uint64_t bg_tile_bytes = bg_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
        if (bg_tile_data_len == 0 || (uint64_t)bg_tile_data_len % bg_tile_bytes != 0) {
            set_error(ctx, "BG tile data length not a multiple of tile size");
            return -5;
        }
        if (bg_palette_len != 256u) {
            set_error(ctx, "BG palette must have 256 entries");
            return -6;
        }
        if (map_width == 0 || map_height == 0 ||
            map_width > 0x1FFFFFFFu || map_height > 0x1FFFFFFFu) {
            set_error(ctx, "invalid BG map dimensions");
            return -6;
        }
        map_need = (uint64_t)map_width * (uint64_t)map_height;
        if (map_need > SIZE_MAX / 2u || (uint64_t)map_len != map_need) {
            set_error(ctx, "BG map entry count does not match dimensions");
            return -5;
        }
        bg_tile_count = (uint64_t)bg_tile_data_len / bg_tile_bytes;
        for (size_t i = 0; i < map_len; i++) {
            if ((uint64_t)(map[i] & 0x3FFu) >= bg_tile_count) {
                set_error(ctx, "BG map tile index out of range");
                return -6;
            }
        }
    }

    if (!obj_tile_data || !obj_palette) {
        set_error(ctx, "null OBJ tile/palette buffer");
        return -2;
    }
    if (oam_count > 0 && !oam) {
        set_error(ctx, "null OAM sprite list");
        return -2;
    }
    if (obj_bpp != DUST_GPU_TILE_BPP_4 && obj_bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported OBJ tile bpp");
        return -6;
    }
    uint64_t obj_tile_bytes = obj_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (obj_tile_data_len == 0 || (uint64_t)obj_tile_data_len % obj_tile_bytes != 0) {
        set_error(ctx, "OBJ tile data length not a multiple of tile size");
        return -5;
    }
    if (obj_palette_len != 256u) {
        set_error(ctx, "OBJ palette must have 256 entries");
        return -6;
    }
    uint64_t obj_tile_count = (uint64_t)obj_tile_data_len / obj_tile_bytes;
    if (oam_count > UINT32_MAX) {
        set_error(ctx, "too many OAM entries");
        return -6;
    }

    obj_instance *instances = NULL;
    uint8_t *is_behind = NULL;
    size_t inst_count = 0;
    if (oam_count > 0) {
        instances = malloc(oam_count * sizeof(*instances));
        is_behind = calloc(oam_count, sizeof(*is_behind));
        if (!instances || !is_behind) {
            set_error(ctx, "out of memory for OBJ instances");
            free(instances);
            free(is_behind);
            return -7;
        }
    }
    for (size_t i = 0; i < oam_count; i++) {
        const dust_gpu_oam_entry *e = &oam[i];
        if (e->w < 8u || e->h < 8u || e->w > 64u || e->h > 64u ||
            (e->w % 8u) != 0u || (e->h % 8u) != 0u) {
            set_error(ctx, "invalid OAM sprite dimensions");
            free(instances);
            free(is_behind);
            return -6;
        }
        if ((e->flags & ~DUST_GPU_OAM_FLAGS_VALID) != 0u) {
            set_error(ctx, "invalid OAM sprite flags");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->priority > 1u) {
            set_error(ctx, "invalid OAM sprite priority");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->semi_transparent > 1u) {
            set_error(ctx, "invalid OAM sprite semi-transparency flag");
            free(instances);
            free(is_behind);
            return -6;
        }
        uint64_t span = (uint64_t)(e->w / 8u) * (uint64_t)(e->h / 8u);
        if ((uint64_t)e->tile + span > obj_tile_count) {
            set_error(ctx, "OAM sprite tile range out of bounds");
            free(instances);
            free(is_behind);
            return -6;
        }
        int32_t x = (int32_t)e->x;
        int32_t y = (int32_t)e->y;
        if (x >= (int32_t)dst_width || y >= (int32_t)dst_height ||
            (int64_t)x + (int64_t)e->w <= 0 || (int64_t)y + (int64_t)e->h <= 0) {
            continue;
        }
        is_behind[inst_count] = e->priority != 0u ? 1u : 0u;
        obj_instance *in = &instances[inst_count++];
        in->rect[0] = 2.0f * (float)x / (float)dst_width - 1.0f;
        in->rect[1] = 1.0f - 2.0f * (float)y / (float)dst_height;
        in->rect[2] = 2.0f * (float)(x + (int32_t)e->w) / (float)dst_width - 1.0f;
        in->rect[3] = 1.0f - 2.0f * (float)(y + (int32_t)e->h) / (float)dst_height;
        in->meta[0] = e->tile;
        in->meta[1] = e->w;
        in->meta[2] = e->h;
        in->meta[3] = e->flags |
            (e->semi_transparent != 0u ? DUST_GPU_OBJ_SEMI_INTERNAL : 0u);
    }
    size_t behind_count = 0;
    for (size_t i = 0; i < inst_count; i++) {
        if (is_behind[i]) behind_count++;
    }
    obj_instance *ordered_instances = NULL;
    const obj_instance *draw_instances = instances;
    if (behind_count > 0 && behind_count < inst_count) {
        ordered_instances = malloc(inst_count * sizeof(*ordered_instances));
        if (!ordered_instances) {
            set_error(ctx, "out of memory for ordered OBJ instances");
            free(instances);
            free(is_behind);
            return -7;
        }
        size_t bi = 0, ai = behind_count;
        for (size_t i = 0; i < inst_count; i++) {
            if (is_behind[i]) {
                ordered_instances[bi++] = instances[i];
            } else {
                ordered_instances[ai++] = instances[i];
            }
        }
        draw_instances = ordered_instances;
    }
    free(is_behind);
    is_behind = NULL;

    int rc = -1;
    uint8_t *map_padded = NULL;
    uint64_t map_padded_bytes = 0;
    WGPUBuffer bg_tile_buf = NULL;
    WGPUBuffer bg_palette_buf = NULL;
    WGPUBuffer bg_map_buf = NULL;
    WGPUBuffer obj_tile_buf = NULL;
    WGPUBuffer obj_palette_buf = NULL;
    WGPUBuffer instance_buf = NULL;
    WGPUBindGroup bg_bind_group = NULL;
    WGPUBindGroup obj_bind_group = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    if (with_bg) {
        uint64_t map_bytes = map_need * 2u;
        if (map_bytes > SIZE_MAX - 3u) {
            set_error(ctx, "BG map buffer too large");
            goto done;
        }
        map_padded_bytes = (map_bytes + 3u) & ~(uint64_t)3u;
        map_padded = calloc(1, (size_t)map_padded_bytes);
        if (!map_padded) {
            set_error(ctx, "out of memory for tilemap padding");
            goto done;
        }
        memcpy(map_padded, map, (size_t)map_bytes);

        uint32_t params[8] = {
            map_width, map_height, scroll_x, scroll_y,
            (uint32_t)backdrop_bgr555,
            bg_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
            behind_count > 0 ? 1u : 0u, 0u,
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->bg_params, 0, params, sizeof(params));

        WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
        buf_desc.size = (uint64_t)bg_tile_data_len;
        bg_tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_tile_buf) {
            set_error(ctx, "failed to create BG tile data buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_tile_buf, 0, bg_tile_data, bg_tile_data_len);
        buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
        bg_palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_palette_buf) {
            set_error(ctx, "failed to create BG palette buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_palette_buf, 0, bg_palette, DUST_GPU_BG_PALETTE_BYTES);
        buf_desc.size = map_padded_bytes;
        bg_map_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_map_buf) {
            set_error(ctx, "failed to create BG map buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_map_buf, 0, map_padded, (size_t)map_padded_bytes);

        WGPUBindGroupEntry bg_entries[4];
        for (size_t i = 0; i < 4; i++) {
            bg_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            bg_entries[i].binding = (uint32_t)i;
        }
        bg_entries[0].buffer = bg_tile_buf;
        bg_entries[0].size = (uint64_t)bg_tile_data_len;
        bg_entries[1].buffer = bg_palette_buf;
        bg_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
        bg_entries[2].buffer = bg_map_buf;
        bg_entries[2].size = map_padded_bytes;
        bg_entries[3].buffer = ctx->bg_params;
        bg_entries[3].size = DUST_GPU_BG_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = ctx->bg_bgl;
        bg_desc.entryCount = 4;
        bg_desc.entries = bg_entries;
        bg_bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!bg_bind_group) {
            set_error(ctx, "failed to create BG bind group");
            goto done;
        }
    }

    uint32_t obj_params[4] = { obj_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u, 0u, 0u, 0u };
    wgpuQueueWriteBuffer(ctx->queue, ctx->obj_params, 0, obj_params, sizeof(obj_params));

    WGPUBufferDescriptor obj_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    obj_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    obj_desc.size = (uint64_t)obj_tile_data_len;
    obj_tile_buf = wgpuDeviceCreateBuffer(ctx->device, &obj_desc);
    if (!obj_tile_buf) {
        set_error(ctx, "failed to create OBJ tile data buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, obj_tile_buf, 0, obj_tile_data, obj_tile_data_len);
    obj_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    obj_palette_buf = wgpuDeviceCreateBuffer(ctx->device, &obj_desc);
    if (!obj_palette_buf) {
        set_error(ctx, "failed to create OBJ palette buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, obj_palette_buf, 0, obj_palette, DUST_GPU_BG_PALETTE_BYTES);

    WGPUBindGroupEntry obj_entries[3];
    for (size_t i = 0; i < 3; i++) {
        obj_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        obj_entries[i].binding = (uint32_t)i;
    }
    obj_entries[0].buffer = obj_tile_buf;
    obj_entries[0].size = (uint64_t)obj_tile_data_len;
    obj_entries[1].buffer = obj_palette_buf;
    obj_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    obj_entries[2].buffer = ctx->obj_params;
    obj_entries[2].size = DUST_GPU_OBJ_PARAM_SIZE;
    WGPUBindGroupDescriptor obj_bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    obj_bg_desc.layout = ctx->obj_bgl;
    obj_bg_desc.entryCount = 3;
    obj_bg_desc.entries = obj_entries;
    obj_bind_group = wgpuDeviceCreateBindGroup(ctx->device, &obj_bg_desc);
    if (!obj_bind_group) {
        set_error(ctx, "failed to create OBJ bind group");
        goto done;
    }

    if (inst_count > 0) {
        WGPUBufferDescriptor ib_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        ib_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
        ib_desc.size = (uint64_t)inst_count * sizeof(obj_instance);
        instance_buf = wgpuDeviceCreateBuffer(ctx->device, &ib_desc);
        if (!instance_buf) {
            set_error(ctx, "failed to create OBJ instance buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(
            ctx->queue, instance_buf, 0, draw_instances, (size_t)ib_desc.size);
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    uint32_t br5 = backdrop_bgr555 & 31u;
    uint32_t bg5 = (backdrop_bgr555 >> 5u) & 31u;
    uint32_t bb5 = (backdrop_bgr555 >> 10u) & 31u;
    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){
        .r = (double)((br5 << 3u) | (br5 >> 2u)) / 255.0,
        .g = (double)((bg5 << 3u) | (bg5 >> 2u)) / 255.0,
        .b = (double)((bb5 << 3u) | (bb5 >> 2u)) / 255.0,
        .a = 1.0,
    };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin OBJ render pass");
        goto done;
    }
    WGPURenderPipeline obj_pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->obj_pipeline_bgra
        : ctx->obj_pipeline_rgba;
    if (with_bg) {
        if (behind_count > 0 && inst_count > 0) {
            wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(
                pass, 0, instance_buf, 0,
                (uint64_t)behind_count * sizeof(obj_instance));
            wgpuRenderPassEncoderDraw(pass, 6, (uint32_t)behind_count, 0, 0);
        }
        WGPURenderPipeline bg_pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
            ? ctx->bg_pipeline_bgra
            : ctx->bg_pipeline_rgba;
        wgpuRenderPassEncoderSetPipeline(pass, bg_pipeline);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, bg_bind_group, 0, NULL);
        wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
        if (inst_count > behind_count) {
            uint32_t above = (uint32_t)(inst_count - behind_count);
            wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(
                pass, 0, instance_buf,
                (uint64_t)behind_count * sizeof(obj_instance),
                (uint64_t)above * sizeof(obj_instance));
            wgpuRenderPassEncoderDraw(pass, 6, above, 0, 0);
        }
    } else if (inst_count > 0) {
        wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
        wgpuRenderPassEncoderSetVertexBuffer(
            pass, 0, instance_buf, 0, (uint64_t)inst_count * sizeof(obj_instance));
        wgpuRenderPassEncoderDraw(pass, 6, (uint32_t)inst_count, 0, 0);
    }
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    free(ordered_instances);
    free(instances);
    free(map_padded);
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (obj_bind_group) wgpuBindGroupRelease(obj_bind_group);
    if (instance_buf) wgpuBufferRelease(instance_buf);
    if (obj_palette_buf) wgpuBufferRelease(obj_palette_buf);
    if (obj_tile_buf) wgpuBufferRelease(obj_tile_buf);
    if (bg_bind_group) wgpuBindGroupRelease(bg_bind_group);
    if (bg_map_buf) wgpuBufferRelease(bg_map_buf);
    if (bg_palette_buf) wgpuBufferRelease(bg_palette_buf);
    if (bg_tile_buf) wgpuBufferRelease(bg_tile_buf);
    return rc;
}

int dust_gpu_render_objs(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    return render_obj_scene(
        ctx, false,
        NULL, 0u, 0u, NULL, 0u, NULL, 0u, 0u, 0u, 0u, 0u,
        tile_data, tile_data_len, bpp, palette, palette_len,
        oam, oam_count, backdrop_bgr555,
        dst_pixels, dst_len, dst_width, dst_height, dst_format);
}

int dust_gpu_render_bg_objs(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    return render_obj_scene(
        ctx, true,
        bg_tile_data, bg_tile_data_len, bg_bpp, bg_palette, bg_palette_len,
        map, map_len, map_width, map_height, scroll_x, scroll_y,
        obj_tile_data, obj_tile_data_len, obj_bpp, obj_palette, obj_palette_len,
        oam, oam_count, backdrop_bgr555,
        dst_pixels, dst_len, dst_width, dst_height, dst_format);
}

static int render_obj_affine_scene(
    struct dust_gpu_context *ctx,
    bool with_bg,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    if (!dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }

    uint64_t bg_tile_count = 0;
    uint64_t map_need = 0;
    if (with_bg) {
        if (!bg_tile_data || !bg_palette || !map) {
            set_error(ctx, "null tilemap buffer");
            return -2;
        }
        if (bg_bpp != DUST_GPU_TILE_BPP_4 && bg_bpp != DUST_GPU_TILE_BPP_8) {
            set_error(ctx, "unsupported BG tile bpp");
            return -6;
        }
        uint64_t bg_tile_bytes = bg_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
        if (bg_tile_data_len == 0 || (uint64_t)bg_tile_data_len % bg_tile_bytes != 0) {
            set_error(ctx, "BG tile data length not a multiple of tile size");
            return -5;
        }
        if (bg_palette_len != 256u) {
            set_error(ctx, "BG palette must have 256 entries");
            return -6;
        }
        if (map_width == 0 || map_height == 0 ||
            map_width > 0x1FFFFFFFu || map_height > 0x1FFFFFFFu) {
            set_error(ctx, "invalid BG map dimensions");
            return -6;
        }
        map_need = (uint64_t)map_width * (uint64_t)map_height;
        if (map_need > SIZE_MAX / 2u || (uint64_t)map_len != map_need) {
            set_error(ctx, "BG map entry count does not match dimensions");
            return -5;
        }
        bg_tile_count = (uint64_t)bg_tile_data_len / bg_tile_bytes;
        for (size_t i = 0; i < map_len; i++) {
            if ((uint64_t)(map[i] & 0x3FFu) >= bg_tile_count) {
                set_error(ctx, "BG map tile index out of range");
                return -6;
            }
        }
    }

    if (!obj_tile_data || !obj_palette) {
        set_error(ctx, "null OBJ tile/palette buffer");
        return -2;
    }
    if (oam_count > 0 && !oam) {
        set_error(ctx, "null OAM sprite list");
        return -2;
    }
    if (obj_bpp != DUST_GPU_TILE_BPP_4 && obj_bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported OBJ tile bpp");
        return -6;
    }
    uint64_t obj_tile_bytes = obj_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (obj_tile_data_len == 0 || (uint64_t)obj_tile_data_len % obj_tile_bytes != 0) {
        set_error(ctx, "OBJ tile data length not a multiple of tile size");
        return -5;
    }
    if (obj_palette_len != 256u) {
        set_error(ctx, "OBJ palette must have 256 entries");
        return -6;
    }
    uint64_t obj_tile_count = (uint64_t)obj_tile_data_len / obj_tile_bytes;
    if (oam_count > UINT32_MAX || oam_count > SIZE_MAX / sizeof(obj_affine_instance)) {
        set_error(ctx, "too many OAM entries");
        return -6;
    }

    obj_affine_instance *instances = NULL;
    uint8_t *is_behind = NULL;
    size_t inst_count = 0;
    if (oam_count > 0) {
        instances = malloc(oam_count * sizeof(*instances));
        is_behind = calloc(oam_count, sizeof(*is_behind));
        if (!instances || !is_behind) {
            set_error(ctx, "out of memory for affine OBJ instances");
            free(instances);
            free(is_behind);
            return -7;
        }
    }
    for (size_t i = 0; i < oam_count; i++) {
        const dust_gpu_oam_entry *e = &oam[i];
        if (e->w < 8u || e->h < 8u || e->w > 64u || e->h > 64u ||
            (e->w % 8u) != 0u || (e->h % 8u) != 0u) {
            set_error(ctx, "invalid OAM sprite dimensions");
            free(instances);
            free(is_behind);
            return -6;
        }
        if ((e->flags & ~DUST_GPU_OAM_FLAGS_AFFINE_VALID) != 0u) {
            set_error(ctx, "invalid OAM sprite flags");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->priority > 1u) {
            set_error(ctx, "invalid OAM sprite priority");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->semi_transparent > 1u) {
            set_error(ctx, "invalid OAM sprite semi-transparency flag");
            free(instances);
            free(is_behind);
            return -6;
        }
        bool affine = (e->flags & DUST_GPU_OAM_AFFINE) != 0u;
        bool dbl = (e->flags & DUST_GPU_OAM_DOUBLE_SIZE) != 0u;
        if (dbl && !affine) {
            set_error(ctx, "double-size requires affine OAM sprite");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (affine && (int64_t)e->pa * (int64_t)e->pd == (int64_t)e->pb * (int64_t)e->pc) {
            set_error(ctx, "singular affine OAM matrix");
            free(instances);
            free(is_behind);
            return -6;
        }
        uint64_t span = (uint64_t)(e->w / 8u) * (uint64_t)(e->h / 8u);
        if ((uint64_t)e->tile + span > obj_tile_count) {
            set_error(ctx, "OAM sprite tile range out of bounds");
            free(instances);
            free(is_behind);
            return -6;
        }
        int32_t bound_w = dbl ? (int32_t)e->w * 2 : (int32_t)e->w;
        int32_t bound_h = dbl ? (int32_t)e->h * 2 : (int32_t)e->h;
        int64_t bx0 = (int32_t)e->x;
        int64_t by0 = (int32_t)e->y;
        int64_t bx1 = bx0 + bound_w;
        int64_t by1 = by0 + bound_h;
        if (e->clip_w != 0u && e->clip_h != 0u) {
            int64_t cx0 = (int64_t)e->clip_x;
            int64_t cy0 = (int64_t)e->clip_y;
            int64_t cx1 = cx0 + (int64_t)e->clip_w;
            int64_t cy1 = cy0 + (int64_t)e->clip_h;
            if (cx0 > bx0) bx0 = cx0;
            if (cy0 > by0) by0 = cy0;
            if (cx1 < bx1) bx1 = cx1;
            if (cy1 < by1) by1 = cy1;
        }
        if (bx0 < 0) bx0 = 0;
        if (by0 < 0) by0 = 0;
        if (bx1 > (int64_t)dst_width) bx1 = (int64_t)dst_width;
        if (by1 > (int64_t)dst_height) by1 = (int64_t)dst_height;
        if (bx0 >= bx1 || by0 >= by1) {
            continue;
        }
        is_behind[inst_count] = e->priority != 0u ? 1u : 0u;
        obj_affine_instance *in = &instances[inst_count++];
        in->rect[0] = 2.0f * (float)bx0 / (float)dst_width - 1.0f;
        in->rect[1] = 1.0f - 2.0f * (float)by0 / (float)dst_height;
        in->rect[2] = 2.0f * (float)bx1 / (float)dst_width - 1.0f;
        in->rect[3] = 1.0f - 2.0f * (float)by1 / (float)dst_height;
        in->meta[0] = e->tile;
        in->meta[1] = e->w;
        in->meta[2] = e->h;
        in->meta[3] = e->flags |
            (e->semi_transparent != 0u ? DUST_GPU_OBJ_SEMI_INTERNAL : 0u);
        if (affine) {
            in->mat[0] = e->pa;
            in->mat[1] = e->pb;
            in->mat[2] = e->pc;
            in->mat[3] = e->pd;
        } else {
            in->mat[0] = 256;
            in->mat[1] = 0;
            in->mat[2] = 0;
            in->mat[3] = 256;
        }
        in->center[0] = (int32_t)e->x + bound_w / 2;
        in->center[1] = (int32_t)e->y + bound_h / 2;
        in->pad[0] = 0;
        in->pad[1] = 0;
    }
    size_t behind_count = 0;
    for (size_t i = 0; i < inst_count; i++) {
        if (is_behind[i]) behind_count++;
    }
    obj_affine_instance *ordered_instances = NULL;
    const obj_affine_instance *draw_instances = instances;
    if (behind_count > 0 && behind_count < inst_count) {
        ordered_instances = malloc(inst_count * sizeof(*ordered_instances));
        if (!ordered_instances) {
            set_error(ctx, "out of memory for ordered affine OBJ instances");
            free(instances);
            free(is_behind);
            return -7;
        }
        size_t bi = 0, ai = behind_count;
        for (size_t i = 0; i < inst_count; i++) {
            if (is_behind[i]) {
                ordered_instances[bi++] = instances[i];
            } else {
                ordered_instances[ai++] = instances[i];
            }
        }
        draw_instances = ordered_instances;
    }
    free(is_behind);
    is_behind = NULL;

    int rc = -1;
    uint8_t *map_padded = NULL;
    uint64_t map_padded_bytes = 0;
    WGPUBuffer bg_tile_buf = NULL;
    WGPUBuffer bg_palette_buf = NULL;
    WGPUBuffer bg_map_buf = NULL;
    WGPUBuffer obj_tile_buf = NULL;
    WGPUBuffer obj_palette_buf = NULL;
    WGPUBuffer instance_buf = NULL;
    WGPUBindGroup bg_bind_group = NULL;
    WGPUBindGroup obj_bind_group = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    if (with_bg) {
        uint64_t map_bytes = map_need * 2u;
        if (map_bytes > SIZE_MAX - 3u) {
            set_error(ctx, "BG map buffer too large");
            goto done;
        }
        map_padded_bytes = (map_bytes + 3u) & ~(uint64_t)3u;
        map_padded = calloc(1, (size_t)map_padded_bytes);
        if (!map_padded) {
            set_error(ctx, "out of memory for tilemap padding");
            goto done;
        }
        memcpy(map_padded, map, (size_t)map_bytes);

        uint32_t params[8] = {
            map_width, map_height, scroll_x, scroll_y,
            (uint32_t)backdrop_bgr555,
            bg_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
            behind_count > 0 ? 1u : 0u, 0u,
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->bg_params, 0, params, sizeof(params));

        WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
        buf_desc.size = (uint64_t)bg_tile_data_len;
        bg_tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_tile_buf) {
            set_error(ctx, "failed to create BG tile data buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_tile_buf, 0, bg_tile_data, bg_tile_data_len);
        buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
        bg_palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_palette_buf) {
            set_error(ctx, "failed to create BG palette buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_palette_buf, 0, bg_palette, DUST_GPU_BG_PALETTE_BYTES);
        buf_desc.size = map_padded_bytes;
        bg_map_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
        if (!bg_map_buf) {
            set_error(ctx, "failed to create BG map buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(ctx->queue, bg_map_buf, 0, map_padded, (size_t)map_padded_bytes);

        WGPUBindGroupEntry bg_entries[4];
        for (size_t i = 0; i < 4; i++) {
            bg_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            bg_entries[i].binding = (uint32_t)i;
        }
        bg_entries[0].buffer = bg_tile_buf;
        bg_entries[0].size = (uint64_t)bg_tile_data_len;
        bg_entries[1].buffer = bg_palette_buf;
        bg_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
        bg_entries[2].buffer = bg_map_buf;
        bg_entries[2].size = map_padded_bytes;
        bg_entries[3].buffer = ctx->bg_params;
        bg_entries[3].size = DUST_GPU_BG_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = ctx->bg_bgl;
        bg_desc.entryCount = 4;
        bg_desc.entries = bg_entries;
        bg_bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!bg_bind_group) {
            set_error(ctx, "failed to create BG bind group");
            goto done;
        }
    }

    uint32_t obj_params[4] = { obj_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u, 0u, 0u, 0u };
    wgpuQueueWriteBuffer(ctx->queue, ctx->obj_params, 0, obj_params, sizeof(obj_params));

    WGPUBufferDescriptor obj_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    obj_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    obj_desc.size = (uint64_t)obj_tile_data_len;
    obj_tile_buf = wgpuDeviceCreateBuffer(ctx->device, &obj_desc);
    if (!obj_tile_buf) {
        set_error(ctx, "failed to create OBJ tile data buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, obj_tile_buf, 0, obj_tile_data, obj_tile_data_len);
    obj_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    obj_palette_buf = wgpuDeviceCreateBuffer(ctx->device, &obj_desc);
    if (!obj_palette_buf) {
        set_error(ctx, "failed to create OBJ palette buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, obj_palette_buf, 0, obj_palette, DUST_GPU_BG_PALETTE_BYTES);

    WGPUBindGroupEntry obj_entries[3];
    for (size_t i = 0; i < 3; i++) {
        obj_entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        obj_entries[i].binding = (uint32_t)i;
    }
    obj_entries[0].buffer = obj_tile_buf;
    obj_entries[0].size = (uint64_t)obj_tile_data_len;
    obj_entries[1].buffer = obj_palette_buf;
    obj_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    obj_entries[2].buffer = ctx->obj_params;
    obj_entries[2].size = DUST_GPU_OBJ_PARAM_SIZE;
    WGPUBindGroupDescriptor obj_bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    obj_bg_desc.layout = ctx->obj_bgl;
    obj_bg_desc.entryCount = 3;
    obj_bg_desc.entries = obj_entries;
    obj_bind_group = wgpuDeviceCreateBindGroup(ctx->device, &obj_bg_desc);
    if (!obj_bind_group) {
        set_error(ctx, "failed to create affine OBJ bind group");
        goto done;
    }

    if (inst_count > 0) {
        WGPUBufferDescriptor ib_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        ib_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
        ib_desc.size = (uint64_t)inst_count * sizeof(obj_affine_instance);
        instance_buf = wgpuDeviceCreateBuffer(ctx->device, &ib_desc);
        if (!instance_buf) {
            set_error(ctx, "failed to create affine OBJ instance buffer");
            goto done;
        }
        wgpuQueueWriteBuffer(
            ctx->queue, instance_buf, 0, draw_instances, (size_t)ib_desc.size);
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    uint32_t abr5 = backdrop_bgr555 & 31u;
    uint32_t abg5 = (backdrop_bgr555 >> 5u) & 31u;
    uint32_t abb5 = (backdrop_bgr555 >> 10u) & 31u;
    attachment.clearValue = (WGPUColor){
        .r = (double)((abr5 << 3u) | (abr5 >> 2u)) / 255.0,
        .g = (double)((abg5 << 3u) | (abg5 >> 2u)) / 255.0,
        .b = (double)((abb5 << 3u) | (abb5 >> 2u)) / 255.0,
        .a = 1.0,
    };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin affine OBJ render pass");
        goto done;
    }
    WGPURenderPipeline obj_pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->obj_affine_pipeline_bgra
        : ctx->obj_affine_pipeline_rgba;
    if (with_bg) {
        if (behind_count > 0 && inst_count > 0) {
            wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(
                pass, 0, instance_buf, 0,
                (uint64_t)behind_count * sizeof(obj_affine_instance));
            wgpuRenderPassEncoderDraw(pass, 6, (uint32_t)behind_count, 0, 0);
        }
        WGPURenderPipeline bg_pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
            ? ctx->bg_pipeline_bgra
            : ctx->bg_pipeline_rgba;
        wgpuRenderPassEncoderSetPipeline(pass, bg_pipeline);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, bg_bind_group, 0, NULL);
        wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
        if (inst_count > behind_count) {
            uint32_t above = (uint32_t)(inst_count - behind_count);
            wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(
                pass, 0, instance_buf,
                (uint64_t)behind_count * sizeof(obj_affine_instance),
                (uint64_t)above * sizeof(obj_affine_instance));
            wgpuRenderPassEncoderDraw(pass, 6, above, 0, 0);
        }
    } else if (inst_count > 0) {
        wgpuRenderPassEncoderSetPipeline(pass, obj_pipeline);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, obj_bind_group, 0, NULL);
        wgpuRenderPassEncoderSetVertexBuffer(
            pass, 0, instance_buf, 0,
            (uint64_t)inst_count * sizeof(obj_affine_instance));
        wgpuRenderPassEncoderDraw(pass, 6, (uint32_t)inst_count, 0, 0);
    }
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    free(ordered_instances);
    free(instances);
    free(map_padded);
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (obj_bind_group) wgpuBindGroupRelease(obj_bind_group);
    if (instance_buf) wgpuBufferRelease(instance_buf);
    if (obj_palette_buf) wgpuBufferRelease(obj_palette_buf);
    if (obj_tile_buf) wgpuBufferRelease(obj_tile_buf);
    if (bg_bind_group) wgpuBindGroupRelease(bg_bind_group);
    if (bg_map_buf) wgpuBufferRelease(bg_map_buf);
    if (bg_palette_buf) wgpuBufferRelease(bg_palette_buf);
    if (bg_tile_buf) wgpuBufferRelease(bg_tile_buf);
    return rc;
}

int dust_gpu_render_objs_affine(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    return render_obj_affine_scene(
        ctx, false,
        NULL, 0u, 0u, NULL, 0u, NULL, 0u, 0u, 0u, 0u, 0u,
        tile_data, tile_data_len, bpp, palette, palette_len,
        oam, oam_count, backdrop_bgr555,
        dst_pixels, dst_len, dst_width, dst_height, dst_format);
}

int dust_gpu_render_bg_objs_affine(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    return render_obj_affine_scene(
        ctx, true,
        bg_tile_data, bg_tile_data_len, bg_bpp, bg_palette, bg_palette_len,
        map, map_len, map_width, map_height, scroll_x, scroll_y,
        obj_tile_data, obj_tile_data_len, obj_bpp, obj_palette, obj_palette_len,
        oam, oam_count, backdrop_bgr555,
        dst_pixels, dst_len, dst_width, dst_height, dst_format);
}

static int validate_edge_inputs(
    struct dust_gpu_context *ctx, size_t vertex_count,
    const uint32_t *polygon_ids, size_t polygon_id_count,
    const dust_gpu_edge *edge
) {
    if (!edge) return 0;
    if (!edge_valid(edge)) {
        set_error(ctx, "invalid edge parameters");
        return -6;
    }
    if (vertex_count > SIZE_MAX / sizeof(edge_vertex)) {
        set_error(ctx, "invalid vertex count");
        return -6;
    }
    if (vertex_count == 0u) {
        if (polygon_id_count != 0u) {
            set_error(ctx, "polygon id count mismatch");
            return -6;
        }
        return 0;
    }
    if (!polygon_ids) {
        set_error(ctx, "null polygon id buffer");
        return -2;
    }
    if (polygon_id_count != vertex_count / 3u) {
        set_error(ctx, "polygon id count mismatch");
        return -6;
    }
    for (size_t i = 0; i < polygon_id_count; i++) {
        if (polygon_ids[i] == 0u) {
            set_error(ctx, "polygon id 0 is reserved");
            return -6;
        }
    }
    return 0;
}

static int write_edge_vertices(
    struct dust_gpu_context *ctx, WGPUBuffer vertex_buffer,
    const dust_gpu_vertex_3d *vertices, size_t vertex_count,
    const uint32_t *polygon_ids
) {
    size_t bytes = vertex_count * sizeof(edge_vertex);
    edge_vertex *packed = malloc(bytes);
    if (!packed) {
        set_error(ctx, "failed to allocate edge vertex buffer data");
        return -1;
    }
    for (size_t i = 0; i < vertex_count; i++) {
        packed[i].v = vertices[i];
        packed[i].id = polygon_ids[i / 3u];
    }
    wgpuQueueWriteBuffer(ctx->queue, vertex_buffer, 0, packed, bytes);
    free(packed);
    return 0;
}

static int run_edge_postprocess(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTextureView scene_view, WGPUTextureView id_view,
    WGPUTextureView depth_view, WGPUTextureView dst_view,
    const dust_gpu_edge *edge, uint32_t width, uint32_t height,
    dust_gpu_pixel_format dst_format
) {
    edge_uniform u;
    u.color[0] = (float)((edge->color_rgb8 >> 16u) & 0xFFu) / 255.0f;
    u.color[1] = (float)((edge->color_rgb8 >> 8u) & 0xFFu) / 255.0f;
    u.color[2] = (float)(edge->color_rgb8 & 0xFFu) / 255.0f;
    u.color[3] = edge->alpha;
    u.depth_threshold = edge->depth_threshold;
    u.width = width;
    u.height = height;
    u.enabled = edge->enabled;
    wgpuQueueWriteBuffer(ctx->queue, ctx->edge_params, 0, &u, sizeof(u));

    WGPUBindGroupEntry entries[4];
    entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].textureView = scene_view;
    entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].textureView = id_view;
    entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[2].binding = 2;
    entries[2].textureView = depth_view;
    entries[3] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[3].binding = 3;
    entries[3].buffer = ctx->edge_params;
    entries[3].size = DUST_GPU_EDGE_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->edge_bgl;
    bg_desc.entryCount = 4;
    bg_desc.entries = entries;
    WGPUBindGroup bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create 3D edge bind group");
        return -1;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){ 0.0, 0.0, 0.0, 1.0 };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        wgpuBindGroupRelease(bind_group);
        set_error(ctx, "failed to begin 3D edge post-process pass");
        return -1;
    }
    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->edge_pipeline_bgra : ctx->edge_pipeline_rgba;
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    wgpuBindGroupRelease(bind_group);
    return 0;
}

static bool brightness_fields_valid(const dust_gpu_brightness *b) {
    return b->mode <= (uint32_t)DUST_GPU_BRIGHTNESS_DECREASE && b->evy <= 16u;
}

static bool blend_fields_valid(const dust_gpu_blend *b) {
    return b->enabled <= 1u && b->force_alpha_blend <= 1u &&
           b->eva <= 16u && b->evb <= 16u;
}

static bool mosaic_fields_valid(const dust_gpu_mosaic *m) {
    return m->bg_h <= 16u && m->bg_v <= 16u &&
           m->obj_h <= 16u && m->obj_v <= 16u;
}

static uint32_t mosaic_pack(uint32_t h, uint32_t v) {
    return (h & 0xffu) | ((v & 0xffu) << 8);
}

static int run_brightness_postprocess(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTextureView src_view, WGPUTextureView dst_view,
    const dust_gpu_brightness *brightness, uint32_t width, uint32_t height,
    dust_gpu_pixel_format dst_format
) {
    uint32_t u[4] = { brightness->mode, brightness->evy, width, height };
    wgpuQueueWriteBuffer(ctx->queue, ctx->brightness_params, 0, u, sizeof(u));

    WGPUBindGroupEntry entries[2];
    entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].textureView = src_view;
    entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].buffer = ctx->brightness_params;
    entries[1].size = DUST_GPU_BRIGHTNESS_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->brightness_bgl;
    bg_desc.entryCount = 2;
    bg_desc.entries = entries;
    WGPUBindGroup bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create brightness bind group");
        return -1;
    }

    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = dst_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    attachment.clearValue = (WGPUColor){ 0.0, 0.0, 0.0, 1.0 };
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        wgpuBindGroupRelease(bind_group);
        set_error(ctx, "failed to begin brightness post-process pass");
        return -1;
    }
    WGPURenderPipeline pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
        ? ctx->brightness_pipeline_bgra : ctx->brightness_pipeline_rgba;
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    wgpuBindGroupRelease(bind_group);
    return 0;
}

static int render_3d_common(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!dst_pixels || (vertex_count > 0 && !vertices)) {
        set_error(ctx, "null buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (vertex_count % 3u != 0 || vertex_count / 3u > UINT32_MAX ||
        vertex_count > SIZE_MAX / sizeof(dust_gpu_vertex_3d)) {
        set_error(ctx, "invalid vertex count");
        return -6;
    }
    if (blend > 1u) {
        set_error(ctx, "invalid blend mode");
        return -6;
    }
    if (!valid_cull_mode(cull_mode)) {
        set_error(ctx, "invalid cull mode");
        return -6;
    }
    if (fog && !fog_valid(fog)) {
        set_error(ctx, "invalid fog parameters");
        return -6;
    }
    int edge_rc = validate_edge_inputs(
        ctx, vertex_count, polygon_ids, polygon_id_count, edge);
    if (edge_rc != 0) return edge_rc;
    if ((texture_width == 0) != (texture_height == 0)) {
        set_error(ctx, "texture dimensions must both be zero or nonzero");
        return -3;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    bool textured = texture_width != 0;
    uint64_t tex_need = 0;
    if (textured) {
        if (!texture_pixels) {
            set_error(ctx, "null texture buffer");
            return -2;
        }
        if (!valid_format(texture_format)) {
            set_error(ctx, "unsupported pixel format");
            return -4;
        }
        if (!image_dims_in_range(texture_width, texture_height)) {
            set_error(ctx, "texture dimensions too large");
            return -3;
        }
        tex_need = (uint64_t)texture_width * (uint64_t)texture_height * 4u;
        if (texture_len < tex_need) {
            set_error(ctx, "texture buffer too small");
            return -5;
        }
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }

    int rc = -1;
    WGPUBuffer vertex_buffer = NULL;
    WGPUTexture tex_tex = NULL;
    WGPUTextureView tex_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUTexture depth_tex = NULL;
    WGPUTextureView depth_view = NULL;
    WGPUTexture edge_color_tex = NULL;
    WGPUTextureView edge_color_view = NULL;
    WGPUTexture edge_id_tex = NULL;
    WGPUTextureView edge_id_view = NULL;
    WGPUTexture edge_depth_tex = NULL;
    WGPUTextureView edge_depth_view = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    if (vertex_count > 0) {
        size_t vstride = edge ? sizeof(edge_vertex) : sizeof(dust_gpu_vertex_3d);
        uint64_t vbytes = (uint64_t)vertex_count * vstride;
        WGPUBufferDescriptor vb_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        vb_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
        vb_desc.size = vbytes;
        vertex_buffer = wgpuDeviceCreateBuffer(ctx->device, &vb_desc);
        if (!vertex_buffer) {
            set_error(ctx, "failed to create 3D vertex buffer");
            goto done;
        }
        if (edge) {
            if (write_edge_vertices(ctx, vertex_buffer, vertices, vertex_count,
                                    polygon_ids) != 0) {
                goto done;
            }
        } else {
            wgpuQueueWriteBuffer(ctx->queue, vertex_buffer, 0, vertices, (size_t)vbytes);
        }
    }

    if (fog) write_fog_uniform(ctx, fog);
    if (textured) {
        tex_tex = create_texture(
            ctx, texture_width, texture_height, texture_format_for(texture_format),
            WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
        if (!tex_tex) {
            set_error(ctx, "failed to create 3D texture");
            goto done;
        }
        tex_view = wgpuTextureCreateView(tex_tex, NULL);
        if (!tex_view) {
            set_error(ctx, "failed to create 3D texture view");
            goto done;
        }
        WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        upload_dst.texture = tex_tex;
        WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
        upload_layout.offset = 0;
        upload_layout.bytesPerRow = texture_width * 4u;
        upload_layout.rowsPerImage = texture_height;
        WGPUExtent3D upload_extent = {
            .width = texture_width, .height = texture_height, .depthOrArrayLayers = 1,
        };
        wgpuQueueWriteTexture(
            ctx->queue, &upload_dst, texture_pixels, (size_t)tex_need,
            &upload_layout, &upload_extent);

        WGPUBindGroupEntry bind_entries[3];
        bind_entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entries[0].binding = 0;
        bind_entries[0].textureView = tex_view;
        bind_entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entries[1].binding = 1;
        bind_entries[1].sampler = ctx->sampler;
        uint32_t entry_count = 2;
        if (fog) {
            bind_entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            bind_entries[2].binding = 2;
            bind_entries[2].buffer = ctx->geom_fog_params;
            bind_entries[2].size = DUST_GPU_FOG_PARAM_SIZE;
            entry_count = 3;
        }
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = fog ? ctx->geom_fog_tex_bgl : ctx->geom_bgl;
        bg_desc.entryCount = entry_count;
        bg_desc.entries = bind_entries;
        bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!bind_group) {
            set_error(ctx, "failed to create 3D texture bind group");
            goto done;
        }
    } else if (fog) {
        WGPUBindGroupEntry bind_entry =
            (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entry.binding = 2;
        bind_entry.buffer = ctx->geom_fog_params;
        bind_entry.size = DUST_GPU_FOG_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = ctx->geom_fog_solid_bgl;
        bg_desc.entryCount = 1;
        bg_desc.entries = &bind_entry;
        bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!bind_group) {
            set_error(ctx, "failed to create 3D fog bind group");
            goto done;
        }
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }
    depth_tex = create_texture(
        ctx, dst_width, dst_height, WGPUTextureFormat_Depth32Float,
        WGPUTextureUsage_RenderAttachment);
    if (!depth_tex) {
        set_error(ctx, "failed to create depth texture");
        goto done;
    }
    depth_view = wgpuTextureCreateView(depth_tex, NULL);
    if (!depth_view) {
        set_error(ctx, "failed to create depth texture view");
        goto done;
    }
    if (edge) {
        edge_color_tex = create_texture(
            ctx, dst_width, dst_height, texture_format_for(dst_format),
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_color_tex) {
            set_error(ctx, "failed to create edge color target");
            goto done;
        }
        edge_color_view = wgpuTextureCreateView(edge_color_tex, NULL);
        if (!edge_color_view) {
            set_error(ctx, "failed to create edge color target view");
            goto done;
        }
        edge_id_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Uint,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_id_tex) {
            set_error(ctx, "failed to create edge id target");
            goto done;
        }
        edge_id_view = wgpuTextureCreateView(edge_id_tex, NULL);
        if (!edge_id_view) {
            set_error(ctx, "failed to create edge id target view");
            goto done;
        }
        edge_depth_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Float,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_depth_tex) {
            set_error(ctx, "failed to create edge depth target");
            goto done;
        }
        edge_depth_view = wgpuTextureCreateView(edge_depth_tex, NULL);
        if (!edge_depth_view) {
            set_error(ctx, "failed to create edge depth target view");
            goto done;
        }
    }

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachments[3];
    attachments[0] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachments[0].view = edge ? edge_color_view : dst_view;
    attachments[0].loadOp = WGPULoadOp_Clear;
    attachments[0].storeOp = WGPUStoreOp_Store;
    attachments[0].clearValue = (WGPUColor){
        .r = (double)((clear_rgba >> 24) & 0xFFu) / 255.0,
        .g = (double)((clear_rgba >> 16) & 0xFFu) / 255.0,
        .b = (double)((clear_rgba >> 8) & 0xFFu) / 255.0,
        .a = (double)(clear_rgba & 0xFFu) / 255.0,
    };
    uint32_t attachment_count = 1u;
    if (edge) {
        attachments[1] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[1].view = edge_id_view;
        attachments[1].loadOp = WGPULoadOp_Clear;
        attachments[1].storeOp = WGPUStoreOp_Store;
        attachments[1].clearValue = (WGPUColor){ 0.0, 0.0, 0.0, 0.0 };
        attachments[2] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[2].view = edge_depth_view;
        attachments[2].loadOp = WGPULoadOp_Clear;
        attachments[2].storeOp = WGPUStoreOp_Store;
        attachments[2].clearValue = (WGPUColor){ 1.0, 0.0, 0.0, 0.0 };
        attachment_count = 3u;
    }
    WGPURenderPassDepthStencilAttachment depth_attachment =
        WGPU_RENDER_PASS_DEPTH_STENCIL_ATTACHMENT_INIT;
    depth_attachment.view = depth_view;
    depth_attachment.depthLoadOp = WGPULoadOp_Clear;
    depth_attachment.depthStoreOp = WGPUStoreOp_Store;
    depth_attachment.depthClearValue = 1.0f;
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = attachment_count;
    pass_desc.colorAttachments = attachments;
    pass_desc.depthStencilAttachment = &depth_attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin 3D render pass");
        goto done;
    }
    WGPURenderPipeline pipeline = edge
        ? ctx->geom_edge_pipeline[cull_mode][textured ? 1 : 0][blend ? 1 : 0]
                                   [dst_format == DUST_GPU_PIXEL_BGRA8 ? 1 : 0]
        : (fog ? ctx->geom_fog_pipeline : ctx->geom_pipeline)
            [cull_mode][textured ? 1 : 0][blend ? 1 : 0]
            [dst_format == DUST_GPU_PIXEL_BGRA8 ? 1 : 0];
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    if (bind_group) wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    if (vertex_count > 0) {
        wgpuRenderPassEncoderSetVertexBuffer(
            pass, 0, vertex_buffer, 0,
            (uint64_t)vertex_count * (edge ? sizeof(edge_vertex) : sizeof(dust_gpu_vertex_3d)));
        wgpuRenderPassEncoderDraw(pass, (uint32_t)vertex_count, 1, 0, 0);
    }
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;
    if (edge && run_edge_postprocess(
            ctx, encoder, edge_color_view, edge_id_view, edge_depth_view,
            dst_view, edge, dst_width, dst_height, dst_format) != 0) {
        goto done;
    }

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (edge_depth_view) wgpuTextureViewRelease(edge_depth_view);
    if (edge_depth_tex) { wgpuTextureDestroy(edge_depth_tex); wgpuTextureRelease(edge_depth_tex); }
    if (edge_id_view) wgpuTextureViewRelease(edge_id_view);
    if (edge_id_tex) { wgpuTextureDestroy(edge_id_tex); wgpuTextureRelease(edge_id_tex); }
    if (edge_color_view) wgpuTextureViewRelease(edge_color_view);
    if (edge_color_tex) { wgpuTextureDestroy(edge_color_tex); wgpuTextureRelease(edge_color_tex); }
    if (depth_view) wgpuTextureViewRelease(depth_view);
    if (depth_tex) { wgpuTextureDestroy(depth_tex); wgpuTextureRelease(depth_tex); }
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (tex_view) wgpuTextureViewRelease(tex_view);
    if (tex_tex) { wgpuTextureDestroy(tex_tex); wgpuTextureRelease(tex_tex); }
    if (vertex_buffer) wgpuBufferRelease(vertex_buffer);
    return rc;
}

int dust_gpu_render_3d(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    return render_3d_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_pixels, texture_len,
        texture_width, texture_height, texture_format, blend, clear_rgba,
        NULL, NULL, dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

int dust_gpu_render_3d_cull(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
) {
    return render_3d_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_pixels, texture_len,
        texture_width, texture_height, texture_format, blend, clear_rgba,
        NULL, NULL, dst_pixels, dst_len, dst_width, dst_height, dst_format,
        cull_mode);
}

int dust_gpu_render_3d_fog(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!fog) {
        set_error(ctx, "null fog descriptor");
        return -2;
    }
    return render_3d_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_pixels, texture_len,
        texture_width, texture_height, texture_format, blend, clear_rgba,
        fog, NULL, dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

int dust_gpu_render_3d_edge(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!edge) {
        set_error(ctx, "null edge descriptor");
        return -2;
    }
    return render_3d_common(
        gpu, vertices, vertex_count, polygon_ids, polygon_id_count,
        texture_pixels, texture_len, texture_width, texture_height,
        texture_format, blend, clear_rgba, NULL, edge,
        dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

static int render_3d_paletted_common(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!dst_pixels || (vertex_count > 0 && !vertices) || !texture_data || !palette) {
        set_error(ctx, "null buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0 ||
        texture_width == 0 || texture_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!image_dims_in_range(dst_width, dst_height) ||
        !image_dims_in_range(texture_width, texture_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (vertex_count % 3u != 0 || vertex_count / 3u > UINT32_MAX ||
        vertex_count > SIZE_MAX / sizeof(dust_gpu_vertex_3d)) {
        set_error(ctx, "invalid vertex count");
        return -6;
    }
    if (blend > 1u) {
        set_error(ctx, "invalid blend mode");
        return -6;
    }
    if (!valid_cull_mode(cull_mode)) {
        set_error(ctx, "invalid cull mode");
        return -6;
    }
    if (fog && !fog_valid(fog)) {
        set_error(ctx, "invalid fog parameters");
        return -6;
    }
    int edge_rc = validate_edge_inputs(
        ctx, vertex_count, polygon_ids, polygon_id_count, edge);
    if (edge_rc != 0) return edge_rc;
    if (bpp != DUST_GPU_TILE_BPP_4 && bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported tile bpp");
        return -6;
    }
    if (palette_len != 256u) {
        set_error(ctx, "palette must have 256 entries");
        return -5;
    }
    if (palette_bank > 15u) {
        set_error(ctx, "invalid palette bank");
        return -6;
    }
    if (tex_wrap != DUST_GPU_3D_TEX_CLAMP && tex_wrap != DUST_GPU_3D_TEX_WRAP) {
        set_error(ctx, "invalid texcoord wrap mode");
        return -6;
    }
    uint32_t packed_width = bpp == DUST_GPU_TILE_BPP_4
        ? (uint32_t)(((uint64_t)texture_width + 1u) / 2u)
        : texture_width;
    uint64_t tex_need = (uint64_t)packed_width * (uint64_t)texture_height;
    if (texture_len < tex_need) {
        set_error(ctx, "texture buffer too small");
        return -5;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }

    int rc = -1;
    WGPUBuffer vertex_buffer = NULL;
    WGPUBuffer palette_buf = NULL;
    WGPUTexture tex_tex = NULL;
    WGPUTextureView tex_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUTexture depth_tex = NULL;
    WGPUTextureView depth_view = NULL;
    WGPUTexture edge_color_tex = NULL;
    WGPUTextureView edge_color_view = NULL;
    WGPUTexture edge_id_tex = NULL;
    WGPUTextureView edge_id_view = NULL;
    WGPUTexture edge_depth_tex = NULL;
    WGPUTextureView edge_depth_view = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPURenderPassEncoder pass = NULL;

    if (vertex_count > 0) {
        size_t vstride = edge ? sizeof(edge_vertex) : sizeof(dust_gpu_vertex_3d);
        uint64_t vbytes = (uint64_t)vertex_count * vstride;
        WGPUBufferDescriptor vb_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        vb_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
        vb_desc.size = vbytes;
        vertex_buffer = wgpuDeviceCreateBuffer(ctx->device, &vb_desc);
        if (!vertex_buffer) {
            set_error(ctx, "failed to create 3D vertex buffer");
            goto done;
        }
        if (edge) {
            if (write_edge_vertices(ctx, vertex_buffer, vertices, vertex_count,
                                    polygon_ids) != 0) {
                goto done;
            }
        } else {
            wgpuQueueWriteBuffer(ctx->queue, vertex_buffer, 0, vertices, (size_t)vbytes);
        }
    }

    tex_tex = create_texture(
        ctx, packed_width, texture_height, WGPUTextureFormat_R8Uint,
        WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
    if (!tex_tex) {
        set_error(ctx, "failed to create paletted 3D texture");
        goto done;
    }
    tex_view = wgpuTextureCreateView(tex_tex, NULL);
    if (!tex_view) {
        set_error(ctx, "failed to create paletted 3D texture view");
        goto done;
    }
    WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    upload_dst.texture = tex_tex;
    WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    upload_layout.offset = 0;
    upload_layout.bytesPerRow = packed_width;
    upload_layout.rowsPerImage = texture_height;
    WGPUExtent3D upload_extent = {
        .width = packed_width, .height = texture_height, .depthOrArrayLayers = 1,
    };
    wgpuQueueWriteTexture(
        ctx->queue, &upload_dst, texture_data, (size_t)tex_need,
        &upload_layout, &upload_extent);

    WGPUBufferDescriptor pal_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    pal_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    pal_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    palette_buf = wgpuDeviceCreateBuffer(ctx->device, &pal_desc);
    if (!palette_buf) {
        set_error(ctx, "failed to create paletted 3D palette buffer");
        goto done;
    }
    wgpuQueueWriteBuffer(ctx->queue, palette_buf, 0, palette, DUST_GPU_BG_PALETTE_BYTES);

    uint32_t params[8] = {
        texture_width, texture_height,
        bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
        palette_bank, tex_wrap, 0u, 0u, 0u,
    };
    wgpuQueueWriteBuffer(ctx->queue, ctx->geom_pal_params, 0, params, sizeof(params));
    if (fog) write_fog_uniform(ctx, fog);

    WGPUBindGroupEntry bind_entries[4];
    bind_entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[0].binding = 0;
    bind_entries[0].textureView = tex_view;
    bind_entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[1].binding = 1;
    bind_entries[1].buffer = palette_buf;
    bind_entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    bind_entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[2].binding = 2;
    bind_entries[2].buffer = ctx->geom_pal_params;
    bind_entries[2].size = DUST_GPU_GEOM_PAL_PARAM_SIZE;
    uint32_t entry_count = 3;
    if (fog) {
        bind_entries[3] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        bind_entries[3].binding = 3;
        bind_entries[3].buffer = ctx->geom_fog_params;
        bind_entries[3].size = DUST_GPU_FOG_PARAM_SIZE;
        entry_count = 4;
    }
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = fog ? ctx->geom_pal_fog_bgl : ctx->geom_pal_bgl;
    bg_desc.entryCount = entry_count;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create paletted 3D bind group");
        goto done;
    }

    dst_tex = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create render target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create render target view");
        goto done;
    }
    depth_tex = create_texture(
        ctx, dst_width, dst_height, WGPUTextureFormat_Depth32Float,
        WGPUTextureUsage_RenderAttachment);
    if (!depth_tex) {
        set_error(ctx, "failed to create depth texture");
        goto done;
    }
    depth_view = wgpuTextureCreateView(depth_tex, NULL);
    if (!depth_view) {
        set_error(ctx, "failed to create depth texture view");
        goto done;
    }
    if (edge) {
        edge_color_tex = create_texture(
            ctx, dst_width, dst_height, texture_format_for(dst_format),
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_color_tex) {
            set_error(ctx, "failed to create edge color target");
            goto done;
        }
        edge_color_view = wgpuTextureCreateView(edge_color_tex, NULL);
        if (!edge_color_view) {
            set_error(ctx, "failed to create edge color target view");
            goto done;
        }
        edge_id_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Uint,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_id_tex) {
            set_error(ctx, "failed to create edge id target");
            goto done;
        }
        edge_id_view = wgpuTextureCreateView(edge_id_tex, NULL);
        if (!edge_id_view) {
            set_error(ctx, "failed to create edge id target view");
            goto done;
        }
        edge_depth_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Float,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_depth_tex) {
            set_error(ctx, "failed to create edge depth target");
            goto done;
        }
        edge_depth_view = wgpuTextureCreateView(edge_depth_tex, NULL);
        if (!edge_depth_view) {
            set_error(ctx, "failed to create edge depth target view");
            goto done;
        }
    }

    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPURenderPassColorAttachment attachments[3];
    attachments[0] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachments[0].view = edge ? edge_color_view : dst_view;
    attachments[0].loadOp = WGPULoadOp_Clear;
    attachments[0].storeOp = WGPUStoreOp_Store;
    attachments[0].clearValue = (WGPUColor){
        .r = (double)((clear_rgba >> 24) & 0xFFu) / 255.0,
        .g = (double)((clear_rgba >> 16) & 0xFFu) / 255.0,
        .b = (double)((clear_rgba >> 8) & 0xFFu) / 255.0,
        .a = (double)(clear_rgba & 0xFFu) / 255.0,
    };
    uint32_t attachment_count = 1u;
    if (edge) {
        attachments[1] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[1].view = edge_id_view;
        attachments[1].loadOp = WGPULoadOp_Clear;
        attachments[1].storeOp = WGPUStoreOp_Store;
        attachments[1].clearValue = (WGPUColor){ 0.0, 0.0, 0.0, 0.0 };
        attachments[2] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[2].view = edge_depth_view;
        attachments[2].loadOp = WGPULoadOp_Clear;
        attachments[2].storeOp = WGPUStoreOp_Store;
        attachments[2].clearValue = (WGPUColor){ 1.0, 0.0, 0.0, 0.0 };
        attachment_count = 3u;
    }
    WGPURenderPassDepthStencilAttachment depth_attachment =
        WGPU_RENDER_PASS_DEPTH_STENCIL_ATTACHMENT_INIT;
    depth_attachment.view = depth_view;
    depth_attachment.depthLoadOp = WGPULoadOp_Clear;
    depth_attachment.depthStoreOp = WGPUStoreOp_Store;
    depth_attachment.depthClearValue = 1.0f;
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = attachment_count;
    pass_desc.colorAttachments = attachments;
    pass_desc.depthStencilAttachment = &depth_attachment;
    pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) {
        set_error(ctx, "failed to begin paletted 3D render pass");
        goto done;
    }
    WGPURenderPipeline pipeline = edge
        ? ctx->geom_pal_edge_pipeline[cull_mode][blend ? 1 : 0]
                                    [dst_format == DUST_GPU_PIXEL_BGRA8 ? 1 : 0]
        : (fog ? ctx->geom_pal_fog_pipeline : ctx->geom_pal_pipeline)
            [cull_mode][blend ? 1 : 0][dst_format == DUST_GPU_PIXEL_BGRA8 ? 1 : 0];
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    if (vertex_count > 0) {
        wgpuRenderPassEncoderSetVertexBuffer(
            pass, 0, vertex_buffer, 0,
            (uint64_t)vertex_count * (edge ? sizeof(edge_vertex) : sizeof(dust_gpu_vertex_3d)));
        wgpuRenderPassEncoderDraw(pass, (uint32_t)vertex_count, 1, 0, 0);
    }
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    pass = NULL;
    if (edge && run_edge_postprocess(
            ctx, encoder, edge_color_view, edge_id_view, edge_depth_view,
            dst_view, edge, dst_width, dst_height, dst_format) != 0) {
        goto done;
    }

    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, dst_width, dst_height);

done:
    if (pass) wgpuRenderPassEncoderRelease(pass);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (edge_depth_view) wgpuTextureViewRelease(edge_depth_view);
    if (edge_depth_tex) { wgpuTextureDestroy(edge_depth_tex); wgpuTextureRelease(edge_depth_tex); }
    if (edge_id_view) wgpuTextureViewRelease(edge_id_view);
    if (edge_id_tex) { wgpuTextureDestroy(edge_id_tex); wgpuTextureRelease(edge_id_tex); }
    if (edge_color_view) wgpuTextureViewRelease(edge_color_view);
    if (edge_color_tex) { wgpuTextureDestroy(edge_color_tex); wgpuTextureRelease(edge_color_tex); }
    if (depth_view) wgpuTextureViewRelease(depth_view);
    if (depth_tex) { wgpuTextureDestroy(depth_tex); wgpuTextureRelease(depth_tex); }
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (palette_buf) wgpuBufferRelease(palette_buf);
    if (tex_view) wgpuTextureViewRelease(tex_view);
    if (tex_tex) { wgpuTextureDestroy(tex_tex); wgpuTextureRelease(tex_tex); }
    if (vertex_buffer) wgpuBufferRelease(vertex_buffer);
    return rc;
}

int dust_gpu_render_3d_paletted(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    return render_3d_paletted_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_data, texture_len,
        texture_width, texture_height, bpp, palette, palette_len,
        palette_bank, tex_wrap, blend, clear_rgba, NULL, NULL,
        dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

int dust_gpu_render_3d_paletted_cull(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
) {
    return render_3d_paletted_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_data, texture_len,
        texture_width, texture_height, bpp, palette, palette_len,
        palette_bank, tex_wrap, blend, clear_rgba, NULL, NULL,
        dst_pixels, dst_len, dst_width, dst_height, dst_format,
        cull_mode);
}

int dust_gpu_render_3d_paletted_fog(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!fog) {
        set_error(ctx, "null fog descriptor");
        return -2;
    }
    return render_3d_paletted_common(
        gpu, vertices, vertex_count, NULL, 0u, texture_data, texture_len,
        texture_width, texture_height, bpp, palette, palette_len,
        palette_bank, tex_wrap, blend, clear_rgba, fog, NULL,
        dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

int dust_gpu_render_3d_paletted_edge(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!edge) {
        set_error(ctx, "null edge descriptor");
        return -2;
    }
    return render_3d_paletted_common(
        gpu, vertices, vertex_count, polygon_ids, polygon_id_count,
        texture_data, texture_len, texture_width, texture_height, bpp,
        palette, palette_len, palette_bank, tex_wrap, blend, clear_rgba,
        NULL, edge, dst_pixels, dst_len, dst_width, dst_height, dst_format,
        DUST_GPU_CULL_NONE);
}

/* ---- Multi-layer scene compositor ---- */

typedef struct {
    bool present;
    bool affine;
    uint64_t tile_bytes;
    uint64_t map_bytes;
    uint8_t *map_padded;
    WGPUBuffer tile_buf;
    WGPUBuffer palette_buf;
    WGPUBuffer map_buf;
    WGPUBindGroup bind_group;
} scene_bg_res;

typedef struct {
    bool present;
    bool affine;
    uint32_t inst_count;
    uint32_t behind_count;
    uint64_t tile_bytes;
    WGPUBuffer instance_buf;
    WGPUBuffer tile_buf;
    WGPUBuffer palette_buf;
    WGPUBindGroup bind_group;
} scene_obj_res;

typedef struct {
    bool present;
    bool textured;
    bool paletted;
    bool blend;
    bool fog;
    bool edge;
    uint32_t cull;
    size_t vertex_count;
    size_t vertex_stride;
    WGPUBuffer vertex_buf;
    WGPUTexture tex_tex;
    WGPUTextureView tex_view;
    WGPUBuffer palette_buf;
    WGPUBindGroup bind_group;
} scene_3d_res;

static void scene_bg_cleanup(scene_bg_res *r) {
    if (r->bind_group) wgpuBindGroupRelease(r->bind_group);
    if (r->map_buf) wgpuBufferRelease(r->map_buf);
    if (r->palette_buf) wgpuBufferRelease(r->palette_buf);
    if (r->tile_buf) wgpuBufferRelease(r->tile_buf);
    free(r->map_padded);
    memset(r, 0, sizeof(*r));
}

static void scene_obj_cleanup(scene_obj_res *r) {
    if (r->bind_group) wgpuBindGroupRelease(r->bind_group);
    if (r->instance_buf) wgpuBufferRelease(r->instance_buf);
    if (r->palette_buf) wgpuBufferRelease(r->palette_buf);
    if (r->tile_buf) wgpuBufferRelease(r->tile_buf);
    memset(r, 0, sizeof(*r));
}

static void scene_3d_cleanup(scene_3d_res *r) {
    if (r->bind_group) wgpuBindGroupRelease(r->bind_group);
    if (r->palette_buf) wgpuBufferRelease(r->palette_buf);
    if (r->tex_view) wgpuTextureViewRelease(r->tex_view);
    if (r->tex_tex) { wgpuTextureDestroy(r->tex_tex); wgpuTextureRelease(r->tex_tex); }
    if (r->vertex_buf) wgpuBufferRelease(r->vertex_buf);
    memset(r, 0, sizeof(*r));
}

static int scene_setup_bg(
    struct dust_gpu_context *ctx, const dust_gpu_scene_desc *d,
    uint32_t dst_width, uint32_t dst_height, bool transparent_index0,
    scene_bg_res *out
) {
    if (d->bg_mode == DUST_GPU_SCENE_BG_NONE) return 0;
    if (d->bg_mode != DUST_GPU_SCENE_BG_TILEMAP &&
        d->bg_mode != DUST_GPU_SCENE_BG_AFFINE) {
        set_error(ctx, "invalid scene BG mode");
        return -6;
    }
    bool affine = d->bg_mode == DUST_GPU_SCENE_BG_AFFINE;
    if (!d->bg_tile_data || !d->bg_palette || !d->bg_map) {
        set_error(ctx, "null scene BG tilemap buffer");
        return -2;
    }
    if (d->bg_bpp != DUST_GPU_TILE_BPP_4 && d->bg_bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported scene BG tile bpp");
        return -6;
    }
    if (affine && d->map_mode > DUST_GPU_AFFINE_CLAMP) {
        set_error(ctx, "invalid scene affine map mode");
        return -6;
    }
    uint64_t tile_bytes = d->bg_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (d->bg_tile_data_len == 0 ||
        (uint64_t)d->bg_tile_data_len % tile_bytes != 0) {
        set_error(ctx, "scene BG tile data length not a multiple of tile size");
        return -5;
    }
    if (d->bg_palette_len != 256u) {
        set_error(ctx, "scene BG palette must have 256 entries");
        return -6;
    }
    if (d->map_width == 0 || d->map_height == 0 ||
        d->map_width > 0x1FFFFFFFu || d->map_height > 0x1FFFFFFFu) {
        set_error(ctx, "invalid scene BG map dimensions");
        return -6;
    }
    uint64_t map_need = (uint64_t)d->map_width * (uint64_t)d->map_height;
    if (map_need > SIZE_MAX / 2u || (uint64_t)d->bg_map_len != map_need) {
        set_error(ctx, "scene BG map entry count does not match dimensions");
        return -5;
    }
    uint64_t map_bytes = map_need * 2u;
    if (map_bytes > SIZE_MAX - 3u) {
        set_error(ctx, "scene BG map buffer too large");
        return -5;
    }
    uint64_t map_padded_bytes = (map_bytes + 3u) & ~(uint64_t)3u;
    uint64_t tile_count = (uint64_t)d->bg_tile_data_len / tile_bytes;
    for (size_t i = 0; i < d->bg_map_len; i++) {
        if ((uint64_t)(d->bg_map[i] & 0x3FFu) >= tile_count) {
            set_error(ctx, "scene BG map tile index out of range");
            return -6;
        }
    }

    out->map_padded = calloc(1, (size_t)map_padded_bytes);
    if (!out->map_padded) {
        set_error(ctx, "out of memory for scene BG map padding");
        return -7;
    }
    memcpy(out->map_padded, d->bg_map, (size_t)map_bytes);

    if (affine) {
        uint32_t params[16] = {
            (uint32_t)d->pa, (uint32_t)d->pb, (uint32_t)d->pc, (uint32_t)d->pd,
            (uint32_t)d->ref_x, (uint32_t)d->ref_y,
            d->map_width, d->map_height,
            dst_width, dst_height,
            (uint32_t)d->backdrop_bgr555,
            d->bg_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
            d->map_mode, transparent_index0 ? 1u : 0u,
            mosaic_pack(d->mosaic.bg_h, d->mosaic.bg_v),
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->affine_params, 0, params, sizeof(params));
    } else {
        uint32_t params[8] = {
            d->map_width, d->map_height, d->scroll_x, d->scroll_y,
            (uint32_t)d->backdrop_bgr555,
            d->bg_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
            transparent_index0 ? 1u : 0u,
            mosaic_pack(d->mosaic.bg_h, d->mosaic.bg_v),
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->bg_params, 0, params, sizeof(params));
    }

    WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    buf_desc.size = (uint64_t)d->bg_tile_data_len;
    out->tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!out->tile_buf) {
        set_error(ctx, "failed to create scene BG tile buffer");
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->tile_buf, 0,
                         d->bg_tile_data, d->bg_tile_data_len);
    buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    out->palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!out->palette_buf) {
        set_error(ctx, "failed to create scene BG palette buffer");
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->palette_buf, 0,
                         d->bg_palette, DUST_GPU_BG_PALETTE_BYTES);
    buf_desc.size = map_padded_bytes;
    out->map_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!out->map_buf) {
        set_error(ctx, "failed to create scene BG map buffer");
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->map_buf, 0,
                         out->map_padded, (size_t)map_padded_bytes);

    WGPUBindGroupEntry entries[4];
    for (size_t i = 0; i < 4; i++) {
        entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
    }
    entries[0].buffer = out->tile_buf;
    entries[0].size = (uint64_t)d->bg_tile_data_len;
    entries[1].buffer = out->palette_buf;
    entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    entries[2].buffer = out->map_buf;
    entries[2].size = map_padded_bytes;
    entries[3].buffer = affine ? ctx->affine_params : ctx->bg_params;
    entries[3].size = affine ? DUST_GPU_AFFINE_PARAM_SIZE : DUST_GPU_BG_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = affine ? ctx->affine_bgl : ctx->bg_bgl;
    bg_desc.entryCount = 4;
    bg_desc.entries = entries;
    out->bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!out->bind_group) {
        set_error(ctx, "failed to create scene BG bind group");
        return -1;
    }
    out->affine = affine;
    out->tile_bytes = (uint64_t)d->bg_tile_data_len;
    out->map_bytes = map_padded_bytes;
    out->present = true;
    return 0;
}

static int scene_setup_3d(
    struct dust_gpu_context *ctx, const dust_gpu_scene_desc *d, scene_3d_res *out
) {
    if (d->vertex_count == 0) return 0;
    if (!d->vertices) {
        set_error(ctx, "null scene 3D vertex buffer");
        return -2;
    }
    if (d->vertex_count % 3u != 0 || d->vertex_count / 3u > UINT32_MAX ||
        d->vertex_count > SIZE_MAX / sizeof(dust_gpu_vertex_3d)) {
        set_error(ctx, "invalid scene 3D vertex count");
        return -6;
    }
    if (d->blend > 1u) {
        set_error(ctx, "invalid scene 3D blend mode");
        return -6;
    }
    if (!valid_cull_mode(d->cull_mode)) {
        set_error(ctx, "invalid scene 3D cull mode");
        return -6;
    }
    if (d->fog && !fog_valid(d->fog)) {
        set_error(ctx, "invalid scene 3D fog parameters");
        return -6;
    }
    int edge_rc = validate_edge_inputs(
        ctx, d->vertex_count, d->polygon_ids, d->polygon_id_count, d->edge);
    if (edge_rc != 0) return edge_rc;
    bool paletted = d->texture_paletted != 0u;
    bool textured = false;
    uint64_t tex_need = 0;
    uint32_t packed_width = 0;
    if (paletted) {
        if (!d->texture_pixels || !d->palette) {
            set_error(ctx, "null scene 3D paletted buffer");
            return -2;
        }
        if (d->texture_width == 0 || d->texture_height == 0) {
            set_error(ctx, "zero scene 3D paletted texture dimension");
            return -3;
        }
        if (!image_dims_in_range(d->texture_width, d->texture_height)) {
            set_error(ctx, "scene 3D texture dimensions too large");
            return -3;
        }
        if (d->texture_bpp != DUST_GPU_TILE_BPP_4 &&
            d->texture_bpp != DUST_GPU_TILE_BPP_8) {
            set_error(ctx, "unsupported scene 3D texture bpp");
            return -6;
        }
        if (d->palette_len != 256u) {
            set_error(ctx, "scene 3D palette must have 256 entries");
            return -5;
        }
        if (d->palette_bank > 15u) {
            set_error(ctx, "invalid scene 3D palette bank");
            return -6;
        }
        if (d->tex_wrap != DUST_GPU_3D_TEX_CLAMP &&
            d->tex_wrap != DUST_GPU_3D_TEX_WRAP) {
            set_error(ctx, "invalid scene 3D texcoord wrap mode");
            return -6;
        }
        packed_width = d->texture_bpp == DUST_GPU_TILE_BPP_4
            ? (uint32_t)(((uint64_t)d->texture_width + 1u) / 2u)
            : d->texture_width;
        tex_need = (uint64_t)packed_width * (uint64_t)d->texture_height;
        if (d->texture_len < tex_need) {
            set_error(ctx, "scene 3D paletted texture buffer too small");
            return -5;
        }
    } else {
        if ((d->texture_width == 0) != (d->texture_height == 0)) {
            set_error(ctx, "scene 3D texture dimensions must both be zero or nonzero");
            return -3;
        }
        textured = d->texture_width != 0;
        if (textured) {
            if (!d->texture_pixels) {
                set_error(ctx, "null scene 3D texture buffer");
                return -2;
            }
            if (!valid_format(d->texture_format)) {
                set_error(ctx, "unsupported scene 3D texture format");
                return -4;
            }
            if (!image_dims_in_range(d->texture_width, d->texture_height)) {
                set_error(ctx, "scene 3D texture dimensions too large");
                return -3;
            }
            tex_need = (uint64_t)d->texture_width * (uint64_t)d->texture_height * 4u;
            if (d->texture_len < tex_need) {
                set_error(ctx, "scene 3D texture buffer too small");
                return -5;
            }
        }
    }

    bool fog = d->fog != NULL;
    bool edge = d->edge != NULL;
    size_t vstride = edge ? sizeof(edge_vertex) : sizeof(dust_gpu_vertex_3d);
    uint64_t vbytes = (uint64_t)d->vertex_count * vstride;
    WGPUBufferDescriptor vb_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    vb_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
    vb_desc.size = vbytes;
    out->vertex_buf = wgpuDeviceCreateBuffer(ctx->device, &vb_desc);
    if (!out->vertex_buf) {
        set_error(ctx, "failed to create scene 3D vertex buffer");
        return -1;
    }
    if (edge) {
        if (write_edge_vertices(ctx, out->vertex_buf, d->vertices,
                                d->vertex_count, d->polygon_ids) != 0) {
            return -1;
        }
    } else {
        wgpuQueueWriteBuffer(ctx->queue, out->vertex_buf, 0, d->vertices,
                             (size_t)vbytes);
    }
    if (fog) write_fog_uniform(ctx, d->fog);

    if (paletted) {
        out->tex_tex = create_texture(
            ctx, packed_width, d->texture_height, WGPUTextureFormat_R8Uint,
            WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
        if (!out->tex_tex) {
            set_error(ctx, "failed to create scene 3D paletted texture");
            return -1;
        }
        out->tex_view = wgpuTextureCreateView(out->tex_tex, NULL);
        if (!out->tex_view) {
            set_error(ctx, "failed to create scene 3D paletted texture view");
            return -1;
        }
        WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        upload_dst.texture = out->tex_tex;
        WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
        upload_layout.offset = 0;
        upload_layout.bytesPerRow = packed_width;
        upload_layout.rowsPerImage = d->texture_height;
        WGPUExtent3D upload_extent = {
            .width = packed_width, .height = d->texture_height,
            .depthOrArrayLayers = 1,
        };
        wgpuQueueWriteTexture(
            ctx->queue, &upload_dst, d->texture_pixels, (size_t)tex_need,
            &upload_layout, &upload_extent);

        WGPUBufferDescriptor pal_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
        pal_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
        pal_desc.size = DUST_GPU_BG_PALETTE_BYTES;
        out->palette_buf = wgpuDeviceCreateBuffer(ctx->device, &pal_desc);
        if (!out->palette_buf) {
            set_error(ctx, "failed to create scene 3D palette buffer");
            return -1;
        }
        wgpuQueueWriteBuffer(ctx->queue, out->palette_buf, 0, d->palette,
                             DUST_GPU_BG_PALETTE_BYTES);

        uint32_t params[8] = {
            d->texture_width, d->texture_height,
            d->texture_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
            d->palette_bank, d->tex_wrap, 0u, 0u, 0u,
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->geom_pal_params, 0, params, sizeof(params));

        WGPUBindGroupEntry entries[4];
        entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[0].binding = 0;
        entries[0].textureView = out->tex_view;
        entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[1].binding = 1;
        entries[1].buffer = out->palette_buf;
        entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
        entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[2].binding = 2;
        entries[2].buffer = ctx->geom_pal_params;
        entries[2].size = DUST_GPU_GEOM_PAL_PARAM_SIZE;
        uint32_t entry_count = 3u;
        if (fog) {
            entries[3] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            entries[3].binding = 3;
            entries[3].buffer = ctx->geom_fog_params;
            entries[3].size = DUST_GPU_FOG_PARAM_SIZE;
            entry_count = 4u;
        }
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = fog ? ctx->geom_pal_fog_bgl : ctx->geom_pal_bgl;
        bg_desc.entryCount = entry_count;
        bg_desc.entries = entries;
        out->bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!out->bind_group) {
            set_error(ctx, "failed to create scene 3D paletted bind group");
            return -1;
        }
    } else if (textured) {
        out->tex_tex = create_texture(
            ctx, d->texture_width, d->texture_height,
            texture_format_for(d->texture_format),
            WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
        if (!out->tex_tex) {
            set_error(ctx, "failed to create scene 3D texture");
            return -1;
        }
        out->tex_view = wgpuTextureCreateView(out->tex_tex, NULL);
        if (!out->tex_view) {
            set_error(ctx, "failed to create scene 3D texture view");
            return -1;
        }
        WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        upload_dst.texture = out->tex_tex;
        WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
        upload_layout.offset = 0;
        upload_layout.bytesPerRow = d->texture_width * 4u;
        upload_layout.rowsPerImage = d->texture_height;
        WGPUExtent3D upload_extent = {
            .width = d->texture_width, .height = d->texture_height,
            .depthOrArrayLayers = 1,
        };
        wgpuQueueWriteTexture(
            ctx->queue, &upload_dst, d->texture_pixels, (size_t)tex_need,
            &upload_layout, &upload_extent);

        WGPUBindGroupEntry entries[3];
        entries[0] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[0].binding = 0;
        entries[0].textureView = out->tex_view;
        entries[1] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[1].binding = 1;
        entries[1].sampler = ctx->sampler;
        uint32_t entry_count = 2u;
        if (fog) {
            entries[2] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            entries[2].binding = 2;
            entries[2].buffer = ctx->geom_fog_params;
            entries[2].size = DUST_GPU_FOG_PARAM_SIZE;
            entry_count = 3u;
        }
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = fog ? ctx->geom_fog_tex_bgl : ctx->geom_bgl;
        bg_desc.entryCount = entry_count;
        bg_desc.entries = entries;
        out->bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!out->bind_group) {
            set_error(ctx, "failed to create scene 3D texture bind group");
            return -1;
        }
    } else if (fog) {
        WGPUBindGroupEntry entry =
            (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entry.binding = 2;
        entry.buffer = ctx->geom_fog_params;
        entry.size = DUST_GPU_FOG_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = ctx->geom_fog_solid_bgl;
        bg_desc.entryCount = 1;
        bg_desc.entries = &entry;
        out->bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!out->bind_group) {
            set_error(ctx, "failed to create scene 3D fog bind group");
            return -1;
        }
    }
    out->textured = textured;
    out->paletted = paletted;
    out->blend = d->blend != 0u;
    out->fog = fog;
    out->edge = edge;
    out->cull = d->cull_mode;
    out->vertex_count = d->vertex_count;
    out->vertex_stride = vstride;
    out->present = true;
    return 0;
}

static int scene_setup_obj(
    struct dust_gpu_context *ctx, const dust_gpu_scene_desc *d,
    uint32_t dst_width, uint32_t dst_height, scene_obj_res *out
) {
    if (d->oam_count == 0) return 0;
    if (!d->oam) {
        set_error(ctx, "null scene OBJ sprite list");
        return -2;
    }
    if (!d->obj_tile_data || !d->obj_palette) {
        set_error(ctx, "null scene OBJ tile/palette buffer");
        return -2;
    }
    if (d->obj_bpp != DUST_GPU_TILE_BPP_4 && d->obj_bpp != DUST_GPU_TILE_BPP_8) {
        set_error(ctx, "unsupported scene OBJ tile bpp");
        return -6;
    }
    uint64_t obj_tile_bytes = d->obj_bpp == DUST_GPU_TILE_BPP_8 ? 64u : 32u;
    if (d->obj_tile_data_len == 0 ||
        (uint64_t)d->obj_tile_data_len % obj_tile_bytes != 0) {
        set_error(ctx, "scene OBJ tile data length not a multiple of tile size");
        return -5;
    }
    if (d->obj_palette_len != 256u) {
        set_error(ctx, "scene OBJ palette must have 256 entries");
        return -6;
    }
    uint64_t obj_tile_count = (uint64_t)d->obj_tile_data_len / obj_tile_bytes;
    if (d->oam_count > UINT32_MAX) {
        set_error(ctx, "too many scene OAM entries");
        return -6;
    }
    bool affine = d->obj_affine != 0u;
    size_t inst_size = affine ? sizeof(obj_affine_instance) : sizeof(obj_instance);
    if (d->oam_count > SIZE_MAX / inst_size) {
        set_error(ctx, "scene OAM list too large");
        return -5;
    }

    void *instances = malloc(d->oam_count * inst_size);
    uint8_t *is_behind = calloc(d->oam_count, sizeof(*is_behind));
    if (!instances || !is_behind) {
        free(instances);
        free(is_behind);
        set_error(ctx, "out of memory for scene OBJ instances");
        return -7;
    }
    size_t inst_count = 0;
    for (size_t i = 0; i < d->oam_count; i++) {
        const dust_gpu_oam_entry *e = &d->oam[i];
        if (e->w < 8u || e->h < 8u || e->w > 64u || e->h > 64u ||
            (e->w % 8u) != 0u || (e->h % 8u) != 0u) {
            set_error(ctx, "invalid scene OAM sprite dimensions");
            free(instances);
            free(is_behind);
            return -6;
        }
        if ((e->flags & ~(affine ? DUST_GPU_OAM_FLAGS_AFFINE_VALID
                                 : DUST_GPU_OAM_FLAGS_VALID)) != 0u) {
            set_error(ctx, "invalid scene OAM sprite flags");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->priority > 1u) {
            set_error(ctx, "invalid scene OAM sprite priority");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (e->semi_transparent > 1u) {
            set_error(ctx, "invalid scene OAM sprite semi-transparency flag");
            free(instances);
            free(is_behind);
            return -6;
        }
        bool entry_affine = (e->flags & DUST_GPU_OAM_AFFINE) != 0u;
        bool dbl = (e->flags & DUST_GPU_OAM_DOUBLE_SIZE) != 0u;
        if (dbl && !entry_affine) {
            set_error(ctx, "double-size requires affine OAM sprite");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (entry_affine && !affine) {
            set_error(ctx, "invalid scene OAM sprite flags");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (entry_affine &&
            (int64_t)e->pa * (int64_t)e->pd ==
            (int64_t)e->pb * (int64_t)e->pc) {
            set_error(ctx, "singular affine OAM matrix");
            free(instances);
            free(is_behind);
            return -6;
        }
        uint64_t span = (uint64_t)(e->w / 8u) * (uint64_t)(e->h / 8u);
        if ((uint64_t)e->tile + span > obj_tile_count) {
            set_error(ctx, "scene OAM sprite tile range out of bounds");
            free(instances);
            free(is_behind);
            return -6;
        }
        if (!affine) {
            int32_t x = (int32_t)e->x;
            int32_t y = (int32_t)e->y;
            if (x >= (int32_t)dst_width || y >= (int32_t)dst_height ||
                (int64_t)x + (int64_t)e->w <= 0 ||
                (int64_t)y + (int64_t)e->h <= 0) {
                continue;
            }
            is_behind[inst_count] = e->priority != 0u ? 1u : 0u;
            obj_instance *in = &((obj_instance *)instances)[inst_count++];
            in->rect[0] = 2.0f * (float)x / (float)dst_width - 1.0f;
            in->rect[1] = 1.0f - 2.0f * (float)y / (float)dst_height;
            in->rect[2] = 2.0f * (float)(x + (int32_t)e->w) / (float)dst_width - 1.0f;
            in->rect[3] = 1.0f - 2.0f * (float)(y + (int32_t)e->h) / (float)dst_height;
            in->meta[0] = e->tile;
            in->meta[1] = e->w;
            in->meta[2] = e->h;
            in->meta[3] = e->flags |
                (e->semi_transparent != 0u ? DUST_GPU_OBJ_SEMI_INTERNAL : 0u);
            continue;
        }
        int32_t bound_w = dbl ? (int32_t)e->w * 2 : (int32_t)e->w;
        int32_t bound_h = dbl ? (int32_t)e->h * 2 : (int32_t)e->h;
        int64_t bx0 = (int32_t)e->x;
        int64_t by0 = (int32_t)e->y;
        int64_t bx1 = bx0 + bound_w;
        int64_t by1 = by0 + bound_h;
        if (e->clip_w != 0u && e->clip_h != 0u) {
            int64_t cx0 = (int64_t)e->clip_x;
            int64_t cy0 = (int64_t)e->clip_y;
            int64_t cx1 = cx0 + (int64_t)e->clip_w;
            int64_t cy1 = cy0 + (int64_t)e->clip_h;
            if (cx0 > bx0) bx0 = cx0;
            if (cy0 > by0) by0 = cy0;
            if (cx1 < bx1) bx1 = cx1;
            if (cy1 < by1) by1 = cy1;
        }
        if (bx0 < 0) bx0 = 0;
        if (by0 < 0) by0 = 0;
        if (bx1 > (int64_t)dst_width) bx1 = (int64_t)dst_width;
        if (by1 > (int64_t)dst_height) by1 = (int64_t)dst_height;
        if (bx0 >= bx1 || by0 >= by1) continue;
        is_behind[inst_count] = e->priority != 0u ? 1u : 0u;
        obj_affine_instance *in =
            &((obj_affine_instance *)instances)[inst_count++];
        in->rect[0] = 2.0f * (float)bx0 / (float)dst_width - 1.0f;
        in->rect[1] = 1.0f - 2.0f * (float)by0 / (float)dst_height;
        in->rect[2] = 2.0f * (float)bx1 / (float)dst_width - 1.0f;
        in->rect[3] = 1.0f - 2.0f * (float)by1 / (float)dst_height;
        in->meta[0] = e->tile;
        in->meta[1] = e->w;
        in->meta[2] = e->h;
        in->meta[3] = e->flags |
            (e->semi_transparent != 0u ? DUST_GPU_OBJ_SEMI_INTERNAL : 0u);
        if (entry_affine) {
            in->mat[0] = e->pa;
            in->mat[1] = e->pb;
            in->mat[2] = e->pc;
            in->mat[3] = e->pd;
        } else {
            in->mat[0] = 256;
            in->mat[1] = 0;
            in->mat[2] = 0;
            in->mat[3] = 256;
        }
        in->center[0] = (int32_t)e->x + bound_w / 2;
        in->center[1] = (int32_t)e->y + bound_h / 2;
        in->pad[0] = 0;
        in->pad[1] = 0;
    }
    size_t behind_count = 0;
    for (size_t i = 0; i < inst_count; i++) {
        if (is_behind[i]) behind_count++;
    }
    if (behind_count > 0 && behind_count < inst_count) {
        void *ordered = malloc(inst_count * inst_size);
        if (!ordered) {
            free(instances);
            free(is_behind);
            set_error(ctx, "out of memory for ordered scene OBJ instances");
            return -7;
        }
        size_t bi = 0, ai = behind_count;
        for (size_t i = 0; i < inst_count; i++) {
            if (is_behind[i]) {
                memcpy((uint8_t *)ordered + bi++ * inst_size,
                       (const uint8_t *)instances + i * inst_size, inst_size);
            } else {
                memcpy((uint8_t *)ordered + ai++ * inst_size,
                       (const uint8_t *)instances + i * inst_size, inst_size);
            }
        }
        memcpy(instances, ordered, inst_count * inst_size);
        free(ordered);
    }
    free(is_behind);
    is_behind = NULL;
    if (inst_count == 0) {
        free(instances);
        return 0;
    }

    uint32_t obj_params[4] = {
        d->obj_bpp == DUST_GPU_TILE_BPP_8 ? 1u : 0u,
        mosaic_pack(d->mosaic.obj_h, d->mosaic.obj_v), 0u, 0u,
    };
    wgpuQueueWriteBuffer(ctx->queue, ctx->obj_params, 0, obj_params, sizeof(obj_params));

    WGPUBufferDescriptor buf_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    buf_desc.usage = WGPUBufferUsage_Storage | WGPUBufferUsage_CopyDst;
    buf_desc.size = (uint64_t)d->obj_tile_data_len;
    out->tile_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!out->tile_buf) {
        set_error(ctx, "failed to create scene OBJ tile buffer");
        free(instances);
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->tile_buf, 0,
                         d->obj_tile_data, d->obj_tile_data_len);
    buf_desc.size = DUST_GPU_BG_PALETTE_BYTES;
    out->palette_buf = wgpuDeviceCreateBuffer(ctx->device, &buf_desc);
    if (!out->palette_buf) {
        set_error(ctx, "failed to create scene OBJ palette buffer");
        free(instances);
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->palette_buf, 0,
                         d->obj_palette, DUST_GPU_BG_PALETTE_BYTES);

    WGPUBindGroupEntry entries[3];
    for (size_t i = 0; i < 3; i++) {
        entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
        entries[i].binding = (uint32_t)i;
    }
    entries[0].buffer = out->tile_buf;
    entries[0].size = (uint64_t)d->obj_tile_data_len;
    entries[1].buffer = out->palette_buf;
    entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
    entries[2].buffer = ctx->obj_params;
    entries[2].size = DUST_GPU_OBJ_PARAM_SIZE;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->obj_bgl;
    bg_desc.entryCount = 3;
    bg_desc.entries = entries;
    out->bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!out->bind_group) {
        set_error(ctx, "failed to create scene OBJ bind group");
        free(instances);
        return -1;
    }

    WGPUBufferDescriptor ib_desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    ib_desc.usage = WGPUBufferUsage_Vertex | WGPUBufferUsage_CopyDst;
    ib_desc.size = (uint64_t)inst_count * inst_size;
    out->instance_buf = wgpuDeviceCreateBuffer(ctx->device, &ib_desc);
    if (!out->instance_buf) {
        set_error(ctx, "failed to create scene OBJ instance buffer");
        free(instances);
        return -1;
    }
    wgpuQueueWriteBuffer(ctx->queue, out->instance_buf, 0,
                         instances, (size_t)ib_desc.size);
    free(instances);
    out->inst_count = (uint32_t)inst_count;
    out->behind_count = (uint32_t)behind_count;
    out->affine = affine;
    out->tile_bytes = (uint64_t)d->obj_tile_data_len;
    out->present = true;
    return 0;
}

static WGPUColor bgr555_color(uint16_t c) {
    uint32_t r5 = c & 31u;
    uint32_t g5 = (c >> 5u) & 31u;
    uint32_t b5 = (c >> 10u) & 31u;
    return (WGPUColor){
        .r = (double)((r5 << 3u) | (r5 >> 2u)) / 255.0,
        .g = (double)((g5 << 3u) | (g5 >> 2u)) / 255.0,
        .b = (double)((b5 << 3u) | (b5 >> 2u)) / 255.0,
        .a = 1.0,
    };
}

static WGPURenderPassEncoder scene_begin_pass(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTextureView dst_view, WGPUTextureView depth_view,
    WGPUTextureView id_view, WGPUTextureView edge_depth_view,
    bool clear_color, WGPUColor color
) {
    WGPURenderPassColorAttachment attachments[3];
    attachments[0] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachments[0].view = dst_view;
    attachments[0].loadOp = clear_color ? WGPULoadOp_Clear : WGPULoadOp_Load;
    attachments[0].storeOp = WGPUStoreOp_Store;
    attachments[0].clearValue = color;
    uint32_t attachment_count = 1u;
    if (id_view) {
        attachments[1] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[1].view = id_view;
        attachments[1].loadOp = WGPULoadOp_Clear;
        attachments[1].storeOp = WGPUStoreOp_Store;
        attachments[1].clearValue = (WGPUColor){ 0.0, 0.0, 0.0, 0.0 };
        attachments[2] = (WGPURenderPassColorAttachment)WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        attachments[2].view = edge_depth_view;
        attachments[2].loadOp = WGPULoadOp_Clear;
        attachments[2].storeOp = WGPUStoreOp_Store;
        attachments[2].clearValue = (WGPUColor){ 1.0, 0.0, 0.0, 0.0 };
        attachment_count = 3u;
    }

    WGPURenderPassDepthStencilAttachment depth_attachment =
        WGPU_RENDER_PASS_DEPTH_STENCIL_ATTACHMENT_INIT;
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = attachment_count;
    pass_desc.colorAttachments = attachments;
    if (depth_view) {
        depth_attachment.view = depth_view;
        depth_attachment.depthLoadOp = WGPULoadOp_Clear;
        depth_attachment.depthStoreOp = WGPUStoreOp_Store;
        depth_attachment.depthClearValue = 1.0f;
        pass_desc.depthStencilAttachment = &depth_attachment;
    }
    WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (!pass) set_error(ctx, "failed to begin scene render pass");
    return pass;
}

static void scene_copy_snapshot(
    WGPUCommandEncoder encoder, WGPUTexture src, WGPUTexture dst,
    uint32_t width, uint32_t height
) {
    WGPUTexelCopyTextureInfo s = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    s.texture = src;
    s.origin = (WGPUOrigin3D){ 0, 0, 0 };
    s.aspect = WGPUTextureAspect_All;
    WGPUTexelCopyTextureInfo d = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    d.texture = dst;
    d.origin = (WGPUOrigin3D){ 0, 0, 0 };
    d.aspect = WGPUTextureAspect_All;
    WGPUExtent3D extent = {
        .width = width, .height = height, .depthOrArrayLayers = 1,
    };
    wgpuCommandEncoderCopyTextureToTexture(encoder, &s, &d, &extent);
}

static int scene_draw_bg_pass(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTexture color_tex, WGPUTexture snap_tex,
    WGPUTextureView dst_view, WGPUTextureView snap_view,
    uint32_t dst_width, uint32_t dst_height, const scene_bg_res *bg,
    bool blend_enabled, dust_gpu_pixel_format dst_format,
    bool clear_color, WGPUColor color
) {
    bool bgra = dst_format == DUST_GPU_PIXEL_BGRA8;
    WGPURenderPipeline pipeline;
    WGPUBindGroup blend_group = NULL;
    WGPUBindGroup bind_group = bg->bind_group;
    if (blend_enabled) {
        scene_copy_snapshot(encoder, color_tex, snap_tex, dst_width, dst_height);
        WGPUBindGroupEntry entries[6];
        for (size_t i = 0; i < 6; i++) {
            entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            entries[i].binding = (uint32_t)i;
        }
        entries[0].buffer = bg->tile_buf;
        entries[0].size = bg->tile_bytes;
        entries[1].buffer = bg->palette_buf;
        entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
        entries[2].buffer = bg->map_buf;
        entries[2].size = bg->map_bytes;
        entries[3].buffer = bg->affine ? ctx->affine_params : ctx->bg_params;
        entries[3].size = bg->affine
            ? DUST_GPU_AFFINE_PARAM_SIZE : DUST_GPU_BG_PARAM_SIZE;
        entries[4].textureView = snap_view;
        entries[5].buffer = ctx->blend_params;
        entries[5].size = DUST_GPU_BLEND_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = bg->affine ? ctx->affine_blend_bgl : ctx->bg_blend_bgl;
        bg_desc.entryCount = 6;
        bg_desc.entries = entries;
        blend_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!blend_group) {
            set_error(ctx, "failed to create scene BG blend bind group");
            return -1;
        }
        bind_group = blend_group;
        pipeline = bg->affine
            ? (bgra ? ctx->affine_blend_pipeline_bgra
                    : ctx->affine_blend_pipeline_rgba)
            : (bgra ? ctx->bg_blend_pipeline_bgra
                    : ctx->bg_blend_pipeline_rgba);
    } else {
        pipeline = bg->affine
            ? (bgra ? ctx->affine_pipeline_bgra : ctx->affine_pipeline_rgba)
            : (bgra ? ctx->bg_pipeline_bgra : ctx->bg_pipeline_rgba);
    }
    WGPURenderPassEncoder pass = scene_begin_pass(
        ctx, encoder, dst_view, NULL, NULL, NULL, clear_color, color);
    if (!pass) {
        if (blend_group) wgpuBindGroupRelease(blend_group);
        return -1;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, bind_group, 0, NULL);
    wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    if (blend_group) wgpuBindGroupRelease(blend_group);
    return 0;
}

static int scene_draw_obj_pass(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTexture color_tex, WGPUTexture snap_tex,
    WGPUTextureView dst_view, WGPUTextureView snap_view,
    uint32_t dst_width, uint32_t dst_height, const scene_obj_res *obj,
    bool blend_enabled, dust_gpu_pixel_format dst_format,
    bool clear_color, WGPUColor color, uint32_t start, uint32_t count
) {
    size_t stride = obj->affine ? sizeof(obj_affine_instance) : sizeof(obj_instance);
    if (blend_enabled) {
        WGPUBindGroupEntry entries[5];
        for (size_t i = 0; i < 5; i++) {
            entries[i] = (WGPUBindGroupEntry)WGPU_BIND_GROUP_ENTRY_INIT;
            entries[i].binding = (uint32_t)i;
        }
        entries[0].buffer = obj->tile_buf;
        entries[0].size = obj->tile_bytes;
        entries[1].buffer = obj->palette_buf;
        entries[1].size = DUST_GPU_BG_PALETTE_BYTES;
        entries[2].buffer = ctx->obj_params;
        entries[2].size = DUST_GPU_OBJ_PARAM_SIZE;
        entries[3].textureView = snap_view;
        entries[4].buffer = ctx->blend_params;
        entries[4].size = DUST_GPU_BLEND_PARAM_SIZE;
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = ctx->obj_blend_bgl;
        bg_desc.entryCount = 5;
        bg_desc.entries = entries;
        WGPUBindGroup blend_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
        if (!blend_group) {
            set_error(ctx, "failed to create scene OBJ blend bind group");
            return -1;
        }
        bool bgra = dst_format == DUST_GPU_PIXEL_BGRA8;
        WGPURenderPipeline pipeline;
        if (obj->affine) {
            pipeline = bgra
                ? ctx->obj_affine_blend_pipeline_bgra
                : ctx->obj_affine_blend_pipeline_rgba;
        } else {
            pipeline = bgra
                ? ctx->obj_blend_pipeline_bgra
                : ctx->obj_blend_pipeline_rgba;
        }
        for (uint32_t i = start; i < start + count; i++) {
            scene_copy_snapshot(encoder, color_tex, snap_tex,
                                dst_width, dst_height);
            WGPURenderPassEncoder pass = scene_begin_pass(
                ctx, encoder, dst_view, NULL, NULL, NULL, false, color);
            if (!pass) {
                wgpuBindGroupRelease(blend_group);
                return -1;
            }
            wgpuRenderPassEncoderSetPipeline(pass, pipeline);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, blend_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(
                pass, 0, obj->instance_buf, (uint64_t)i * stride,
                (uint64_t)stride);
            wgpuRenderPassEncoderDraw(pass, 6, 1, 0, 0);
            wgpuRenderPassEncoderEnd(pass);
            wgpuRenderPassEncoderRelease(pass);
        }
        wgpuBindGroupRelease(blend_group);
        return 0;
    }
    WGPURenderPassEncoder pass = scene_begin_pass(
        ctx, encoder, dst_view, NULL, NULL, NULL, clear_color, color);
    if (!pass) return -1;
    WGPURenderPipeline pipeline;
    if (obj->affine) {
        pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
            ? ctx->obj_affine_pipeline_bgra : ctx->obj_affine_pipeline_rgba;
    } else {
        pipeline = dst_format == DUST_GPU_PIXEL_BGRA8
            ? ctx->obj_pipeline_bgra : ctx->obj_pipeline_rgba;
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    wgpuRenderPassEncoderSetBindGroup(pass, 0, obj->bind_group, 0, NULL);
    wgpuRenderPassEncoderSetVertexBuffer(
        pass, 0, obj->instance_buf, (uint64_t)start * stride,
        (uint64_t)count * stride);
    wgpuRenderPassEncoderDraw(pass, 6, count, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    return 0;
}

static int scene_draw_3d_pass(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTextureView dst_view, WGPUTextureView depth_view,
    WGPUTextureView id_view, WGPUTextureView edge_depth_view,
    const scene_3d_res *g3, dust_gpu_pixel_format dst_format,
    bool clear_color, WGPUColor color
) {
    WGPURenderPassEncoder pass = scene_begin_pass(
        ctx, encoder, dst_view, depth_view, id_view, edge_depth_view,
        clear_color, color);
    if (!pass) return -1;
    int blend = g3->blend ? 1 : 0;
    int bgra = dst_format == DUST_GPU_PIXEL_BGRA8 ? 1 : 0;
    WGPURenderPipeline pipeline;
    uint32_t cu = g3->cull;
    if (g3->paletted) {
        if (g3->edge) {
            pipeline = (g3->fog ? ctx->geom_pal_fog_edge_pipeline
                                : ctx->geom_pal_edge_pipeline)[cu][blend][bgra];
        } else {
            pipeline = (g3->fog ? ctx->geom_pal_fog_pipeline
                                : ctx->geom_pal_pipeline)[cu][blend][bgra];
        }
    } else {
        int textured = g3->textured ? 1 : 0;
        if (g3->edge) {
            pipeline = (g3->fog ? ctx->geom_fog_edge_pipeline
                                : ctx->geom_edge_pipeline)[cu][textured][blend][bgra];
        } else {
            pipeline = (g3->fog ? ctx->geom_fog_pipeline
                                : ctx->geom_pipeline)[cu][textured][blend][bgra];
        }
    }
    wgpuRenderPassEncoderSetPipeline(pass, pipeline);
    if (g3->bind_group) {
        wgpuRenderPassEncoderSetBindGroup(pass, 0, g3->bind_group, 0, NULL);
    }
    wgpuRenderPassEncoderSetVertexBuffer(
        pass, 0, g3->vertex_buf, 0,
        g3->vertex_count * g3->vertex_stride);
    wgpuRenderPassEncoderDraw(pass, (uint32_t)g3->vertex_count, 1, 0, 0);
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    return 0;
}

static int scene_clear_pass(
    struct dust_gpu_context *ctx, WGPUCommandEncoder encoder,
    WGPUTextureView dst_view, WGPUColor color
) {
    WGPURenderPassEncoder pass = scene_begin_pass(
        ctx, encoder, dst_view, NULL, NULL, NULL, true, color);
    if (!pass) return -1;
    wgpuRenderPassEncoderEnd(pass);
    wgpuRenderPassEncoderRelease(pass);
    return 0;
}

int dust_gpu_render_scene(
    dust_gpu_handle gpu,
    const dust_gpu_scene_desc *desc,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!desc) {
        set_error(ctx, "null scene descriptor");
        return -2;
    }
    if (!dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (dst_width == 0 || dst_height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (!image_dims_in_range(dst_width, dst_height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    if (desc->layer_order != DUST_GPU_SCENE_BG_3D_OBJ &&
        desc->layer_order != DUST_GPU_SCENE_3D_BG_OBJ &&
        desc->layer_order != DUST_GPU_SCENE_BG_OBJ_3D) {
        set_error(ctx, "invalid scene layer order");
        return -6;
    }
    if (desc->bg_mode != DUST_GPU_SCENE_BG_NONE &&
        desc->bg_mode != DUST_GPU_SCENE_BG_TILEMAP &&
        desc->bg_mode != DUST_GPU_SCENE_BG_AFFINE) {
        set_error(ctx, "invalid scene BG mode");
        return -6;
    }
    if (desc->obj_affine > 1u) {
        set_error(ctx, "invalid scene OBJ affine flag");
        return -6;
    }
    if (!brightness_fields_valid(&desc->brightness)) {
        set_error(ctx, "invalid scene brightness mode or EVY");
        return -6;
    }
    if (!blend_fields_valid(&desc->layer_blend)) {
        set_error(ctx, "invalid scene blend EVA/EVB or flags");
        return -6;
    }
    if (!mosaic_fields_valid(&desc->mosaic)) {
        set_error(ctx, "invalid scene mosaic block size");
        return -6;
    }
    if (!valid_cull_mode(desc->cull_mode)) {
        set_error(ctx, "invalid scene 3D cull mode");
        return -6;
    }

    int rc = -1;
    scene_bg_res bg;
    scene_obj_res obj;
    scene_3d_res g3;
    memset(&bg, 0, sizeof(bg));
    memset(&obj, 0, sizeof(obj));
    memset(&g3, 0, sizeof(g3));
    WGPUTexture color_tex[2] = { NULL, NULL };
    WGPUTextureView color_view[2] = { NULL, NULL };
    WGPUTexture snap_tex = NULL;
    WGPUTextureView snap_view = NULL;
    WGPUTexture depth_tex = NULL;
    WGPUTextureView depth_view = NULL;
    WGPUTexture edge_id_tex = NULL;
    WGPUTextureView edge_id_view = NULL;
    WGPUTexture edge_depth_tex = NULL;
    WGPUTextureView edge_depth_view = NULL;
    WGPUCommandEncoder encoder = NULL;
    bool blend_active = desc->layer_blend.enabled != 0u;

    int st = scene_setup_3d(ctx, desc, &g3);
    if (st != 0) { rc = st; goto done; }
    st = scene_setup_obj(ctx, desc, dst_width, dst_height, &obj);
    if (st != 0) { rc = st; goto done; }
    bool obj_has_behind = obj.present && obj.behind_count > 0;
    st = scene_setup_bg(ctx, desc, dst_width, dst_height, obj_has_behind, &bg);
    if (st != 0) { rc = st; goto done; }

    WGPUTextureUsage color_usage = WGPUTextureUsage_RenderAttachment |
        WGPUTextureUsage_CopySrc | WGPUTextureUsage_TextureBinding;
    color_tex[0] = create_texture(
        ctx, dst_width, dst_height, texture_format_for(dst_format), color_usage);
    if (!color_tex[0]) {
        set_error(ctx, "failed to create scene render target texture");
        goto done;
    }
    color_view[0] = wgpuTextureCreateView(color_tex[0], NULL);
    if (!color_view[0]) {
        set_error(ctx, "failed to create scene render target view");
        goto done;
    }
    if (blend_active) {
        snap_tex = create_texture(
            ctx, dst_width, dst_height, texture_format_for(dst_format),
            WGPUTextureUsage_CopyDst | WGPUTextureUsage_TextureBinding);
        if (!snap_tex) {
            set_error(ctx, "failed to create scene blend snapshot texture");
            goto done;
        }
        snap_view = wgpuTextureCreateView(snap_tex, NULL);
        if (!snap_view) {
            set_error(ctx, "failed to create scene blend snapshot view");
            goto done;
        }
        uint32_t bu[4] = {
            desc->layer_blend.eva, desc->layer_blend.evb,
            desc->layer_blend.force_alpha_blend, 0u,
        };
        wgpuQueueWriteBuffer(ctx->queue, ctx->blend_params, 0, bu, sizeof(bu));
    }
    bool has_brightness = desc->brightness.mode != DUST_GPU_BRIGHTNESS_NONE;
    if (g3.edge || has_brightness) {
        color_tex[1] = create_texture(
            ctx, dst_width, dst_height, texture_format_for(dst_format), color_usage);
        if (!color_tex[1]) {
            set_error(ctx, "failed to create scene post-process target texture");
            goto done;
        }
        color_view[1] = wgpuTextureCreateView(color_tex[1], NULL);
        if (!color_view[1]) {
            set_error(ctx, "failed to create scene post-process target view");
            goto done;
        }
    }
    if (g3.edge) {
        edge_id_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Uint,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_id_tex) {
            set_error(ctx, "failed to create scene edge id target");
            goto done;
        }
        edge_id_view = wgpuTextureCreateView(edge_id_tex, NULL);
        if (!edge_id_view) {
            set_error(ctx, "failed to create scene edge id target view");
            goto done;
        }
        edge_depth_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_R32Float,
            WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding);
        if (!edge_depth_tex) {
            set_error(ctx, "failed to create scene edge depth target");
            goto done;
        }
        edge_depth_view = wgpuTextureCreateView(edge_depth_tex, NULL);
        if (!edge_depth_view) {
            set_error(ctx, "failed to create scene edge depth target view");
            goto done;
        }
    }
    if (g3.present) {
        depth_tex = create_texture(
            ctx, dst_width, dst_height, WGPUTextureFormat_Depth32Float,
            WGPUTextureUsage_RenderAttachment);
        if (!depth_tex) {
            set_error(ctx, "failed to create scene depth texture");
            goto done;
        }
        depth_view = wgpuTextureCreateView(depth_tex, NULL);
        if (!depth_view) {
            set_error(ctx, "failed to create scene depth texture view");
            goto done;
        }
    }
    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }

    WGPUColor clear = bgr555_color(desc->backdrop_bgr555);
    bool has_bg = bg.present;
    bool has_3d = g3.present;
    bool has_obj = obj.present;
    bool initialized = false;
    int cur = 0;
    if (blend_active) {
        if (scene_clear_pass(ctx, encoder, color_view[cur], clear) != 0) goto done;
        initialized = true;
    }

    for (int stage = 0; stage < 3; stage++) {
        bool do_bg = false, do_3d = false, do_obj = false;
        if (desc->layer_order == DUST_GPU_SCENE_BG_3D_OBJ) {
            do_bg = stage == 0 && has_bg;
            do_3d = stage == 1 && has_3d;
            do_obj = stage == 2 && has_obj;
        } else if (desc->layer_order == DUST_GPU_SCENE_3D_BG_OBJ) {
            do_3d = stage == 0 && has_3d;
            do_bg = stage == 1 && has_bg;
            do_obj = stage == 2 && has_obj;
        } else {
            do_bg = stage == 0 && has_bg;
            do_obj = stage == 1 && has_obj;
            do_3d = stage == 2 && has_3d;
        }
        if (do_bg) {
            if (has_obj && obj.behind_count > 0) {
                if (scene_draw_obj_pass(ctx, encoder, color_tex[cur], snap_tex,
                                        color_view[cur], snap_view,
                                        dst_width, dst_height, &obj, blend_active,
                                        dst_format, !initialized, clear,
                                        0u, obj.behind_count) != 0) {
                    goto done;
                }
                initialized = true;
            }
            if (scene_draw_bg_pass(ctx, encoder, color_tex[cur], snap_tex,
                                   color_view[cur], snap_view, dst_width, dst_height,
                                   &bg, blend_active, dst_format,
                                   !initialized, clear) != 0) goto done;
            initialized = true;
        } else if (do_3d) {
            if (scene_draw_3d_pass(ctx, encoder, color_view[cur], depth_view,
                                   g3.edge ? edge_id_view : NULL,
                                   g3.edge ? edge_depth_view : NULL, &g3,
                                   dst_format, !initialized, clear) != 0) goto done;
            initialized = true;
            if (g3.edge) {
                if (run_edge_postprocess(
                        ctx, encoder, color_view[cur], edge_id_view,
                        edge_depth_view, color_view[1 - cur], desc->edge,
                        dst_width, dst_height, dst_format) != 0) {
                    goto done;
                }
                cur = 1 - cur;
            }
        } else if (do_obj) {
            uint32_t start = has_bg ? obj.behind_count : 0u;
            uint32_t count = obj.inst_count - start;
            if (count > 0) {
                if (scene_draw_obj_pass(ctx, encoder, color_tex[cur], snap_tex,
                                        color_view[cur], snap_view,
                                        dst_width, dst_height, &obj, blend_active,
                                        dst_format, !initialized, clear,
                                        start, count) != 0) {
                    goto done;
                }
                initialized = true;
            }
        }
    }
    if (!initialized) {
        if (scene_clear_pass(ctx, encoder, color_view[cur], clear) != 0) goto done;
    }
    if (has_brightness) {
        if (run_brightness_postprocess(
                ctx, encoder, color_view[cur], color_view[1 - cur],
                &desc->brightness, dst_width, dst_height, dst_format) != 0) {
            goto done;
        }
        cur = 1 - cur;
    }
    rc = submit_and_readback(ctx, encoder, color_tex[cur], dst_pixels, dst_width, dst_height);

done:
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (edge_depth_view) wgpuTextureViewRelease(edge_depth_view);
    if (edge_depth_tex) { wgpuTextureDestroy(edge_depth_tex); wgpuTextureRelease(edge_depth_tex); }
    if (edge_id_view) wgpuTextureViewRelease(edge_id_view);
    if (edge_id_tex) { wgpuTextureDestroy(edge_id_tex); wgpuTextureRelease(edge_id_tex); }
    if (snap_view) wgpuTextureViewRelease(snap_view);
    if (snap_tex) { wgpuTextureDestroy(snap_tex); wgpuTextureRelease(snap_tex); }
    if (depth_view) wgpuTextureViewRelease(depth_view);
    if (depth_tex) { wgpuTextureDestroy(depth_tex); wgpuTextureRelease(depth_tex); }
    for (int i = 0; i < 2; i++) {
        if (color_view[i]) wgpuTextureViewRelease(color_view[i]);
        if (color_tex[i]) { wgpuTextureDestroy(color_tex[i]); wgpuTextureRelease(color_tex[i]); }
    }
    scene_3d_cleanup(&g3);
    scene_obj_cleanup(&obj);
    scene_bg_cleanup(&bg);
    return rc;
}

int dust_gpu_apply_brightness(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t width,
    uint32_t height,
    dust_gpu_pixel_format format,
    const dust_gpu_brightness *brightness,
    uint8_t *dst_pixels,
    size_t dst_len
) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return -1;
    if (!src_pixels || !dst_pixels) {
        set_error(ctx, "null pixel buffer");
        return -2;
    }
    if (!brightness) {
        set_error(ctx, "null brightness descriptor");
        return -2;
    }
    if (width == 0 || height == 0) {
        set_error(ctx, "zero image dimension");
        return -3;
    }
    if (!valid_format(format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    if (!image_dims_in_range(width, height)) {
        set_error(ctx, "image dimensions too large");
        return -3;
    }
    uint64_t need = (uint64_t)width * (uint64_t)height * 4u;
    if (src_len < need || dst_len < need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    if (!brightness_fields_valid(brightness)) {
        set_error(ctx, "invalid brightness mode or EVY");
        return -6;
    }

    int rc = -1;
    WGPUTexture src_tex = NULL;
    WGPUTextureView src_view = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUCommandEncoder encoder = NULL;

    src_tex = create_texture(
        ctx, width, height, texture_format_for(format),
        WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst);
    if (!src_tex) {
        set_error(ctx, "failed to create brightness source texture");
        goto done;
    }
    src_view = wgpuTextureCreateView(src_tex, NULL);
    if (!src_view) {
        set_error(ctx, "failed to create brightness source texture view");
        goto done;
    }
    WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    upload_dst.texture = src_tex;
    WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    upload_layout.offset = 0;
    upload_layout.bytesPerRow = width * 4u;
    upload_layout.rowsPerImage = height;
    WGPUExtent3D upload_extent = { .width = width, .height = height, .depthOrArrayLayers = 1 };
    wgpuQueueWriteTexture(
        ctx->queue, &upload_dst, src_pixels, (size_t)need, &upload_layout, &upload_extent);

    dst_tex = create_texture(
        ctx, width, height, texture_format_for(format),
        WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc);
    if (!dst_tex) {
        set_error(ctx, "failed to create brightness target texture");
        goto done;
    }
    dst_view = wgpuTextureCreateView(dst_tex, NULL);
    if (!dst_view) {
        set_error(ctx, "failed to create brightness target texture view");
        goto done;
    }
    encoder = wgpuDeviceCreateCommandEncoder(ctx->device, NULL);
    if (!encoder) {
        set_error(ctx, "failed to create command encoder");
        goto done;
    }
    if (run_brightness_postprocess(
            ctx, encoder, src_view, dst_view, brightness, width, height, format) != 0) {
        goto done;
    }
    rc = submit_and_readback(ctx, encoder, dst_tex, dst_pixels, width, height);

done:
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (src_view) wgpuTextureViewRelease(src_view);
    if (src_tex) { wgpuTextureDestroy(src_tex); wgpuTextureRelease(src_tex); }
    return rc;
}

int dust_gpu_render_scene_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format
) {
    dust_gpu_scene_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.layer_order = (dust_gpu_scene_order)layer_order;
    desc.bg_mode = (dust_gpu_scene_bg_mode)bg_mode;
    desc.bg_tile_data = bg_tile_data;
    desc.bg_tile_data_len = bg_tile_data_len;
    desc.bg_bpp = bg_bpp;
    desc.bg_palette = bg_palette;
    desc.bg_palette_len = bg_palette_len;
    desc.bg_map = bg_map;
    desc.bg_map_len = bg_map_len;
    desc.map_width = map_width;
    desc.map_height = map_height;
    desc.scroll_x = scroll_x;
    desc.scroll_y = scroll_y;
    desc.pa = pa;
    desc.pb = pb;
    desc.pc = pc;
    desc.pd = pd;
    desc.ref_x = ref_x;
    desc.ref_y = ref_y;
    desc.map_mode = map_mode;
    desc.vertices = vertices;
    desc.vertex_count = vertex_count;
    desc.texture_pixels = texture_pixels;
    desc.texture_len = texture_len;
    desc.texture_width = texture_width;
    desc.texture_height = texture_height;
    desc.texture_format = (dust_gpu_pixel_format)texture_format;
    desc.blend = blend;
    desc.obj_tile_data = obj_tile_data;
    desc.obj_tile_data_len = obj_tile_data_len;
    desc.obj_bpp = obj_bpp;
    desc.obj_palette = obj_palette;
    desc.obj_palette_len = obj_palette_len;
    desc.oam = oam;
    desc.oam_count = oam_count;
    desc.backdrop_bgr555 = (uint16_t)backdrop_bgr555;
    return dust_gpu_render_scene(
        gpu, &desc, dst_pixels, dst_len, dst_width, dst_height,
        (dust_gpu_pixel_format)dst_format);
}

int dust_gpu_render_scene_ex_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine
) {
    dust_gpu_scene_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.layer_order = (dust_gpu_scene_order)layer_order;
    desc.bg_mode = (dust_gpu_scene_bg_mode)bg_mode;
    desc.bg_tile_data = bg_tile_data;
    desc.bg_tile_data_len = bg_tile_data_len;
    desc.bg_bpp = bg_bpp;
    desc.bg_palette = bg_palette;
    desc.bg_palette_len = bg_palette_len;
    desc.bg_map = bg_map;
    desc.bg_map_len = bg_map_len;
    desc.map_width = map_width;
    desc.map_height = map_height;
    desc.scroll_x = scroll_x;
    desc.scroll_y = scroll_y;
    desc.pa = pa;
    desc.pb = pb;
    desc.pc = pc;
    desc.pd = pd;
    desc.ref_x = ref_x;
    desc.ref_y = ref_y;
    desc.map_mode = map_mode;
    desc.vertices = vertices;
    desc.vertex_count = vertex_count;
    desc.texture_pixels = texture_pixels;
    desc.texture_len = texture_len;
    desc.texture_width = texture_width;
    desc.texture_height = texture_height;
    desc.texture_format = (dust_gpu_pixel_format)texture_format;
    desc.blend = blend;
    desc.texture_paletted = texture_paletted;
    desc.texture_bpp = texture_bpp;
    desc.palette = palette;
    desc.palette_len = palette_len;
    desc.palette_bank = palette_bank;
    desc.tex_wrap = tex_wrap;
    desc.fog = use_fog ? fog : NULL;
    desc.edge = use_edge ? edge : NULL;
    desc.polygon_ids = polygon_ids;
    desc.polygon_id_count = polygon_id_count;
    desc.obj_tile_data = obj_tile_data;
    desc.obj_tile_data_len = obj_tile_data_len;
    desc.obj_bpp = obj_bpp;
    desc.obj_palette = obj_palette;
    desc.obj_palette_len = obj_palette_len;
    desc.oam = oam;
    desc.oam_count = oam_count;
    desc.backdrop_bgr555 = (uint16_t)backdrop_bgr555;
    desc.obj_affine = obj_affine;
    return dust_gpu_render_scene(
        gpu, &desc, dst_pixels, dst_len, dst_width, dst_height,
        (dust_gpu_pixel_format)dst_format);
}

int dust_gpu_render_scene_ex2_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend
) {
    dust_gpu_scene_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.layer_order = (dust_gpu_scene_order)layer_order;
    desc.bg_mode = (dust_gpu_scene_bg_mode)bg_mode;
    desc.bg_tile_data = bg_tile_data;
    desc.bg_tile_data_len = bg_tile_data_len;
    desc.bg_bpp = bg_bpp;
    desc.bg_palette = bg_palette;
    desc.bg_palette_len = bg_palette_len;
    desc.bg_map = bg_map;
    desc.bg_map_len = bg_map_len;
    desc.map_width = map_width;
    desc.map_height = map_height;
    desc.scroll_x = scroll_x;
    desc.scroll_y = scroll_y;
    desc.pa = pa;
    desc.pb = pb;
    desc.pc = pc;
    desc.pd = pd;
    desc.ref_x = ref_x;
    desc.ref_y = ref_y;
    desc.map_mode = map_mode;
    desc.vertices = vertices;
    desc.vertex_count = vertex_count;
    desc.texture_pixels = texture_pixels;
    desc.texture_len = texture_len;
    desc.texture_width = texture_width;
    desc.texture_height = texture_height;
    desc.texture_format = (dust_gpu_pixel_format)texture_format;
    desc.blend = blend;
    desc.texture_paletted = texture_paletted;
    desc.texture_bpp = texture_bpp;
    desc.palette = palette;
    desc.palette_len = palette_len;
    desc.palette_bank = palette_bank;
    desc.tex_wrap = tex_wrap;
    desc.fog = use_fog ? fog : NULL;
    desc.edge = use_edge ? edge : NULL;
    desc.polygon_ids = polygon_ids;
    desc.polygon_id_count = polygon_id_count;
    desc.obj_tile_data = obj_tile_data;
    desc.obj_tile_data_len = obj_tile_data_len;
    desc.obj_bpp = obj_bpp;
    desc.obj_palette = obj_palette;
    desc.obj_palette_len = obj_palette_len;
    desc.oam = oam;
    desc.oam_count = oam_count;
    desc.backdrop_bgr555 = (uint16_t)backdrop_bgr555;
    desc.obj_affine = obj_affine;
    if (layer_blend) desc.layer_blend = *layer_blend;
    return dust_gpu_render_scene(
        gpu, &desc, dst_pixels, dst_len, dst_width, dst_height,
        (dust_gpu_pixel_format)dst_format);
}

int dust_gpu_render_scene_ex3_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend,
    const dust_gpu_mosaic *mosaic
) {
    dust_gpu_scene_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.layer_order = (dust_gpu_scene_order)layer_order;
    desc.bg_mode = (dust_gpu_scene_bg_mode)bg_mode;
    desc.bg_tile_data = bg_tile_data;
    desc.bg_tile_data_len = bg_tile_data_len;
    desc.bg_bpp = bg_bpp;
    desc.bg_palette = bg_palette;
    desc.bg_palette_len = bg_palette_len;
    desc.bg_map = bg_map;
    desc.bg_map_len = bg_map_len;
    desc.map_width = map_width;
    desc.map_height = map_height;
    desc.scroll_x = scroll_x;
    desc.scroll_y = scroll_y;
    desc.pa = pa;
    desc.pb = pb;
    desc.pc = pc;
    desc.pd = pd;
    desc.ref_x = ref_x;
    desc.ref_y = ref_y;
    desc.map_mode = map_mode;
    desc.vertices = vertices;
    desc.vertex_count = vertex_count;
    desc.texture_pixels = texture_pixels;
    desc.texture_len = texture_len;
    desc.texture_width = texture_width;
    desc.texture_height = texture_height;
    desc.texture_format = (dust_gpu_pixel_format)texture_format;
    desc.blend = blend;
    desc.texture_paletted = texture_paletted;
    desc.texture_bpp = texture_bpp;
    desc.palette = palette;
    desc.palette_len = palette_len;
    desc.palette_bank = palette_bank;
    desc.tex_wrap = tex_wrap;
    desc.fog = use_fog ? fog : NULL;
    desc.edge = use_edge ? edge : NULL;
    desc.polygon_ids = polygon_ids;
    desc.polygon_id_count = polygon_id_count;
    desc.obj_tile_data = obj_tile_data;
    desc.obj_tile_data_len = obj_tile_data_len;
    desc.obj_bpp = obj_bpp;
    desc.obj_palette = obj_palette;
    desc.obj_palette_len = obj_palette_len;
    desc.oam = oam;
    desc.oam_count = oam_count;
    desc.backdrop_bgr555 = (uint16_t)backdrop_bgr555;
    desc.obj_affine = obj_affine;
    if (layer_blend) desc.layer_blend = *layer_blend;
    if (mosaic) desc.mosaic = *mosaic;
    return dust_gpu_render_scene(
        gpu, &desc, dst_pixels, dst_len, dst_width, dst_height,
        (dust_gpu_pixel_format)dst_format);
}

int dust_gpu_render_scene_ex4_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend,
    const dust_gpu_mosaic *mosaic,
    uint32_t cull_mode
) {
    dust_gpu_scene_desc desc;
    memset(&desc, 0, sizeof(desc));
    desc.layer_order = (dust_gpu_scene_order)layer_order;
    desc.bg_mode = (dust_gpu_scene_bg_mode)bg_mode;
    desc.bg_tile_data = bg_tile_data;
    desc.bg_tile_data_len = bg_tile_data_len;
    desc.bg_bpp = bg_bpp;
    desc.bg_palette = bg_palette;
    desc.bg_palette_len = bg_palette_len;
    desc.bg_map = bg_map;
    desc.bg_map_len = bg_map_len;
    desc.map_width = map_width;
    desc.map_height = map_height;
    desc.scroll_x = scroll_x;
    desc.scroll_y = scroll_y;
    desc.pa = pa;
    desc.pb = pb;
    desc.pc = pc;
    desc.pd = pd;
    desc.ref_x = ref_x;
    desc.ref_y = ref_y;
    desc.map_mode = map_mode;
    desc.vertices = vertices;
    desc.vertex_count = vertex_count;
    desc.texture_pixels = texture_pixels;
    desc.texture_len = texture_len;
    desc.texture_width = texture_width;
    desc.texture_height = texture_height;
    desc.texture_format = (dust_gpu_pixel_format)texture_format;
    desc.blend = blend;
    desc.texture_paletted = texture_paletted;
    desc.texture_bpp = texture_bpp;
    desc.palette = palette;
    desc.palette_len = palette_len;
    desc.palette_bank = palette_bank;
    desc.tex_wrap = tex_wrap;
    desc.fog = use_fog ? fog : NULL;
    desc.edge = use_edge ? edge : NULL;
    desc.polygon_ids = polygon_ids;
    desc.polygon_id_count = polygon_id_count;
    desc.obj_tile_data = obj_tile_data;
    desc.obj_tile_data_len = obj_tile_data_len;
    desc.obj_bpp = obj_bpp;
    desc.obj_palette = obj_palette;
    desc.obj_palette_len = obj_palette_len;
    desc.oam = oam;
    desc.oam_count = oam_count;
    desc.backdrop_bgr555 = (uint16_t)backdrop_bgr555;
    desc.obj_affine = obj_affine;
    if (layer_blend) desc.layer_blend = *layer_blend;
    if (mosaic) desc.mosaic = *mosaic;
    desc.cull_mode = cull_mode;
    return dust_gpu_render_scene(
        gpu, &desc, dst_pixels, dst_len, dst_width, dst_height,
        (dust_gpu_pixel_format)dst_format);
}

const char *dust_gpu_last_error(dust_gpu_handle gpu) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return "invalid GPU handle";
    return ctx->error[0] ? ctx->error : "no error";
}
