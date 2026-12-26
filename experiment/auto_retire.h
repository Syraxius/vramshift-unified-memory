#pragma once

/* Table indices can change on any free, sort or split. Keep the event on
 * the allocation itself, and rescan after destroying a split allocation.
 * Never wait here. A different stream can still need a host submission. */
static void retire_ready(void) {
    if (!pending_frees || captures) return;
    CUcontext current;
    if (real_CtxGetCurrent(&current) != CUDA_SUCCESS || !current) return;
    for (size_t i = 0; pending_frees && i < count;) {
        Block *b = blocks + i;
        CUevent done = b->retirement;
        if (!done || b->origin != current) { ++i; continue; }
        int live = !b->direct && !b->page && (!b->allocation || b->ptr == b->allocation);
        int complete = real_EventQuery(done) == CUDA_SUCCESS;
        if (!auto_retire_async[!!done + 2 * (b->origin == current) + 4 * complete + 8 * live]) {
            ++i;
            continue;
        }
        int split = !!b->allocation;
        if (release_mapping(i, b->ptr, 1) != CUDA_SUCCESS) { ++i; continue; }
        --pending_frees;
        destroy_free(done);
        if (split) i = 0;
    }
}
