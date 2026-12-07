#include "renderer/tr_local.h"
#include <stdlib.h>
static const byte *input;
static int length;
static int read_image(const char *name, void **buffer) { if(buffer) *buffer=(void *)input; return length; }
static void release_image(void *buffer) { (void)buffer; }
static void *alloc_image(int size) { return malloc(size); }

int bench_image(const char *name, const byte *data, int size) {
    input=data; length=size;
    ri.FS_ReadFile=read_image; ri.FS_FreeFile=release_image; ri.Malloc=alloc_image; ri.Free=free;
    byte *pic=NULL;
    int w,h;
    R_LoadImage(name,&pic,&w,&h);
    if (!pic || w<=0 || h<=0) abort();
    int result=(w*h)^pic[(w*h-1)*4];
    free(pic);
    return result;
}
