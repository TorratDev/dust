#include <stddef.h>
#include <stdint.h>
#include <string.h>

typedef struct DustGamepadState {
    uint32_t buttons;
    int16_t lx;
    int16_t ly;
    int16_t rx;
    int16_t ry;
    uint32_t connected;
} DustGamepadState;

_Static_assert(sizeof(DustGamepadState) == 16, "GamepadState must be 16 bytes");

int dust_gamepad_open(void) {
    return 0;
}

void dust_gamepad_close(void) {}

int dust_gamepad_rescan(void) {
    return 0;
}

int dust_gamepad_connected(void) {
    return 0;
}

int dust_gamepad_poll(DustGamepadState *out) {
    if (out == NULL) {
        return -22;
    }
    memset(out, 0, sizeof(*out));
    return 0;
}
