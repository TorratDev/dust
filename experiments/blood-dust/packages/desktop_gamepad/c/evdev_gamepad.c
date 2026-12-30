#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>

// Flat host seam state: layout matches DustGamepadState in evdev_gamepad.c.
typedef struct DustGamepadState {
    uint32_t buttons;
    int16_t lx;
    int16_t ly;
    int16_t rx;
    int16_t ry;
    uint32_t connected;
} DustGamepadState;

#define DUST_BTN_A (1u << 0)
#define DUST_BTN_B (1u << 1)
#define DUST_BTN_X (1u << 2)
#define DUST_BTN_Y (1u << 3)
#define DUST_BTN_L (1u << 4)
#define DUST_BTN_R (1u << 5)
#define DUST_BTN_ZL (1u << 6)
#define DUST_BTN_ZR (1u << 7)
#define DUST_BTN_UP (1u << 8)
#define DUST_BTN_DOWN (1u << 9)
#define DUST_BTN_LEFT (1u << 10)
#define DUST_BTN_RIGHT (1u << 11)
#define DUST_BTN_START (1u << 12)
#define DUST_BTN_SELECT (1u << 13)
#define DUST_BTN_L3 (1u << 14)
#define DUST_BTN_R3 (1u << 15)
#define DUST_BTN_HOME (1u << 16)
#define DUST_BTN_CAPTURE (1u << 17)

#define DUST_GP_DEADZONE 4000
#define DUST_GP_RESCAN_NS 500000000ull
#define DUST_GP_MAX_EVENT 32

typedef struct {
    int fd;
    DustGamepadState state;
    uint32_t key_buttons;
    uint32_t hat_buttons;
    uint32_t trigger_buttons;
    int32_t raw[ABS_CNT];
    struct input_absinfo info[ABS_CNT];
} GamepadDevice;

static GamepadDevice g_dev = { .fd = -1 };
static uint64_t g_next_scan_ns = 0;
static int g_initialized = 0;

static int button_bit_index(uint16_t code) {
    switch (code) {
        case BTN_SOUTH: return 0;
        case BTN_EAST: return 1;
        case BTN_NORTH: return 2;
        case BTN_WEST: return 3;
        case BTN_TL: return 4;
        case BTN_TR: return 5;
        case BTN_TL2: return 6;
        case BTN_TR2: return 7;
        case BTN_DPAD_UP: return 8;
        case BTN_DPAD_DOWN: return 9;
        case BTN_DPAD_LEFT: return 10;
        case BTN_DPAD_RIGHT: return 11;
        case BTN_START: return 12;
        case BTN_SELECT: return 13;
        case BTN_THUMBL: return 14;
        case BTN_THUMBR: return 15;
        case BTN_MODE: return 16;
        case KEY_HOMEPAGE: return 16;
        case KEY_CAMERA: return 17;
        case KEY_UP: return 8;
        case KEY_DOWN: return 9;
        case KEY_LEFT: return 10;
        case KEY_RIGHT: return 11;
        default: return -1;
    }
}

static uint32_t button_mask_from_code(uint16_t code) {
    int bit = button_bit_index(code);
    return bit < 0 ? 0u : (1u << (unsigned)bit);
}

static int16_t map_axis_value(int32_t raw, int32_t min, int32_t max, int32_t deadzone) {
    int64_t mn = (int64_t)min;
    int64_t mx = (int64_t)max;
    if (mx <= mn) {
        return 0;
    }
    int64_t v = (int64_t)raw;
    if (v < mn) v = mn;
    if (v > mx) v = mx;
    int64_t ctr = mn + (mx - mn) / 2;
    int64_t out = 0;
    if (v >= ctr) {
        int64_t denom = mx - ctr;
        if (denom > 0) {
            out = (v - ctr) * 32767 / denom;
        }
    } else {
        int64_t denom = ctr - mn;
        if (denom > 0) {
            out = (v - ctr) * 32768 / denom;
        }
    }
    if (out > 32767) out = 32767;
    if (out < -32768) out = -32768;
    int64_t dz = (int64_t)deadzone;
    if (dz < 0) dz = 0;
    if (dz > 32767) dz = 32767;
    if (out > dz) {
        out = (out - dz) * 32767 / (32767 - dz);
    } else if (out < -dz) {
        out = (out + dz) * 32768 / (32768 - dz);
    } else {
        out = 0;
    }
    if (out > 32767) out = 32767;
    if (out < -32768) out = -32768;
    return (int16_t)out;
}

