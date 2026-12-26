#define _GNU_SOURCE
#include <stdatomic.h>
#include <stdint.h>
#include <stddef.h>

#if (defined(__linux__) || defined(__APPLE__)) && (defined(__x86_64__) || defined(__aarch64__))
#include <ucontext.h>
#define DUST_HAS_UCONTEXT 1
#else
#define DUST_HAS_UCONTEXT 0
#endif

static memory_order dust_map_order(int order) {
    switch (order) {
        case 1: return memory_order_acquire;
        case 2: return memory_order_release;
        case 3: return memory_order_acq_rel;
        case 4: return memory_order_seq_cst;
        default: return memory_order_relaxed;
    }
}

uint32_t dust_atomic_load_u32(const uint32_t *p, int order) {
    if (!p) return 0u;
    memory_order mo = dust_map_order(order);
    if (mo == memory_order_release || mo == memory_order_acq_rel) {
        mo = memory_order_seq_cst;
    }
    return atomic_load_explicit((const _Atomic uint32_t *)p, mo);
}

void dust_atomic_store_u32(uint32_t *p, uint32_t v, int order) {
    if (!p) return;
    memory_order mo = dust_map_order(order);
    if (mo == memory_order_acquire || mo == memory_order_acq_rel) {
        mo = memory_order_seq_cst;
    }
    atomic_store_explicit((_Atomic uint32_t *)p, v, mo);
}

int dust_atomic_cas_u32(uint32_t *p, uint32_t expected, uint32_t desired) {
    if (!p) return 0;
    uint32_t exp = expected;
    return atomic_compare_exchange_strong_explicit(
        (_Atomic uint32_t *)p, &exp, desired,
        memory_order_acq_rel, memory_order_acquire
    ) ? 1 : 0;
}

uint64_t dust_atomic_load_u64(const uint64_t *p, int order) {
    if (!p) return 0ull;
    memory_order mo = dust_map_order(order);
    if (mo == memory_order_release || mo == memory_order_acq_rel) {
        mo = memory_order_seq_cst;
    }
    return atomic_load_explicit((const _Atomic uint64_t *)p, mo);
}

void dust_atomic_store_u64(uint64_t *p, uint64_t v, int order) {
    if (!p) return;
    memory_order mo = dust_map_order(order);
    if (mo == memory_order_acquire || mo == memory_order_acq_rel) {
        mo = memory_order_seq_cst;
    }
    atomic_store_explicit((_Atomic uint64_t *)p, v, mo);
}

int dust_atomic_cas_u64(uint64_t *p, uint64_t expected, uint64_t desired) {
    if (!p) return 0;
    uint64_t exp = expected;
    return atomic_compare_exchange_strong_explicit(
        (_Atomic uint64_t *)p, &exp, desired,
        memory_order_acq_rel, memory_order_acquire
    ) ? 1 : 0;
}

uint64_t dust_ucontext_get_pc(const void *uc) {
#if DUST_HAS_UCONTEXT
    if (!uc) return 0ull;
    const ucontext_t *ctx = (const ucontext_t *)uc;
#if defined(__linux__) && defined(__x86_64__)
    return (uint64_t)ctx->uc_mcontext.gregs[REG_RIP];
#elif defined(__linux__) && defined(__aarch64__)
    return (uint64_t)ctx->uc_mcontext.pc;
#elif defined(__APPLE__) && defined(__x86_64__)
    return (uint64_t)ctx->uc_mcontext->__ss.__rip;
#elif defined(__APPLE__) && defined(__aarch64__)
    return (uint64_t)ctx->uc_mcontext->__ss.__pc;
#else
    (void)ctx;
    return 0ull;
#endif
#else
    (void)uc;
    return 0ull;
#endif
}

void dust_ucontext_set_pc(void *uc, uint64_t pc) {
#if DUST_HAS_UCONTEXT
    if (!uc) return;
    ucontext_t *ctx = (ucontext_t *)uc;
#if defined(__linux__) && defined(__x86_64__)
    ctx->uc_mcontext.gregs[REG_RIP] = (greg_t)pc;
#elif defined(__linux__) && defined(__aarch64__)
    ctx->uc_mcontext.pc = (unsigned long long)pc;
#elif defined(__APPLE__) && defined(__x86_64__)
    ctx->uc_mcontext->__ss.__rip = pc;
#elif defined(__APPLE__) && defined(__aarch64__)
    ctx->uc_mcontext->__ss.__pc = pc;
#else
    (void)ctx;
    (void)pc;
#endif
#else
    (void)uc;
    (void)pc;
#endif
}

int dust_nce_host_is_arm64(void) {
#if defined(__aarch64__)
    return 1;
#else
    return 0;
#endif
}

int dust_nce_enter_guest(uint64_t entry, uint64_t sp, uint64_t x0, uint64_t x1, uint64_t tpidrro, uint64_t *out_regs) {
#if defined(__aarch64__)
    if (!entry || !sp) return -22;
    uint64_t saved_tpidrro = 0;
    uint64_t ret_x0 = x0;
    uint64_t ret_x1 = x1;
    uint64_t ret_sp = sp;
    __asm__ volatile(
        "mrs %[saved], tpidrro_el0\n"
        "msr tpidrro_el0, %[tpidr]\n"
        "mov x9, sp\n"
        "mov sp, %[gsp]\n"
        "mov x0, %[rx0]\n"
        "mov x1, %[rx1]\n"
        "blr %[target]\n"
        "mov %[rx0], x0\n"
        "mov %[rx1], x1\n"
        "mov %[gsp], sp\n"
        "mov sp, x9\n"
        "msr tpidrro_el0, %[saved]\n"
        : [saved] "=&r" (saved_tpidrro), [rx0] "+r" (ret_x0), [rx1] "+r" (ret_x1), [gsp] "+r" (ret_sp)
        : [tpidr] "r" (tpidrro), [target] "r" (entry)
        : "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9",
          "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17", "x30",
          "memory", "cc"
    );
    if (out_regs) {
        out_regs[0] = ret_x0;
        out_regs[1] = ret_x1;
        out_regs[2] = ret_sp;
    }
    return 0;
#else
    (void)entry;
    (void)sp;
    (void)x0;
    (void)x1;
    (void)tpidrro;
    (void)out_regs;
    return -38;
#endif
}
