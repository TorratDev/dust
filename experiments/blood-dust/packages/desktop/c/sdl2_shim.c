#include <SDL2/SDL.h>
#include <stdint.h>
#include <string.h>

static SDL_Window *g_window = NULL;
static SDL_Renderer *g_renderer = NULL;
static SDL_Texture *g_texture = NULL;
static SDL_AudioDeviceID g_audio = 0;
static int g_width = 0;
static int g_height = 0;
static int g_vsync = 0;

static void destroy_presenter(void) {
    if (g_texture) {
        SDL_DestroyTexture(g_texture);
        g_texture = NULL;
    }
    if (g_renderer) {
        SDL_DestroyRenderer(g_renderer);
        g_renderer = NULL;
    }
}

static int create_presenter(void) {
    destroy_presenter();
    Uint32 flags = SDL_RENDERER_ACCELERATED | (g_vsync ? SDL_RENDERER_PRESENTVSYNC : 0u);
    g_renderer = SDL_CreateRenderer(g_window, -1, flags);
    if (!g_renderer) {
        g_renderer = SDL_CreateRenderer(g_window, -1, SDL_RENDERER_SOFTWARE);
    }
    if (!g_renderer) {
        return -1;
    }
    SDL_ResetHint(SDL_HINT_RENDER_SCALE_QUALITY);
    SDL_SetHint(SDL_HINT_RENDER_SCALE_QUALITY, "0");
    g_texture = SDL_CreateTexture(
        g_renderer, SDL_PIXELFORMAT_ABGR8888, SDL_TEXTUREACCESS_STREAMING,
        g_width, g_height
    );
    if (!g_texture) {
        return -1;
    }
    SDL_RenderSetLogicalSize(g_renderer, g_width, g_height);
    return 0;
}

int dust_sdl_open(int width, int height, int scale, int vsync, int enable_audio) {
    if (width <= 0 || height <= 0) {
        return -1;
    }
    if (scale < 1) {
        scale = 1;
    }
    if (scale > 8) {
        scale = 8;
    }
    if (SDL_InitSubSystem(SDL_INIT_VIDEO) != 0) {
        return -2;
    }
    SDL_SetHint(SDL_HINT_RENDER_SCALE_QUALITY, "0");
    g_width = width;
    g_height = height;
    g_vsync = vsync ? 1 : 0;
    g_window = SDL_CreateWindow(
        "Dust Blood", SDL_WINDOWPOS_CENTERED, SDL_WINDOWPOS_CENTERED,
        width * scale, height * scale, SDL_WINDOW_RESIZABLE | SDL_WINDOW_SHOWN
    );
    if (!g_window) {
        SDL_QuitSubSystem(SDL_INIT_VIDEO);
        return -3;
    }
    if (create_presenter() != 0) {
        SDL_DestroyWindow(g_window);
        g_window = NULL;
        SDL_QuitSubSystem(SDL_INIT_VIDEO);
        return -4;
    }
    if (enable_audio) {
        if (SDL_InitSubSystem(SDL_INIT_AUDIO) == 0) {
            SDL_AudioSpec want;
            SDL_zero(want);
            want.freq = 32768;
            want.format = AUDIO_S16SYS;
            want.channels = 2;
            want.samples = 1024;
            want.callback = NULL;
            SDL_AudioSpec have;
            SDL_zero(have);
            g_audio = SDL_OpenAudioDevice(NULL, 0, &want, &have, 0);
            if (g_audio) {
                SDL_PauseAudioDevice(g_audio, 0);
            }
        }
    }
    return 0;
}

void dust_sdl_close(void) {
    if (g_audio) {
        SDL_CloseAudioDevice(g_audio);
        g_audio = 0;
        SDL_QuitSubSystem(SDL_INIT_AUDIO);
    }
    destroy_presenter();
    if (g_window) {
        SDL_DestroyWindow(g_window);
        g_window = NULL;
    }
    SDL_QuitSubSystem(SDL_INIT_VIDEO);
}

