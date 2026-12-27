#include <stdio.h>
#include <stdint.h>
static int owner, state[2], pid[2], next, fail = 1;
static int *entry(int p) {
    for (int i=0; i<next; i++) if(pid[i]==p) return &state[i];
#ifdef ADAPTIVE
    if (next==2) return NULL;
#else
    if (next==2 || owner) return NULL;
#endif
    owner=p; pid[next]=p;
    return &state[next++];
}
#include <stdlib.h>
#include <string.h>
#include <assert.h>
typedef struct {void *address; size_t size; void *stream;} Mapping;
typedef struct {void *handle; Mapping *devices; unsigned count;} Info;
static unsigned char gpu[(6<<20)+3];
static Mapping mapping = {gpu, sizeof gpu, &mapping};
static Info info = {&mapping,&mapping,1};
static int active, clears, outstanding, short_runs;
int cuDeviceGetCount(int *n){*n=1;return 0;}
#ifdef MANAGED
int cuDeviceGetAttribute(int *out,int attr,int device){
    assert(attr==89 && !device); *out=1; return 0;
}
int cuCtxGetCurrent(void **out){*out=&mapping;return 0;}
int cuCtxSynchronize(void){return 0;}
int cudaMallocManaged(void **out,size_t bytes,unsigned flags){
    assert(bytes==sizeof gpu && flags==1); *out=gpu; return 0;
}
#endif
int cuDriverGetVersion(int *v){*v=13050;return 0;}
int cuDeviceGet(int *d,int n){*d=0;return n;}
int cuDevicePrimaryCtxRetain(void **p,int d){*p=&mapping;return d;}
int cuDevicePrimaryCtxRelease_v2(int d){return d;}
int cuCtxPushCurrent_v2(void *p){return p!=&mapping;}
int cuCtxPopCurrent_v2(void **p){*p=&mapping;return 0;}
int cuMemAllocHost_v2(void **p,size_t n){*p=malloc(n);return !*p;}
int cuMemFreeHost(void *p){free(p);return 0;}
int cuEventCreate(void **p,unsigned flags){*p=calloc(1,1);return flags!=2;}
int cuEventDestroy_v2(void *p){free(p);return 0;}
int cuEventRecord(unsigned char *p,void *s){
    assert(!*p && s==&mapping && outstanding<2);
    *p=1; outstanding++; return 0;
}
int cuEventSynchronize(unsigned char *p){assert(*p==1); *p=0; outstanding--; return 0;}
int cuStreamSynchronize(void *s){return s!=&mapping;}
int cuMemcpyDtoHAsync_v2(void *dst,void *src,size_t n,void *s){
    memcpy(dst,src,n); return s!=&mapping;
}
int cuMemcpyHtoDAsync_v2(void *dst,void *src,size_t n,void *s){
    static int injected;
    if(n==(64<<10)) {
        assert(dst==gpu || dst==gpu+(2<<20)-(64<<10));
        short_runs++;
    }
    memcpy(dst,src,n);
#ifdef PERSISTENT
    if (n) ((unsigned char*)dst)[n-1]^=1;
#else
    if (!injected++ && n) ((unsigned char*)dst)[n-1]^=1;
#endif
    return s!=&mapping;
}
int cuMemsetD8Async(void *dst,unsigned char value,size_t n,void *s){
    assert(!value); clears++; memset(dst,value,n); return s!=&mapping;
}
static void sample(int p) {
    memset(gpu,0,sizeof gpu);
    gpu[0]=1; gpu[(2<<20)-1]=2;
    gpu[sizeof gpu-1]=(unsigned char)(p|1);
}
static int begin(int p,void *args,int restore) {
    size_t offset=restore?16:0;
    for(size_t i=0;i<64;i++)
        if(i<offset || i>=offset+8) assert(!((char*)args)[i]);
    Info **out=*(Info***)((char*)args+offset);
    assert(!*out && !active);
    *out=&info; active=p; clears=short_runs=0;
    if(restore) memset(gpu,0xab,sizeof gpu); else sample(p);
    *entry(p)=restore?5:4;
    return 0;
}
int cuCheckpointOperationComplete(void *h){
    assert(h==info.handle && active && !outstanding);
    int *s=entry(active);
    assert(*s==4 || *s==5);
    if(*s==4){ *s=2; owner=0; }
    else {
        // Two entirely zero tiles, plus the sparse tile cleared before
        // uploading its first and last 64 KiB. Verify every resulting byte.
        assert(clears==3 && short_runs==2 && gpu[0]==1 && gpu[(2<<20)-1]==2);
        for(size_t i=1;i<(2<<20)-1;i++)assert(!gpu[i]);
        assert(!gpu[6<<20] && !gpu[(6<<20)+1]);
        assert(gpu[sizeof gpu-1]==(unsigned char)(active|1));
        for(size_t i=2<<20;i<(6<<20);i++)assert(!gpu[i]);
        *s=1; owner=active;
    }
    active=0;
    return 0;
}
int cuInit(unsigned flags) { return flags; }
int cuCheckpointProcessGetState(int p, int *out) {
    int *s=entry(p);
    if (!s) return 1;
    *out=*s; return 0;
}
int cuCheckpointProcessLock(int p, uint32_t *args) {
#ifdef ADAPTIVE
    owner=p;
#endif
    if (p!=owner || *entry(p)!=0 || !args || args[0]!=1800) return 1;
    for (int i=1; i<16; i++) if (args[i]) return 1;
    if (next==2 && fail) { fail=0; return 909; }
#ifdef MANAGED
    if (p==pid[0]) owner=0;
#endif
    *entry(p)=1; return 0;
}
int cuCheckpointProcessCheckpoint(int p, void *args) {
#ifdef MANAGED
    assert(p!=pid[0]);
#endif
    if (p!=owner || *entry(p)!=1) return 1;
    if(args)return begin(p,args,0);
    *entry(p)=2; owner=0; return 0;
}
int cuCheckpointProcessRestore(int p, void *args) {
#ifdef MANAGED
    assert(p!=pid[0]);
#endif
    if (owner || *entry(p)!=2) return 1;
    if(args)return begin(p,args,1);
    *entry(p)=1; owner=p; return 0;
}
int cuCheckpointProcessUnlock(int p, void *args) {
#ifdef MANAGED
    if (p==pid[0]) {assert(!owner && !args); owner=p;}
#endif
    if (p!=owner || *entry(p)!=1) return 1;
    *entry(p)=0; return 0;
}
