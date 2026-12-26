/* Actual retirement logic against adversarial driver event responses. */
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include "../experiment/automatic.h"

enum { CUDA_SUCCESS, ERROR, BUSY };
typedef int CUevent, CUcontext;
typedef struct {
    CUevent retirement;
    CUcontext origin;
    unsigned ptr, allocation;
    int direct, page;
} Block;
static Block blocks[5];
static int captures, outcomes[6], destroyed[6], fail_release;
static size_t count, pending_frees;
static CUcontext current = 1;
static int real_CtxGetCurrent(CUcontext *out) { *out = current; return current ? CUDA_SUCCESS : ERROR; }
static int real_EventQuery(CUevent e) { assert(!destroyed[e]); return outcomes[e]; }
static void destroy_free(CUevent e) { assert(!destroyed[e]++); }
static int release_mapping(size_t i, unsigned ptr, int ordered) {
    Block head = blocks[i];
    assert(head.ptr == ptr && ordered && head.origin == current);
    assert(head.retirement && !outcomes[head.retirement] && !head.direct && !head.page);
    if (fail_release) return ERROR;
    if (!head.allocation) {
        blocks[i] = blocks[--count];
    } else {
        /* Force a move to a previously visited index. */
        for (size_t j = 0; j < count;) {
            if (blocks[j].allocation == ptr) blocks[j] = blocks[--count];
            else ++j;
        }
    }
    return CUDA_SUCCESS;
}
#include "../experiment/auto_retire.h"

int main(void) {
    for (unsigned mask = 0; mask < 16; mask++) {
        assert(auto_retire_async[mask] == (mask == 15));
        assert(auto_async_mapping[mask] == (mask == 15));
        assert(auto_native_exit[mask] == (mask == 7));
        assert(auto_pool_local[mask] == ((mask & 3) == 3 && (mask & 12)));
        assert(auto_retry_pool[mask] == (mask == 15));
        assert(auto_detach[mask] == ((mask & 1) && ((mask & 2) || (mask & 12) == 12)));
        assert(auto_recall_query[mask] == (mask == 15));
    }
    blocks[0] = (Block){.origin=1, .ptr=101, .allocation=100};
    blocks[1] = (Block){.origin=1, .ptr=10, .retirement=1};
    blocks[2] = (Block){.origin=1, .ptr=100, .allocation=100, .retirement=2};
    blocks[3] = (Block){.origin=2, .ptr=30, .retirement=3};
    blocks[4] = (Block){.origin=1, .ptr=40, .retirement=4};
    count = 5;
    pending_frees = 4;
    captures = 1;
    retire_ready();
    captures = 0;
    current = 0;
    retire_ready();
    current = 1;
    fail_release = 1;
    retire_ready();
    assert(count == 5 && pending_frees == 4);
    fail_release = 0;
    outcomes[1] = BUSY;
    outcomes[2] = ERROR;
    blocks[4].direct = 1;
    retire_ready();
    assert(count == 5 && pending_frees == 4);
    blocks[4].direct = 0;
    outcomes[2] = CUDA_SUCCESS;
    retire_ready();
    assert(count == 2 && pending_frees == 2);
    assert(destroyed[2] && destroyed[4] && !destroyed[1] && !destroyed[3]);
    outcomes[1] = CUDA_SUCCESS;
    retire_ready();
    assert(count == 1 && pending_frees == 1 && destroyed[1] && !destroyed[3]);
    current = 2;
    retire_ready();
    retire_ready();
    assert(!count && !pending_frees && destroyed[3]);
    return 0;
}
