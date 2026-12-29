#define _POSIX_C_SOURCE 200809L

#include "dust_gpu.h"

#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include <webgpu/webgpu.h>
#include <webgpu/wgpu.h>

#define DUST_GPU_MAGIC 0x44535055u /* "DSPU" */
#define DUST_GPU_PARAM_SIZE 16u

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
    if (!valid_format(src_format) || !valid_format(dst_format)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    uint64_t src_need = (uint64_t)src_width * (uint64_t)src_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (src_need > SIZE_MAX || dst_need > SIZE_MAX || src_len < src_need || dst_len < dst_need) {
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
    if (src_need > SIZE_MAX || dst_need > SIZE_MAX || src_len < src_need || dst_len < dst_need) {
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
    uint64_t tile_need = (uint64_t)tile_width * (uint64_t)tile_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (tile_need > SIZE_MAX || dst_need > SIZE_MAX || tile_len < tile_need || dst_len < dst_need) {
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

const char *dust_gpu_last_error(dust_gpu_handle gpu) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return "invalid GPU handle";
    return ctx->error[0] ? ctx->error : "no error";
}