static int trigger_is_pressed(int32_t raw, int32_t min, int32_t max) {
    int64_t mn = (int64_t)min;
    int64_t mx = (int64_t)max;
    if (mx <= mn) {
        return 0;
    }
    int64_t threshold = mn + (mx - mn) * 3 / 4;
    return (int64_t)raw >= threshold ? 1 : 0;
}

static uint32_t hat_mask(int32_t hat_x, int32_t hat_y) {
    uint32_t bits = 0u;
    if (hat_x < 0) bits |= DUST_BTN_LEFT;
    else if (hat_x > 0) bits |= DUST_BTN_RIGHT;
    if (hat_y < 0) bits |= DUST_BTN_UP;
    else if (hat_y > 0) bits |= DUST_BTN_DOWN;
    return bits;
}

static int bit_is_set(const unsigned long *bits, unsigned int bit) {
    unsigned int per_word = (unsigned int)(sizeof(unsigned long) * 8u);
    return (int)((bits[bit / per_word] >> (bit % per_word)) & 1ul);
}

static uint64_t monotonic_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0;
    }
    return (uint64_t)ts.tv_sec * 1000000000ull + (uint64_t)ts.tv_nsec;
}

static void publish_buttons(GamepadDevice *d) {
    d->state.buttons = d->key_buttons | d->hat_buttons | d->trigger_buttons;
}

static void recompute_hat(GamepadDevice *d) {
    d->hat_buttons = hat_mask(d->raw[ABS_HAT0X], d->raw[ABS_HAT0Y]);
    publish_buttons(d);
}

static void recompute_triggers(GamepadDevice *d) {
    uint32_t bits = d->trigger_buttons & ~(DUST_BTN_ZL | DUST_BTN_ZR);
    int left = trigger_is_pressed(d->raw[ABS_Z], d->info[ABS_Z].minimum, d->info[ABS_Z].maximum)
        || trigger_is_pressed(d->raw[ABS_GAS], d->info[ABS_GAS].minimum, d->info[ABS_GAS].maximum);
    int right = trigger_is_pressed(d->raw[ABS_RZ], d->info[ABS_RZ].minimum, d->info[ABS_RZ].maximum)
        || trigger_is_pressed(d->raw[ABS_BRAKE], d->info[ABS_BRAKE].minimum, d->info[ABS_BRAKE].maximum);
    if (left) bits |= DUST_BTN_ZL;
    if (right) bits |= DUST_BTN_ZR;
    d->trigger_buttons = bits;
    publish_buttons(d);
}

static void update_axis(GamepadDevice *d, uint16_t code) {
    if (code >= ABS_CNT) {
        return;
    }
    switch (code) {
        case ABS_X:
            d->state.lx = map_axis_value(d->raw[code], d->info[code].minimum, d->info[code].maximum, DUST_GP_DEADZONE);
            break;
        case ABS_Y:
            d->state.ly = map_axis_value(d->raw[code], d->info[code].minimum, d->info[code].maximum, DUST_GP_DEADZONE);
            break;
        case ABS_RX:
            d->state.rx = map_axis_value(d->raw[code], d->info[code].minimum, d->info[code].maximum, DUST_GP_DEADZONE);
            break;
        case ABS_RY:
            d->state.ry = map_axis_value(d->raw[code], d->info[code].minimum, d->info[code].maximum, DUST_GP_DEADZONE);
            break;
        case ABS_HAT0X:
        case ABS_HAT0Y:
            recompute_hat(d);
            break;
        case ABS_Z:
        case ABS_RZ:
        case ABS_GAS:
        case ABS_BRAKE:
            recompute_triggers(d);
            break;
        default:
            break;
    }
}

static void reset_device_state(GamepadDevice *d) {
    d->key_buttons = 0u;
    d->hat_buttons = 0u;
    d->trigger_buttons = 0u;
    d->state.buttons = 0u;
    d->state.lx = 0;
    d->state.ly = 0;
    d->state.rx = 0;
    d->state.ry = 0;

    unsigned long keybits[(KEY_MAX + 8 * sizeof(unsigned long)) / (8 * sizeof(unsigned long))];
    memset(keybits, 0, sizeof(keybits));
    if (ioctl(d->fd, EVIOCGKEY(sizeof(keybits)), keybits) >= 0) {
        for (unsigned int code = 0u; code <= KEY_MAX && code <= 0xFFFFu; ++code) {
            if (bit_is_set(keybits, code)) {
                d->key_buttons |= button_mask_from_code((uint16_t)code);
            }
        }
    }

    d->hat_buttons = hat_mask(d->raw[ABS_HAT0X], d->raw[ABS_HAT0Y]);
    recompute_triggers(d);
    update_axis(d, ABS_X);
    update_axis(d, ABS_Y);
    update_axis(d, ABS_RX);
    update_axis(d, ABS_RY);
    publish_buttons(d);
}

