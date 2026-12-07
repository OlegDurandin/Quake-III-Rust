#include "client/snd_local.h"
static short output[32768];
void bench_audio_init(void) {
    dma.channels=2; dma.samples=32768; dma.samplebits=16; dma.speed=22050;
    dma.buffer=(byte *)output;
    s_testsound=Cvar_Get("s_testsound","0",0);
    s_volume=Cvar_Get("s_volume","0.8",0);
    for(int i=0;i<512;i++){
        s_rawsamples[i].left=i*256;
        s_rawsamples[i].right=-i*256;
    }
}
int bench_audio(void) {
    s_rawend=512; s_paintedtime=0;
    S_PaintChannels(512);
    return output[1022];
}
