/* Shared by the Windows automatic worker and the driver-independent tests.
 * All quantities are bytes. An estimate may choose the order of attempts,
 * never the result returned to the application. */
#pragma once
#include <stdint.h>
#include "automatic.h"

static inline uint64_t pressure_left(uint64_t limit, uint64_t used) {
    return used < limit ? limit - used : 0;
}

static inline uint64_t pressure_credit(uint64_t cap, uint64_t live, uint64_t ram,
                                       uint64_t commit) {
    uint64_t room = pressure_left(cap / 2, live);
    uint64_t spare = (ram < commit ? ram : commit) / 4;
    return room < spare ? room : spare;
}

static inline int pressure_allowed(int exclusive, int single, int safe, int complete) {
    return auto_pressure_fence[!!exclusive + 2*!!single + 4*!!safe + 8*!!complete];
}

static inline int pressure_verified(int original, int copied, int compared, int accessible) {
    return auto_pressure_replace[!!original + 2*!!copied + 4*!!compared + 8*!!accessible];
}

/* A query can precede a temporary workspace. Only undo a loan when a
 * large allocation has actually come back and outstanding demand is at
 * the original watermark. Do not promote beyond physical device charge. */
static inline int pressure_return_due(uint64_t anchor, uint64_t before, uint64_t after) {
    return anchor && before > anchor && after <= anchor &&
        before - anchor >= (32u << 20);
}

static inline uint64_t pressure_promotable(uint64_t cap, uint64_t logical,
                                          uint64_t host, uint64_t free_now) {
    if (logical < host) return 0;
    uint64_t room = pressure_left(cap, logical-host);
    uint64_t floor = cap/48;
    if (floor > (512u << 20)) floor = 512u << 20;
    uint64_t usable = pressure_left(free_now, floor);
    return room < usable ? room : usable;
}

/* A release may be invisible in the next driver sample. Allow a bounded
 * gap between credit retired and free memory observed. Charge every move
 * against this budget even if other processes consume all the gain. */
static inline uint64_t pressure_budget(uint64_t target, uint64_t observed) {
    uint64_t need = pressure_left(target, observed);
    uint64_t slack = target/2;
    if (slack > (1024u << 20)) slack = 1024u << 20;
    return !need ? 0 : need > UINT64_MAX - slack ? UINT64_MAX : need + slack;
}