static int is_gamepad_fd(int fd) {
    unsigned long evbits[(EV_MAX + 8 * sizeof(unsigned long)) / (8 * sizeof(unsigned long))];
    unsigned long keybits[(KEY_MAX + 8 * sizeof(unsigned long)) / (8 * sizeof(unsigned long))];
    unsigned long absbits[(ABS_MAX + 8 * sizeof(unsigned long)) / (8 * sizeof(unsigned long))];
    memset(evbits, 0, sizeof(evbits));
    memset(keybits, 0, sizeof(keybits));
    memset(absbits, 0, sizeof(absbits));
    if (ioctl(fd, EVIOCGBIT(0, sizeof(evbits)), evbits) < 0) {
        return 0;
    }
    if (!bit_is_set(evbits, EV_KEY) || !bit_is_set(evbits, EV_ABS)) {
        return 0;
    }
    if (ioctl(fd, EVIOCGBIT(EV_KEY, sizeof(keybits)), keybits) < 0) {
        return 0;
    }
    if (ioctl(fd, EVIOCGBIT(EV_ABS, sizeof(absbits)), absbits) < 0) {
        return 0;
    }
    int has_axis = bit_is_set(absbits, ABS_X) || bit_is_set(absbits, ABS_Y)
        || bit_is_set(absbits, ABS_RX) || bit_is_set(absbits, ABS_RY)
        || bit_is_set(absbits, ABS_HAT0X) || bit_is_set(absbits, ABS_HAT0Y);
    int has_button = 0;
    for (unsigned int code = BTN_JOYSTICK; code <= BTN_GAMEPAD + 0x0Fu; ++code) {
        if (bit_is_set(keybits, code)) {
            has_button = 1;
            break;
        }
    }
    if (!has_button) {
        for (unsigned int code = BTN_DPAD_UP; code <= BTN_DPAD_RIGHT; ++code) {
            if (bit_is_set(keybits, code)) {
                has_button = 1;
                break;
            }
        }
    }
    return has_axis && has_button;
}

static void close_device(GamepadDevice *d) {
    if (d->fd >= 0) {
        close(d->fd);
    }
    d->fd = -1;
    memset(&d->state, 0, sizeof(d->state));
    d->state.connected = 0u;
    d->key_buttons = 0u;
    d->hat_buttons = 0u;
    d->trigger_buttons = 0u;
    g_next_scan_ns = 0;
}

static int open_device_path(const char *path) {
    int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) {
        return 0;
    }
    if (!is_gamepad_fd(fd)) {
        close(fd);
        return 0;
    }

    GamepadDevice d;
    memset(&d, 0, sizeof(d));
    d.fd = fd;
    for (int i = 0; i < ABS_CNT; ++i) {
        d.info[i].minimum = -32768;
        d.info[i].maximum = 32767;
        d.info[i].fuzz = 0;
        d.info[i].flat = 0;
        d.info[i].value = 0;
        d.raw[i] = 0;
    }

    unsigned long absbits[(ABS_MAX + 8 * sizeof(unsigned long)) / (8 * sizeof(unsigned long))];
    memset(absbits, 0, sizeof(absbits));
    if (ioctl(fd, EVIOCGBIT(EV_ABS, sizeof(absbits)), absbits) >= 0) {
        for (unsigned int code = 0u; code <= ABS_MAX; ++code) {
            if (!bit_is_set(absbits, code)) {
                continue;
            }
            struct input_absinfo info;
            memset(&info, 0, sizeof(info));
            if (ioctl(fd, EVIOCGABS((int)code), &info) >= 0) {
                d.info[code] = info;
                d.raw[code] = info.value;
            }
        }
    }

    reset_device_state(&d);
    d.state.connected = 1u;
    g_dev = d;
    return 1;
}

static int scan_devices(void) {
    for (int i = 0; i < 32; ++i) {
        char path[64];
        snprintf(path, sizeof(path), "/dev/input/event%d", i);
        if (open_device_path(path)) {
            return 1;
        }
    }
    return 0;
}

static int maybe_rescan(int force) {
    uint64_t now = monotonic_ns();
    if (!force && g_next_scan_ns != 0 && now < g_next_scan_ns) {
        return 0;
    }
    g_next_scan_ns = now + DUST_GP_RESCAN_NS;
    if (g_next_scan_ns == 0) {
        g_next_scan_ns = 1;
    }
    return scan_devices();
}

