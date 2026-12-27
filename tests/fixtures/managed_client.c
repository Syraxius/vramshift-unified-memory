#define _GNU_SOURCE
#include <assert.h>
#include <dlfcn.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>
#include <sys/syscall.h>
#include <linux/futex.h>
#include <stdint.h>
static volatile uint32_t *m;
static void wait_state(unsigned status) {
    for (int i=0;m[3]!=status;i++){assert(i<2000);usleep(1000);}
}
int main(void) {
    m=mmap(NULL,16,PROT_READ|PROT_WRITE,MAP_SHARED,9,0);
    assert(m!=MAP_FAILED&&m[2]==1&&m[3]==0);
    assert(dlopen("libcuda.so.1",RTLD_NOW|RTLD_GLOBAL));
    int (*alloc)(void **,size_t,unsigned)=dlsym(RTLD_DEFAULT,"cudaMallocManaged");
    void *ptr;
    assert(alloc&&alloc(&ptr,1<<20,0)==1);
    assert(!alloc(&ptr,256,1)&&(uintptr_t)ptr==256&&m[3]==0);
    assert(!alloc(&ptr,1<<20,1)&&(uintptr_t)ptr==1<<20);
    if(getenv("LIMITED")||getenv("MANY")){wait_state(3);return 0;}
    wait_state(1);m[0]=!getenv("OPEN");
    for(int i=0;i<(getenv("OK")?10:1);i++){
        m[3]=2;syscall(SYS_futex,m+3,FUTEX_WAKE,1,NULL,NULL,0);wait_state(getenv("OK")?1:3);
    }
    return 0;
}