int dust_sdl_poll(int32_t *out, int out_len) {
    if (!out || out_len < 10) {
        return -1;
    }
    for (int i = 0; i < out_len; ++i) {
        out[i] = 0;
    }
    if (!g_window) {
        return 0;
    }
    SDL_Event ev;
    while (SDL_PollEvent(&ev)) {
        switch (ev.type) {
            case SDL_QUIT:
                out[0] = 1;
                break;
            case SDL_KEYDOWN:
                switch (ev.key.keysym.sym) {
                    case SDLK_ESCAPE: out[0] = 1; break;
                    case SDLK_F5: out[2] = 1; break;
                    case SDLK_F2: out[3] = 1; break;
                    case SDLK_F3: out[4] = 1; break;
                    case SDLK_v: out[5] = 1; break;
                    default: break;
                }
                break;
            default:
                break;
        }
    }
    SDL_PumpEvents();
    const uint8_t *k = SDL_GetKeyboardState(NULL);
    uint32_t buttons = 0u;
    if (k[SDL_SCANCODE_X]) buttons |= 1u << 0;
    if (k[SDL_SCANCODE_Z]) buttons |= 1u << 1;
    if (k[SDL_SCANCODE_S]) buttons |= 1u << 2;
    if (k[SDL_SCANCODE_A]) buttons |= 1u << 3;
    if (k[SDL_SCANCODE_Q]) buttons |= 1u << 4;
    if (k[SDL_SCANCODE_W]) buttons |= 1u << 5;
    if (k[SDL_SCANCODE_UP]) buttons |= 1u << 8;
    if (k[SDL_SCANCODE_DOWN]) buttons |= 1u << 9;
    if (k[SDL_SCANCODE_LEFT]) buttons |= 1u << 10;
    if (k[SDL_SCANCODE_RIGHT]) buttons |= 1u << 11;
    if (k[SDL_SCANCODE_RETURN] || k[SDL_SCANCODE_KP_ENTER]) buttons |= 1u << 12;
    if (k[SDL_SCANCODE_LSHIFT] || k[SDL_SCANCODE_RSHIFT]) buttons |= 1u << 13;
    out[1] = (int32_t)buttons;
    out[6] = k[SDL_SCANCODE_SPACE] ? 1 : 0;

    int mx = 0;
    int my = 0;
    Uint32 mouse = SDL_GetMouseState(&mx, &my);
    if ((mouse & SDL_BUTTON_LMASK) != 0u && g_renderer) {
        float lx = 0.0f;
        float ly = 0.0f;
        int ok = 0;
#if SDL_VERSION_ATLEAST(2, 0, 18)
        SDL_RenderWindowToLogical(g_renderer, mx, my, &lx, &ly);
        ok = 1;
#endif
        if (!ok) {
            int ww = 0;
            int wh = 0;
            SDL_GetWindowSize(g_window, &ww, &wh);
            if (ww > 0 && wh > 0) {
                lx = (float)mx * (float)g_width / (float)ww;
                ly = (float)my * (float)g_height / (float)wh;
                ok = 1;
            }
        }
        if (ok) {
            int bottom_y0 = g_height / 2;
            int tx = (int)lx;
            int ty = (int)ly - bottom_y0;
            if (tx < 0) tx = 0;
            if (tx >= g_width) tx = g_width - 1;
            if (ty >= 0 && ty < (g_height - bottom_y0)) {
                out[7] = 1;
                out[8] = tx;
                out[9] = ty;
            }
        }
    }
    return 0;
}

void dust_sdl_present(const uint32_t *pixels, int width, int height) {
    if (!g_renderer || !g_texture || !pixels || width != g_width || height != g_height) {
        return;
    }
    SDL_UpdateTexture(g_texture, NULL, pixels, g_width * 4);
    SDL_RenderClear(g_renderer);
    SDL_RenderCopy(g_renderer, g_texture, NULL, NULL);
    SDL_RenderPresent(g_renderer);
}

int dust_sdl_audio_queue(const int16_t *samples, uint64_t count) {
    if (!g_audio || !samples || count == 0u) {
        return 0;
    }
    if (SDL_GetQueuedAudioSize(g_audio) > 32768u) {
        return 0;
    }
    return SDL_QueueAudio(g_audio, samples, (Uint32)(count * sizeof(int16_t)));
}

int dust_sdl_audio_queued(void) {
    if (!g_audio) {
        return 0;
    }
    return (int)SDL_GetQueuedAudioSize(g_audio);
}

void dust_sdl_set_title(const uint8_t *title, uint64_t len) {
    if (!g_window || !title) {
        return;
    }
    char buf[256];
    size_t n = len > 255u ? 255u : (size_t)len;
    memcpy(buf, title, n);
    buf[n] = '\0';
    SDL_SetWindowTitle(g_window, buf);
}

void dust_sdl_toggle_vsync(void) {
    if (!g_window) {
        return;
    }
    g_vsync = g_vsync ? 0 : 1;
    if (create_presenter() != 0) {
        create_presenter();
    }
}