static void handle_event(GamepadDevice *d, const struct input_event *ev) {
    if (ev->type == EV_KEY) {
        uint32_t mask = button_mask_from_code(ev->code);
        if (mask == 0u) {
            return;
        }
        if (ev->value != 0) {
            d->key_buttons |= mask;
        } else {
            d->key_buttons &= ~mask;
        }
        publish_buttons(d);
    } else if (ev->type == EV_ABS) {
        if (ev->code >= ABS_CNT) {
            return;
        }
        d->raw[ev->code] = ev->value;
        update_axis(d, ev->code);
    } else if (ev->type == EV_SYN && ev->code == SYN_DROPPED) {
        reset_device_state(d);
    }
}

static void drain_events(GamepadDevice *d) {
    struct input_event events[DUST_GP_MAX_EVENT];
    int processed = 0;
    while (processed < 1024) {
        ssize_t n = read(d->fd, events, sizeof(events));
        if (n > 0) {
            size_t count = (size_t)n / sizeof(events[0]);
            for (size_t i = 0; i < count; ++i) {
                handle_event(d, &events[i]);
            }
            processed += (int)count;
            continue;
        }
        if (n == 0) {
            close_device(d);
            return;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            return;
        }
        if (errno == ENODEV || errno == EBADF || errno == EIO) {
            close_device(d);
            return;
        }
        return;
    }
}

int dust_gamepad_open(void) {
    close_device(&g_dev);
    g_next_scan_ns = 0;
    g_initialized = 1;
    maybe_rescan(1);
    return 0;
}

void dust_gamepad_close(void) {
    close_device(&g_dev);
    g_initialized = 0;
    g_next_scan_ns = 0;
}

int dust_gamepad_rescan(void) {
    close_device(&g_dev);
    g_next_scan_ns = 0;
    return maybe_rescan(1) ? 1 : 0;
}

int dust_gamepad_connected(void) {
    return g_dev.fd >= 0 ? 1 : 0;
}

int dust_gamepad_poll(DustGamepadState *out) {
    if (!out) {
        return -22;
    }
    if (!g_initialized) {
        dust_gamepad_open();
    }
    if (g_dev.fd >= 0) {
        drain_events(&g_dev);
    }
    if (g_dev.fd < 0) {
        memset(&g_dev.state, 0, sizeof(g_dev.state));
        g_dev.state.connected = 0u;
        if (maybe_rescan(0)) {
            // Newly connected device is already initialized from ioctl state.
        }
    }
    *out = g_dev.state;
    return 0;
}

#ifdef DUST_GAMEPAD_TEST
// Test-only seam: exposes pure mapping helpers and synthetic event processing.
size_t dust_test_state_size(void) {
    return sizeof(DustGamepadState);
}

size_t dust_test_state_offset(int field) {
    switch (field) {
        case 0: return offsetof(DustGamepadState, buttons);
        case 1: return offsetof(DustGamepadState, lx);
        case 2: return offsetof(DustGamepadState, ly);
        case 3: return offsetof(DustGamepadState, rx);
        case 4: return offsetof(DustGamepadState, ry);
        case 5: return offsetof(DustGamepadState, connected);
        default: return (size_t)-1;
    }
}

int dust_test_button_bit_index(uint16_t code) {
    return button_bit_index(code);
}

uint32_t dust_test_button_mask(uint16_t code) {
    return button_mask_from_code(code);
}

int16_t dust_test_map_axis(int32_t raw, int32_t min, int32_t max, int32_t deadzone) {
    return map_axis_value(raw, min, max, deadzone);
}

int dust_test_trigger_pressed(int32_t raw, int32_t min, int32_t max) {
    return trigger_is_pressed(raw, min, max);
}

uint32_t dust_test_hat_mask(int32_t hat_x, int32_t hat_y) {
    return hat_mask(hat_x, hat_y);
}

void dust_test_reset_device(void) {
    memset(&g_dev, 0, sizeof(g_dev));
    g_dev.fd = -1;
    for (int i = 0; i < ABS_CNT; ++i) {
        g_dev.info[i].minimum = -32768;
        g_dev.info[i].maximum = 32767;
    }
}

void dust_test_set_abs(int code, int32_t min, int32_t max, int32_t value) {
    if (code < 0 || code >= ABS_CNT) {
        return;
    }
    g_dev.info[code].minimum = min;
    g_dev.info[code].maximum = max;
    g_dev.raw[code] = value;
    update_axis(&g_dev, (uint16_t)code);
}

void dust_test_feed_event(uint16_t type, uint16_t code, int32_t value) {
    struct input_event ev;
    memset(&ev, 0, sizeof(ev));
    ev.type = type;
    ev.code = code;
    ev.value = value;
    handle_event(&g_dev, &ev);
}

void dust_test_get_state(DustGamepadState *out) {
    if (out) {
        *out = g_dev.state;
    }
}
#endif
