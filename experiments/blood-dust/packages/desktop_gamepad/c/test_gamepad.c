#include <linux/input.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

// Expected ABI layout of Blood's desktop_gamepad.GamepadState.
typedef struct {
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

#ifdef DUST_GAMEPAD_TEST
extern size_t dust_test_state_size(void);
extern size_t dust_test_state_offset(int field);
extern int dust_test_button_bit_index(uint16_t code);
extern uint32_t dust_test_button_mask(uint16_t code);
extern int16_t dust_test_map_axis(int32_t raw, int32_t min, int32_t max, int32_t deadzone);
extern int dust_test_trigger_pressed(int32_t raw, int32_t min, int32_t max);
extern uint32_t dust_test_hat_mask(int32_t hat_x, int32_t hat_y);
extern void dust_test_reset_device(void);
extern void dust_test_set_abs(int code, int32_t min, int32_t max, int32_t value);
extern void dust_test_feed_event(uint16_t type, uint16_t code, int32_t value);
extern void dust_test_get_state(DustGamepadState *out);
#endif

#define MASK_A (1u << 0)
#define MASK_B (1u << 1)
#define MASK_X (1u << 2)
#define MASK_Y (1u << 3)
#define MASK_L (1u << 4)
#define MASK_R (1u << 5)
#define MASK_ZL (1u << 6)
#define MASK_ZR (1u << 7)
#define MASK_UP (1u << 8)
#define MASK_DOWN (1u << 9)
#define MASK_LEFT (1u << 10)
#define MASK_RIGHT (1u << 11)
#define MASK_START (1u << 12)
#define MASK_SELECT (1u << 13)
#define MASK_L3 (1u << 14)
#define MASK_R3 (1u << 15)
#define MASK_HOME (1u << 16)
#define MASK_CAPTURE (1u << 17)

static int g_failures = 0;

static void check(int ok, const char *what, int line) {
    if (!ok) {
        fprintf(stderr, "FAIL line %d: %s\n", line, what);
        g_failures++;
    }
}

#define CHECK(cond) check((cond) ? 1 : 0, #cond, __LINE__)

static void test_layout(void) {
#ifdef DUST_GAMEPAD_TEST
    CHECK(dust_test_state_size() == sizeof(DustGamepadState));
    CHECK(dust_test_state_offset(0) == offsetof(DustGamepadState, buttons));
    CHECK(dust_test_state_offset(1) == offsetof(DustGamepadState, lx));
    CHECK(dust_test_state_offset(2) == offsetof(DustGamepadState, ly));
    CHECK(dust_test_state_offset(3) == offsetof(DustGamepadState, rx));
    CHECK(dust_test_state_offset(4) == offsetof(DustGamepadState, ry));
    CHECK(dust_test_state_offset(5) == offsetof(DustGamepadState, connected));
    CHECK(dust_test_state_size() == 16u);
    CHECK(dust_test_state_offset(6) == (size_t)-1);
#endif
}

static void test_buttons(void) {
#ifdef DUST_GAMEPAD_TEST
    CHECK(dust_test_button_bit_index(BTN_SOUTH) == 0);
    CHECK(dust_test_button_bit_index(BTN_EAST) == 1);
    CHECK(dust_test_button_bit_index(BTN_NORTH) == 2);
    CHECK(dust_test_button_bit_index(BTN_WEST) == 3);
    CHECK(dust_test_button_bit_index(BTN_TL) == 4);
    CHECK(dust_test_button_bit_index(BTN_TR) == 5);
    CHECK(dust_test_button_bit_index(BTN_TL2) == 6);
    CHECK(dust_test_button_bit_index(BTN_TR2) == 7);
    CHECK(dust_test_button_bit_index(BTN_DPAD_UP) == 8);
    CHECK(dust_test_button_bit_index(BTN_DPAD_DOWN) == 9);
    CHECK(dust_test_button_bit_index(BTN_DPAD_LEFT) == 10);
    CHECK(dust_test_button_bit_index(BTN_DPAD_RIGHT) == 11);
    CHECK(dust_test_button_bit_index(BTN_START) == 12);
    CHECK(dust_test_button_bit_index(BTN_SELECT) == 13);
    CHECK(dust_test_button_bit_index(BTN_THUMBL) == 14);
    CHECK(dust_test_button_bit_index(BTN_THUMBR) == 15);
    CHECK(dust_test_button_bit_index(BTN_MODE) == 16);
    CHECK(dust_test_button_bit_index(KEY_HOMEPAGE) == 16);
    CHECK(dust_test_button_bit_index(KEY_CAMERA) == 17);
    CHECK(dust_test_button_bit_index(KEY_UP) == 8);
    CHECK(dust_test_button_bit_index(KEY_DOWN) == 9);
    CHECK(dust_test_button_bit_index(KEY_LEFT) == 10);
    CHECK(dust_test_button_bit_index(KEY_RIGHT) == 11);
    CHECK(dust_test_button_bit_index(999) == -1);
    CHECK(dust_test_button_mask(999) == 0u);
    CHECK(dust_test_button_mask(BTN_SOUTH) == MASK_A);
    CHECK(dust_test_button_mask(BTN_WEST) == MASK_Y);
    CHECK(dust_test_button_mask(KEY_CAMERA) == MASK_CAPTURE);
#endif
}

static void test_axis(void) {
#ifdef DUST_GAMEPAD_TEST
    CHECK(dust_test_map_axis(0, -32768, 32767, 0) == 0);
    CHECK(dust_test_map_axis(32767, -32768, 32767, 0) == 32767);
    CHECK(dust_test_map_axis(-32768, -32768, 32767, 0) == -32768);
    CHECK(dust_test_map_axis(40000, -32768, 32767, 0) == 32767);
    CHECK(dust_test_map_axis(-99999, -32768, 32767, 0) == -32768);
    CHECK(dust_test_map_axis(0, 0, 255, 0) == -32768);
    CHECK(dust_test_map_axis(255, 0, 255, 0) == 32767);
    CHECK(dust_test_map_axis(127, 0, 255, 0) == 0);
    CHECK(dust_test_map_axis(500, 10, 10, 0) == 0);
    CHECK(dust_test_map_axis(500, 10, 5, 0) == 0);
    CHECK(dust_test_map_axis(32767, -32768, 32767, 4000) == 32767);
    CHECK(dust_test_map_axis(-32768, -32768, 32767, 4000) == -32768);
    CHECK(dust_test_map_axis(1000, -32768, 32767, 4000) == 0);
    CHECK(dust_test_map_axis(32767, -32768, 32767, -10) ==
          dust_test_map_axis(32767, -32768, 32767, 0));
    CHECK(dust_test_map_axis(32767, -32768, 32767, 40000) == 0);
    CHECK(dust_test_map_axis(-32768, -32768, 32767, 40000) == -32768);
#endif
}

static void test_triggers_and_hat(void) {
#ifdef DUST_GAMEPAD_TEST
    CHECK(!dust_test_trigger_pressed(0, 0, 255));
    CHECK(!dust_test_trigger_pressed(190, 0, 255));
    CHECK(dust_test_trigger_pressed(191, 0, 255));
    CHECK(dust_test_trigger_pressed(255, 0, 255));
    CHECK(!dust_test_trigger_pressed(5, 5, 5));
    CHECK(!dust_test_trigger_pressed(500, 10, 5));
    CHECK(!dust_test_trigger_pressed(49, -100, 100));
    CHECK(dust_test_trigger_pressed(50, -100, 100));

    CHECK(dust_test_hat_mask(-1, 0) == MASK_LEFT);
    CHECK(dust_test_hat_mask(1, 0) == MASK_RIGHT);
    CHECK(dust_test_hat_mask(0, -1) == MASK_UP);
    CHECK(dust_test_hat_mask(0, 1) == MASK_DOWN);
    CHECK(dust_test_hat_mask(0, 0) == 0u);
    CHECK(dust_test_hat_mask(-1, -1) == (MASK_LEFT | MASK_UP));
    CHECK(dust_test_hat_mask(1, -1) == (MASK_RIGHT | MASK_UP));
    CHECK(dust_test_hat_mask(-1, 1) == (MASK_LEFT | MASK_DOWN));
    CHECK(dust_test_hat_mask(1, 1) == (MASK_RIGHT | MASK_DOWN));
    CHECK(dust_test_hat_mask(-99, 99) == (MASK_LEFT | MASK_DOWN));
#endif
}

static void test_events(void) {
#ifdef DUST_GAMEPAD_TEST
    DustGamepadState st;

    dust_test_reset_device();
    dust_test_feed_event(EV_KEY, BTN_SOUTH, 1);
    dust_test_get_state(&st);
    CHECK(st.buttons == MASK_A);
    dust_test_feed_event(EV_KEY, BTN_EAST, 2);
    dust_test_feed_event(EV_KEY, BTN_MODE, 1);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_A | MASK_B | MASK_HOME));
    dust_test_feed_event(EV_KEY, BTN_SOUTH, 0);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_B | MASK_HOME));
    dust_test_feed_event(EV_KEY, 999, 1);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_B | MASK_HOME));

    dust_test_reset_device();
    dust_test_feed_event(EV_ABS, ABS_X, 32767);
    dust_test_feed_event(EV_ABS, ABS_Y, -32768);
    dust_test_feed_event(EV_ABS, ABS_RX, 99999);
    dust_test_feed_event(EV_ABS, ABS_RY, -99999);
    dust_test_get_state(&st);
    CHECK(st.lx == 32767);
    CHECK(st.ly == -32768);
    CHECK(st.rx == 32767);
    CHECK(st.ry == -32768);

    dust_test_reset_device();
    dust_test_feed_event(EV_ABS, ABS_HAT0X, -1);
    dust_test_feed_event(EV_ABS, ABS_HAT0Y, 1);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_LEFT | MASK_DOWN));
    dust_test_feed_event(EV_ABS, ABS_HAT0X, 0);
    dust_test_feed_event(EV_ABS, ABS_HAT0Y, 0);
    dust_test_get_state(&st);
    CHECK(st.buttons == 0u);

    dust_test_reset_device();
    dust_test_set_abs(ABS_Z, 0, 255, 191);
    dust_test_get_state(&st);
    CHECK(st.buttons == MASK_ZL);
    dust_test_feed_event(EV_ABS, ABS_Z, 190);
    dust_test_get_state(&st);
    CHECK(st.buttons == 0u);
    dust_test_set_abs(ABS_GAS, 0, 255, 255);
    dust_test_get_state(&st);
    CHECK(st.buttons == MASK_ZL);
    dust_test_set_abs(ABS_RZ, 0, 255, 191);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_ZL | MASK_ZR));
    dust_test_feed_event(EV_ABS, ABS_RZ, 0);
    dust_test_get_state(&st);
    CHECK(st.buttons == MASK_ZL);
    dust_test_set_abs(ABS_BRAKE, 0, 255, 191);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_ZL | MASK_ZR));

    dust_test_reset_device();
    dust_test_feed_event(EV_KEY, BTN_SOUTH, 1);
    dust_test_feed_event(EV_ABS, ABS_X, 32767);
    dust_test_feed_event(EV_ABS, ABS_HAT0X, 1);
    dust_test_feed_event(EV_ABS, ABS_HAT0Y, -1);
    dust_test_feed_event(EV_SYN, SYN_DROPPED, 0);
    dust_test_get_state(&st);
    CHECK(st.buttons == (MASK_RIGHT | MASK_UP));
    CHECK(st.lx == 32767);

    dust_test_reset_device();
    dust_test_feed_event(EV_KEY, BTN_SOUTH, 1);
    dust_test_feed_event(EV_SYN, SYN_REPORT, 0);
    dust_test_feed_event(EV_MSC, 0, 1);
    dust_test_feed_event(EV_ABS, (uint16_t)(ABS_MAX + 1), 100);
    dust_test_get_state(&st);
    CHECK(st.buttons == MASK_A);
    CHECK(st.lx == 0 && st.ly == 0 && st.rx == 0 && st.ry == 0);
    (void)ABS_CNT;
