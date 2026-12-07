/* Measurement-only entry points linked with the original CMake release objects. */
#include "server/server.h"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int bits(float f) { int i; memcpy(&i, &f, sizeof(i)); return i; }

void bench_boot(const char *base, const char *home) {
    char cmd[MAX_STRING_CHARS];
    snprintf(cmd, sizeof(cmd), "set dedicated 1 +set fs_basepath \"%s\" +set fs_homepath \"%s\" +set vm_game 2 +set sv_pure 0 +set g_log \"\" +set net_port 0 +set sv_master1 \"\"", base, home);
    Com_Init(cmd);
    extern cvar_t *cl_shownet;
    cl_shownet=Cvar_Get("cl_shownet","0",0);
    SV_SpawnServer("q3dm17", qfalse);
    client_t *client = &svs.clients[0];
    Q_strncpyz(client->userinfo, "\\name\\Bench", sizeof(client->userinfo));
    if (VM_Call(gvm, GAME_CLIENT_CONNECT, 0, qtrue, qfalse)) abort();
    usercmd_t zero = {0};
    SV_ClientEnterWorld(client, &zero);
}

int bench_geometry(int point, const float *rows, int count) {
    unsigned result = 0;
    for (int i = 0; i < count; ++i, rows += 12) {
        if (point) result += CM_PointContents(rows, 0);
        else {
            trace_t t;
            CM_BoxTrace(&t, rows, rows+3, rows+6, rows+9, 0, -1, qfalse);
            result += (unsigned)(t.fraction * 10000.0f + 0.5f);
        }
    }
    return result;
}

int bench_delta(void) {
    byte buf[8192];
    msg_t msg;
    MSG_Init(&msg, buf, sizeof(buf));
    entityState_t from = {0}, to = {0};
    for (int i=1; i<=64; ++i) {
        to.number=i; to.frame=i; to.origin[0]=i*0.25f;
        MSG_WriteDeltaEntity(&msg, &from, &to, qfalse);
    }
    MSG_BeginReading(&msg);
    int sum=0;
    for (int i=1; i<=64; ++i) {
        int n=MSG_ReadBits(&msg,GENTITYNUM_BITS);
        MSG_ReadDeltaEntity(&msg,&from,&to,n);
        sum+=to.frame;
    }
    return sum;
}

int bench_huff(const byte *input, int len) {
    byte buf[8192];
    msg_t msg={0};
    msg.data=buf; msg.maxsize=sizeof(buf); msg.cursize=len;
    memcpy(buf,input,len);
    Huff_Compress(&msg,0);
    Huff_Decompress(&msg,0);
    return msg.cursize==len && !memcmp(buf,input,len);
}

int bench_pmove(void) {
    playerState_t ps={0};
    ps.pm_type=PM_NOCLIP;
    ps.speed=320;
    ps.stats[STAT_HEALTH]=100;
    pmove_t pm={0}; pm.ps=&ps; pm.cmd.forwardmove=80;
    for (int i=1; i<=32; ++i) {
        pm.cmd.serverTime=i*16;
        Pmove(&pm);
    }
    return bits(ps.origin[0]);
}

void trap_SnapVector(float *v) { Sys_SnapVector(v); }
