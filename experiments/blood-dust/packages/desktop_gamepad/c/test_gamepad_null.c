#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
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
_Static_assert(offsetof(DustGamepadState, buttons) == 0, "buttons offset");
_Static_assert(offsetof(DustGamepadState, lx) == 4, "lx offset");
_Static_assert(offsetof(DustGamepadState, ly) == 6, "ly offset");
_Static_assert(offsetof(DustGamepadState, rx) == 8, "rx offset");
_Static_assert(offsetof(DustGamepadState, ry) == 10, "ry offset");
_Static_assert(offsetof(DustGamepadState, connected) == 12, "connected offset");

extern int dust_gamepad_open(void);
extern void dust_gamepad_close(void);
extern int dust_gamepad_rescan(void);
extern int dust_gamepad_connected(void);
extern int dust_gamepad_poll(DustGamepadState *out);

static int all_zero(const DustGamepadState *st) {
    return st->buttons == 0u && st->lx == 0 && st->ly == 0 &&
           st->rx == 0 && st->ry == 0 && st->connected == 0u;
}

int main(void) {
    DustGamepadState st;

    dust_gamepad_close();
    dust_gamepad_close();
    if (dust_gamepad_connected() != 0 || dust_gamepad_poll(NULL) != -22) {
        fprintf(stderr, "FAIL: null gamepad pre-open semantics\n");
        return 1;
    }
    if (dust_gamepad_open() != 0 || dust_gamepad_open() != 0 ||
        dust_gamepad_connected() != 0 || dust_gamepad_rescan() != 0 ||
        dust_gamepad_poll(NULL) != -22) {
        fprintf(stderr, "FAIL: null gamepad open/rescan/connected semantics\n");
        return 2;
    }

    memset(&st, 0xFF, sizeof(st));
    if (dust_gamepad_poll(&st) != 0 || !all_zero(&st)) {
        fprintf(stderr, "FAIL: null gamepad poll did not zero state\n");
        return 3;
    }

    dust_gamepad_close();
    if (dust_gamepad_connected() != 0) {
        fprintf(stderr, "FAIL: null gamepad close left connected\n");
        return 4;
    }
    memset(&st, 0xFF, sizeof(st));
    if (dust_gamepad_poll(&st) != 0 || !all_zero(&st)) {
        fprintf(stderr, "FAIL: null gamepad poll after close\n");
        return 5;
    }
    printf("PASS: desktop_gamepad null C tests\n");
    return 0;
}
