#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <assert.h>
#include <signal.h>
static int pid[3], mask[3], state[3], n, active;
int cuInit(unsigned flags){return flags;}
int cuDeviceGetCount(int *n){*n=2;return 0;}
int cuDeviceGet(int *d,int i){*d=i;return 0;}
int cuDeviceGetUuid_v2(unsigned char *u,int d){
    memset(u,0,16);
    u[15]=(unsigned char)(getenv("CUDA_VISIBLE_DEVICES") ? d+1 : 2-d);
    return 0;
}
static int entry(int p){
    for(int i=0;i<n;i++) if(pid[i]==p) return i;
    assert(n<3);
    char path[64],line[65536];
    snprintf(path,sizeof path,"/proc/%d/environ",p);
    FILE *f=fopen(path,"rb");
    assert(f);
    size_t len=fread(line,1,sizeof line,f);
    fclose(f);
    const char *key="CUDA_VISIBLE_DEVICES=";
    char *value=NULL;
    for(size_t i=0;i<len;i+=strlen(line+i)+1)
        if(!strncmp(line+i,key,strlen(key)))value=line+i+strlen(key);
    const char *order[]={"GPU-00000000-0000-0000-0000-000000000001","GPU-00000000-0000-0000-0000-000000000002","GPU-00000000-0000-0000-0000-000000000002,GPU-00000000-0000-0000-0000-000000000001"};
    assert(value && !strcmp(value,order[n]));
    mask[n]=n+1;
    assert(!(active&mask[n]));
    active|=mask[n];pid[n]=p;
    return n++;
}
int cuCheckpointProcessGetState(int p,int *out){*out=state[entry(p)];return 0;}
int cuCheckpointProcessLock(int p,uint32_t *args){
    int i=entry(p);assert(args[0]==1800 && state[i]==0);
    state[i]=1;return 0;
}
int cuCheckpointProcessCheckpoint(int p,void *args){
    int i=entry(p);assert(!args && state[i]==1 && (active&mask[i])==mask[i]);
    state[i]=2;active&=~mask[i];return 0;
}
int cuCheckpointProcessRestore(int p,void *args){
    for(int j=0;j<n;j++)if(state[j]==0 && kill(pid[j],0)!=0) {active&=~mask[j];state[j]=-1;}
    int i=entry(p);assert(!args && state[i]==2 && !(active&mask[i]));
    active|=mask[i];state[i]=1;return 0;
}
int cuCheckpointProcessUnlock(int p,void *args){
    int i=entry(p);assert(!args && state[i]==1);
    state[i]=0;return 0;
}
