#include <assert.h>
#include <stdint.h>
#include "../experiment/auto_small.h"

static const uint64_t page = 2u << 20;

int main(void) {
    SmallLedger ledger = {0};
    for (unsigned mask = 0; mask < 16; ++mask) {
        uint64_t bytes = (mask & 8) ? 65536 : 65537;
        assert(small_route(&ledger, mask & 1, mask & 2, mask & 4, bytes, page) ==
               (mask == 15));
    }
    assert(!small_route(&ledger, 1, 1, 1, 0, page));
    assert(!small_route(&ledger, 1, 1, 1, 1, 0));
    assert(small_route(&ledger, 1, 1, 1, 1, 32));
    assert(!small_route(&ledger, 1, 1, 1, 1, 31));
    assert(small_route(&ledger, 1, 1, 1, 32768, page / 2));
    assert(!small_route(&ledger, 1, 1, 1, 32769, page / 2));
    assert(!small_route(&ledger, 1, 1, 1, 65537, UINT64_MAX));
    assert(!small_route(&ledger, 1, 1, 1, UINT64_MAX, UINT64_MAX));
    /* No charge until the driver has actually returned a pointer. */
    assert(!ledger.spent && !ledger.live);
    for (unsigned i = 1; i <= 1024; ++i) {
        assert(small_route(&ledger, 1, 1, 1, 65536, page));
        small_record(&ledger, i);
    }
    assert(!small_route(&ledger, 1, 1, 1, 1, page));
    small_forget(&ledger, 0, 1);
    small_forget(&ledger, UINT64_MAX, 1);
    assert(ledger.spent == 1024 && ledger.live == 1024);
    for (unsigned i = 1; i <= 1024; i += 2) {
        small_forget(&ledger, i, 1);
        small_forget(&ledger, i, 1);
        assert(small_route(&ledger, 1, 1, 1, 1, page));
        small_record(&ledger, i);
        assert(ledger.live == 1024 && ledger.spent == 1024);
    }
    /* A queued free cannot be observed as a successful synchronous free,
       even if CUDA later recycles the same address. */
    small_forget(&ledger, 2, 0);
    small_forget(&ledger, 2, 1);
    assert(ledger.live == 1023 && ledger.spent == 1024);
    assert(!small_route(&ledger, 1, 1, 1, 1, page));
    small_forget(&ledger, 1, 1);
    assert(small_route(&ledger, 1, 1, 1, 1, page));
    small_record(&ledger, 2);
    small_forget(&ledger, 2, 1);
    assert(ledger.live == 1022 && ledger.spent == 1023);
    for (unsigned i = 3; i <= 1024; ++i) small_forget(&ledger, i, 0);
    assert(!ledger.live && ledger.spent == 1023);
    for (unsigned i = 0; i < 4096; ++i) {
        assert(small_route(&ledger, 1, 1, 1, 1, page));
        small_record(&ledger, UINT64_MAX);
        small_forget(&ledger, UINT64_MAX, 1);
    }
    small_record(&ledger, 9);
    small_forget(&ledger, 9, 0);
    assert(!ledger.live && ledger.spent == 1024);
    assert(!small_route(&ledger, 1, 1, 1, 1, page));
    return 0;
}
