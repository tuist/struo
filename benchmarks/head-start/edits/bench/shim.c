#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
/* Same shim for Cargo and Struo: MALLOC_CONF comes from a flag file. */
int main(int c,char**v){char b[512];int f=open("/workspace/hp-on",O_RDONLY|O_CLOEXEC);
 if(f>=0){ssize_t n=read(f,b,511);close(f);if(n>0){b[n]=0;b[strcspn(b,"\n")]=0;setenv("MALLOC_CONF",b,1);
  int g=open("/workspace/hp-count",O_WRONLY|O_CREAT|O_APPEND|O_CLOEXEC,0644);if(g>=0){write(g,"x",1);close(g);}}}
 v[0]="/workspace/h/.rustup/toolchains/hp/bin/rustc-real";execv(v[0],v);return 127;}
