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

struct dust_gpu_context {
    uint32_t magic;
    WGPUInstance instance;
    WGPUAdapter adapter;
    WGPUDevice device;
    WGPUQueue queue;
    WGPUShaderModule shader;
    WGPUBindGroupLayout bind_group_layout;
    WGPUPipelineLayout pipeline_layout;
    WGPUSampler sampler;
    WGPURenderPipeline pipeline_rgba;
    WGPURenderPipeline pipeline_bgra;
    char error[512];
};

static const char *const DUST_GPU_SHADER_WGSL =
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

static WGPURenderPipeline create_pipeline(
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

    WGPUShaderSourceWGSL wgsl = WGPU_SHADER_SOURCE_WGSL_INIT;
    wgsl.chain.sType = WGPUSType_ShaderSourceWGSL;
    wgsl.code = sv(DUST_GPU_SHADER_WGSL);
    WGPUShaderModuleDescriptor shader_desc = WGPU_SHADER_MODULE_DESCRIPTOR_INIT;
    shader_desc.nextInChain = &wgsl.chain;
    ctx->shader = wgpuDeviceCreateShaderModule(ctx->device, &shader_desc);
    if (!ctx->shader) {
        set_error(ctx, "failed to create WGSL shader module");
        goto fail;
    }

    WGPUBindGroupLayoutEntry entries[2];
    entries[0] = WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[0].binding = 0;
    entries[0].visibility = WGPUShaderStage_Fragment;
    entries[0].texture.sampleType = WGPUTextureSampleType_Float;
    entries[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    entries[1] = WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT;
    entries[1].binding = 1;
    entries[1].visibility = WGPUShaderStage_Fragment;
    entries[1].sampler.type = WGPUSamplerBindingType_Filtering;

    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 2;
    bgl_desc.entries = entries;
    ctx->bind_group_layout = wgpuDeviceCreateBindGroupLayout(ctx->device, &bgl_desc);
    if (!ctx->bind_group_layout) {
        set_error(ctx, "failed to create bind group layout");
        goto fail;
    }

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = &ctx->bind_group_layout;
    ctx->pipeline_layout = wgpuDeviceCreatePipelineLayout(ctx->device, &pl_desc);
    if (!ctx->pipeline_layout) {
        set_error(ctx, "failed to create pipeline layout");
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

    ctx->pipeline_rgba = create_pipeline(
        ctx->device, ctx->shader, ctx->pipeline_layout, WGPUTextureFormat_RGBA8Unorm);
    ctx->pipeline_bgra = create_pipeline(
        ctx->device, ctx->shader, ctx->pipeline_layout, WGPUTextureFormat_BGRA8Unorm);
    if (!ctx->pipeline_rgba || !ctx->pipeline_bgra) {
        set_error(ctx, "failed to create render pipeline");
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
    if (ctx->pipeline_bgra) wgpuRenderPipelineRelease(ctx->pipeline_bgra);
    if (ctx->pipeline_rgba) wgpuRenderPipelineRelease(ctx->pipeline_rgba);
    if (ctx->sampler) wgpuSamplerRelease(ctx->sampler);
    if (ctx->pipeline_layout) wgpuPipelineLayoutRelease(ctx->pipeline_layout);
    if (ctx->bind_group_layout) wgpuBindGroupLayoutRelease(ctx->bind_group_layout);
    if (ctx->shader) wgpuShaderModuleRelease(ctx->shader);
    if (ctx->queue) wgpuQueueRelease(ctx->queue);
    if (ctx->device) wgpuDeviceRelease(ctx->device);
    if (ctx->adapter) wgpuAdapterRelease(ctx->adapter);
    if (ctx->instance) wgpuInstanceRelease(ctx->instance);
    ctx->magic = 0;
    free(ctx);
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
    if ((src_format != DUST_GPU_PIXEL_RGBA8 && src_format != DUST_GPU_PIXEL_BGRA8) ||
        (dst_format != DUST_GPU_PIXEL_RGBA8 && dst_format != DUST_GPU_PIXEL_BGRA8)) {
        set_error(ctx, "unsupported pixel format");
        return -4;
    }
    uint64_t src_need = (uint64_t)src_width * (uint64_t)src_height * 4u;
    uint64_t dst_need = (uint64_t)dst_width * (uint64_t)dst_height * 4u;
    if (src_len < src_need || dst_len < dst_need) {
        set_error(ctx, "pixel buffer too small");
        return -5;
    }
    if (src_need > SIZE_MAX || dst_need > SIZE_MAX) {
        set_error(ctx, "pixel buffer size overflow");
        return -5;
    }

    int rc = -1;
    WGPUTexture src_tex = NULL;
    WGPUTextureView src_view = NULL;
    WGPUTexture dst_tex = NULL;
    WGPUTextureView dst_view = NULL;
    WGPUBindGroup bind_group = NULL;
    WGPUBuffer readback = NULL;
    WGPUCommandEncoder encoder = NULL;
    WGPUCommandBuffer commands = NULL;
    WGPURenderPassEncoder pass = NULL;
    bool readback_mapped = false;

    WGPUTextureDescriptor src_desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    src_desc.usage = WGPUTextureUsage_TextureBinding | WGPUTextureUsage_CopyDst;
    src_desc.dimension = WGPUTextureDimension_2D;
    src_desc.size = (WGPUExtent3D){ .width = src_width, .height = src_height, .depthOrArrayLayers = 1 };
    src_desc.format = texture_format_for(src_format);
    src_desc.mipLevelCount = 1;
    src_desc.sampleCount = 1;
    src_tex = wgpuDeviceCreateTexture(ctx->device, &src_desc);
    if (!src_tex) {
        set_error(ctx, "failed to create source texture");
        goto done;
    }
    src_view = wgpuTextureCreateView(src_tex, NULL);
    if (!src_view) {
        set_error(ctx, "failed to create source texture view");
        goto done;
    }

    WGPUTexelCopyTextureInfo upload_dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    upload_dst.texture = src_tex;
    WGPUTexelCopyBufferLayout upload_layout = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    upload_layout.offset = 0;
    upload_layout.bytesPerRow = src_width * 4u;
    upload_layout.rowsPerImage = src_height;
    WGPUExtent3D upload_extent = { .width = src_width, .height = src_height, .depthOrArrayLayers = 1 };
    wgpuQueueWriteTexture(ctx->queue, &upload_dst, src_pixels, (size_t)src_need, &upload_layout, &upload_extent);

    WGPUBindGroupEntry bind_entries[2];
    bind_entries[0] = WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[0].binding = 0;
    bind_entries[0].textureView = src_view;
    bind_entries[1] = WGPU_BIND_GROUP_ENTRY_INIT;
    bind_entries[1].binding = 1;
    bind_entries[1].sampler = ctx->sampler;
    WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    bg_desc.layout = ctx->bind_group_layout;
    bg_desc.entryCount = 2;
    bg_desc.entries = bind_entries;
    bind_group = wgpuDeviceCreateBindGroup(ctx->device, &bg_desc);
    if (!bind_group) {
        set_error(ctx, "failed to create bind group");
        goto done;
    }

    WGPUTextureDescriptor dst_desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    dst_desc.usage = WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc;
    dst_desc.dimension = WGPUTextureDimension_2D;
    dst_desc.size = (WGPUExtent3D){ .width = dst_width, .height = dst_height, .depthOrArrayLayers = 1 };
    dst_desc.format = texture_format_for(dst_format);
    dst_desc.mipLevelCount = 1;
    dst_desc.sampleCount = 1;
    dst_tex = wgpuDeviceCreateTexture(ctx->device, &dst_desc);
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
        ? ctx->pipeline_bgra
        : ctx->pipeline_rgba;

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

    const uint8_t *mapped = (const uint8_t *)wgpuBufferGetConstMappedRange(readback, 0, (size_t)readback_size);
    if (!mapped) {
        set_error(ctx, "failed to access mapped readback buffer");
        goto done;
    }
    readback_mapped = true;
    for (uint32_t y = 0; y < dst_height; y++) {
        memcpy(dst_pixels + (size_t)y * dst_width * 4u,
               mapped + (size_t)y * bytes_per_row,
               (size_t)dst_width * 4u);
    }
    wgpuBufferUnmap(readback);
    readback_mapped = false;
    rc = 0;

done:
    if (readback_mapped && readback) wgpuBufferUnmap(readback);
    if (commands) wgpuCommandBufferRelease(commands);
    if (encoder) wgpuCommandEncoderRelease(encoder);
    if (readback) wgpuBufferRelease(readback);
    if (bind_group) wgpuBindGroupRelease(bind_group);
    if (dst_view) wgpuTextureViewRelease(dst_view);
    if (dst_tex) { wgpuTextureDestroy(dst_tex); wgpuTextureRelease(dst_tex); }
    if (src_view) wgpuTextureViewRelease(src_view);
    if (src_tex) { wgpuTextureDestroy(src_tex); wgpuTextureRelease(src_tex); }
    return rc;
}

const char *dust_gpu_last_error(dust_gpu_handle gpu) {
    struct dust_gpu_context *ctx = ctx_from_handle(gpu);
    if (!ctx) return "invalid GPU handle";
    return ctx->error[0] ? ctx->error : "no error";
}
