/* A real client of the public forwarding ABI against tests/auto_driver.c. */
#define _GNU_SOURCE
#include <assert.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <unistd.h>
#define CASE(x) (getenv("TEST_" #x) != NULL)
#define WAIT(expr) do { int n=600; while (!(expr)) { assert(--n>0); usleep(10000); }} while (0)
#define LOCK(fd,mode) assert(!flock(fd,LOCK_##mode))
#define LOAD(name,...) int (*name)(__VA_ARGS__)=dlsym(driver,#name); assert(name)
static int (*sync_call)(void *);
static int (*init)(unsigned);
static int state(const char *expected) {
    char path[48],line[1024];
    snprintf(path,sizeof(path),"app-%d",getpid());
    FILE *f=fopen(path,"r");
    if (!f) return 0;
    int ok=fgets(line,sizeof(line),f) && !strncmp(line,expected,strlen(expected)) && line[strlen(expected)]=='\t';
    fclose(f);
    return ok;
}
static int channel(const char *name) {
    int fd=open(name,O_CREAT|O_RDWR,0600);
    assert(fd>=0);
    return fd;
}
static int available(int fd,int how) {
    if (flock(fd,how|LOCK_NB)==0) return 1;
    assert(errno==EWOULDBLOCK);
    return 0;
}
static int contested(int fd) {
    if (!available(fd,LOCK_EX)) return 1;
    LOCK(fd,UN);
    return 0;
}
static void *enter(void *unused) { (void)unused;assert(init(0)==0);return NULL; }
static void *submit(void *arg) { return (void *)(uintptr_t)sync_call(arg); }
static void join_case(void *driver,const char *name,int waiter) {
    LOAD(test_readings,void); LOAD(test_saves,void); LOAD(test_attempts,void);
    LOAD(cuMemAlloc_v2,uint64_t *,size_t); LOAD(cuMemCreate,uint64_t *,size_t,void *,uint64_t);
    int ask=channel("joining"), second=channel("resident-b");
    LOCK(ask,EX);usleep(350000);
    assert(test_readings()==0);
    uint64_t slot;
    assert(!cuMemAlloc_v2(&slot,1<<27));
    if (!strncmp(name,"JOIN_ACTIVE",11)||CASE(JOIN_LOCK_BUSY)) {
        for (int i=0;i<40;i++){assert(sync_call((void *)19)==19);usleep(6000);}
        assert(!test_readings());
        int actual=channel("pair-request");
        LOCK(actual,EX);
        if (CASE(JOIN_ACTIVE_CANCEL)||CASE(JOIN_ACTIVE_PRESSURE)) {
            LOAD(test_at_lock,void);
            void (*resume)(void)=dlsym(driver,"test_resume_lock");
            WAIT(test_at_lock());
            assert(test_readings()==2);
            if (CASE(JOIN_ACTIVE_CANCEL)) LOCK(actual,UN); else LOCK(waiter,SH);
            resume();
        } else {
            int target=CASE(JOIN_ACTIVE)||CASE(JOIN_ACTIVE_LATE)?3:2;
            WAIT((sync_call((void *)24)==24 && test_readings()>=target));
        }
        int offer=channel("pair-offer"); LOCK(offer,SH);
        assert(available(second,LOCK_EX)==CASE(JOIN_ACTIVE));
        assert(sync_call((void *)22)==22 && !test_saves());
        LOCK(offer,UN);
        if (CASE(JOIN_ACTIVE_PRESSURE)) { WAIT(state("parked")); assert(test_saves()==1); }
    } else if (CASE(JOIN)) {
        WAIT(test_readings()>=3); WAIT(state("active"));
        assert(sync_call((void *)21)==21 && available(second,LOCK_EX));
        assert(!cuMemAlloc_v2(&slot,100)&&slot==100);
        int arg=0;
        assert(!cuMemCreate(&slot,62<<20,&arg,0)&&slot==(62<<20));
        assert(!test_saves()&&!test_attempts());
    } else {
        WAIT(test_readings()>=2);
        int offer=channel("pair-offer"); LOCK(offer,SH);
        assert(sync_call((void *)27)==27 && state("active") && !test_saves());
        LOCK(offer,UN); LOCK(waiter,SH);
        WAIT(state("parked")); assert(test_saves()==1);
    }
}
int main(int argc,char **argv) {
    assert(argc==2);
    void *driver=dlopen("libcuda.so.1",RTLD_NOW);
    assert(driver);
    init=dlsym(driver,"cuInit");
    LOAD(test_readings,void); LOAD(test_saves,void); LOAD(test_attempts,void);
    LOAD(cuGetProcAddress_v2,const char *,void **,int,uint64_t,int *);
    int waiter=channel("waiters"),lease=channel("lease");
    int join=!strncmp(argv[1],"JOIN",4);
    pthread_t worker;
    if (join){
        LOCK(lease,EX);
        assert(!pthread_create(&worker,NULL,enter,NULL));
        WAIT(contested(waiter));LOCK(lease,UN);pthread_join(worker,NULL);
    } else assert(!init(0));
    assert(state("active"));
    int q=-1;void *ptr=NULL;
    assert(!cuGetProcAddress_v2("cuStreamSynchronize",&ptr,12080,2,&q)&&!q);
    assert(ptr==dlsym(driver,"cuStreamSynchronize_ptsz"));
    sync_call=ptr;assert(sync_call((void *)17)==17);
    if (join) {join_case(driver,argv[1],waiter);return 0;}
    if (!strncmp(argv[1],"IDLE",4)){
        LOCK(waiter,SH); WAIT(state("parked")); LOCK(waiter,UN);
        assert(sync_call((void *)31)==31); WAIT(state("active"));
        assert(test_attempts()==1&&test_readings()==(CASE(IDLE_FIXED)?1:CASE(IDLE_DRIFT)?2:3));
        assert(available(lease,LOCK_SH)==(CASE(IDLE)||CASE(IDLE_WIDE)));return 0;
    }
    if (CASE(FUTURE)||CASE(UNKNOWN_STATE)){
        assert(!cuGetProcAddress_v2("cuFutureKernel",&ptr,14000,0,&q));
        assert(((int(*)(void))ptr)()==123);
        WAIT(state(CASE(FUTURE)?"bypassed":"resident"));
        assert(available(lease,LOCK_EX)==CASE(FUTURE));
        if (CASE(FUTURE)) assert(sync_call((void *)27)==27&&!test_saves());
        return 0;
    }
    LOAD(cuStreamBeginCapture_v2,void *,unsigned); LOAD(cuStreamEndCapture,void *,void **);
    LOAD(test_syncing,void);
    void (*hold)(int)=dlsym(driver,"test_hold");
    assert(!cuStreamBeginCapture_v2(NULL,0)); LOCK(waiter,SH);
    usleep(280000);assert(state("active"));
    hold(1);assert(!pthread_create(&worker,NULL,submit,NULL));WAIT(test_syncing());
    assert(!cuStreamEndCapture(NULL,NULL));usleep(280000);assert(state("active"));
    hold(0);pthread_join(worker,NULL);
    if (CASE(DENIED)||CASE(FALSE_SUCCESS)){
        WAIT(state("bypassed")); assert(available(lease,LOCK_EX));
        assert(sync_call((void *)29)==29&&test_saves()==1);return 0;
    }
    WAIT(state("parked"));assert(available(lease,LOCK_EX));LOCK(waiter,UN);
    pthread_t threads[4];
    for(int i=0;i<4;i++)assert(!pthread_create(&threads[i],NULL,submit,(void *)31));
    WAIT(state("waiting"));
    for(int i=0;i<4;i++)assert(pthread_tryjoin_np(threads[i],NULL)==EBUSY);
    LOCK(lease,UN);
    if(!CASE(ENDED)){
        WAIT(state("retrying"));
        for(int i=0;i<4;i++)assert(pthread_tryjoin_np(threads[i],NULL)==EBUSY);
    }
    for(int i=0;i<4;i++){void *result;pthread_join(threads[i],&result);assert((uintptr_t)result==(CASE(ENDED)?4:31));}
    if(CASE(ENDED))return 0;
    assert(test_attempts()==2);WAIT(state("active"));
    if(CASE(BUSY)) assert(test_readings()==2&&!available(lease,LOCK_SH));
    if(CASE(WARM)||CASE(WARM_ERROR)||CASE(NO_MONITOR)){
        LOCK(waiter,SH);WAIT(state("parked"));LOCK(waiter,UN);
        assert(sync_call((void *)11)==11);WAIT(state("active"));
        if(CASE(NO_MONITOR)){assert(test_readings()==2&&!available(lease,LOCK_SH));return 0;}
        assert(test_readings()==3&&available(lease,LOCK_SH));LOCK(lease,UN);
        LOAD(cuMemGetInfo_v2,size_t *,size_t *);LOAD(test_queries,void);
        size_t free_bytes,total;
        assert(!cuMemGetInfo_v2(&free_bytes,&total)&&free_bytes==(3UL<<30)&&test_queries()==1);
        assert(cuMemGetInfo_v2(&free_bytes,&total)==(CASE(WARM_ERROR)?2:0)&&test_queries()==3);
        if(!CASE(WARM_ERROR))assert(free_bytes==(3UL<<30)&&total==(8UL<<30));
        assert(cuMemGetInfo_v2(NULL,&total)==1&&test_queries()==4);
    }
    return 0;
}