#endif
}

static void test_public_api_no_devices(void) {
    DustGamepadState st;

    dust_gamepad_close();
    dust_gamepad_close();
    CHECK(dust_gamepad_connected() == 0);
    CHECK(dust_gamepad_poll(NULL) == -22);

    CHECK(dust_gamepad_open() == 0);
    CHECK(dust_gamepad_open() == 0);
    CHECK(dust_gamepad_connected() == 0 || dust_gamepad_connected() == 1);
    CHECK(dust_gamepad_poll(NULL) == -22);

    st.buttons = 123u;
    st.connected = 99u;
    CHECK(dust_gamepad_poll(&st) == 0);
    CHECK(st.connected == 0u || st.connected == 1u);
    CHECK((int)st.connected == dust_gamepad_connected());

    int rc = dust_gamepad_rescan();
    CHECK(rc == 0 || rc == 1);
    CHECK(rc == dust_gamepad_connected());
    rc = dust_gamepad_rescan();
    CHECK(rc == 0 || rc == 1);
    CHECK(rc == dust_gamepad_connected());

    CHECK(dust_gamepad_poll(&st) == 0);
    CHECK(st.connected == 0u || st.connected == 1u);
    CHECK((int)st.connected == dust_gamepad_connected());

    dust_gamepad_close();
    CHECK(dust_gamepad_connected() == 0);
    CHECK(dust_gamepad_poll(&st) == 0);
    CHECK(st.connected == 0u || st.connected == 1u);
    dust_gamepad_close();
    CHECK(dust_gamepad_connected() == 0);
}

int main(void) {
    test_layout();
    test_buttons();
    test_axis();
    test_triggers_and_hat();
    test_events();
    test_public_api_no_devices();
    if (g_failures != 0) {
        fprintf(stderr, "%d check(s) failed\n", g_failures);
        return 1;
    }
    printf("PASS: desktop_gamepad C tests\n");
    return 0;
}
