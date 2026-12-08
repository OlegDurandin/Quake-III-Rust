// Test-only readback of the drawable after GLW_ApplyGamma, immediately before
// presentation. The benchmark build prints one PERF tick per active demo frame.
#import <AppKit/AppKit.h>
#import <CommonCrypto/CommonDigest.h>
#import <OpenGL/gl.h>
#import <objc/runtime.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void (*present)(id, SEL);

static void capture(id context, SEL selector) {
    static FILE *ticks;
    static unsigned frame, last;
    if (!ticks) {
        ticks = fopen(getenv("Q3_GAMMA_LOG"), "r");
        if (!ticks) abort();
    }
    clearerr(ticks);
    char line[4096];
    while (fgets(line, sizeof(line), ticks)) {
        if (strncmp(line, "PERF tick ", 10) == 0) ++frame;
    }

    if (frame != last && (frame == 40 || frame == 160 || frame == 320 ||
                          frame == 640 || frame == 960 || frame == 1200)) {
        last = frame;
        NSView *view = [(NSOpenGLContext *)context view];
        NSSize size = [view convertRectToBacking:view.bounds].size;
        GLsizei w = (GLsizei)size.width, h = (GLsizei)size.height;
        size_t length = (size_t)w * h * 4;
        if (!length || length > UINT32_MAX) abort();
        unsigned char *pixels = malloc(length);
        if (!pixels) abort();
        glPushAttrib(GL_PIXEL_MODE_BIT);
        glReadBuffer(GL_BACK);
        glPushClientAttrib(GL_CLIENT_PIXEL_STORE_BIT);
        glPixelStorei(GL_PACK_ALIGNMENT, 1);
        glPixelStorei(GL_PACK_ROW_LENGTH, 0);
        glPixelStorei(GL_PACK_SKIP_ROWS, 0);
        glPixelStorei(GL_PACK_SKIP_PIXELS, 0);
        glReadPixels(0, 0, w, h, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
        glPopClientAttrib();
        glPopAttrib();
        unsigned char digest[CC_SHA256_DIGEST_LENGTH];
        CC_SHA256(pixels, (CC_LONG)length, digest);
        free(pixels);
        fprintf(stderr, "PIX %u %d %d ", frame, w, h);
        for (size_t i = 0; i < sizeof(digest); ++i) fprintf(stderr, "%02x", digest[i]);
        fputc('\n', stderr);
    }
    present(context, selector);
}

__attribute__((constructor)) static void install(void) {
    Method method = class_getInstanceMethod(NSOpenGLContext.class, @selector(flushBuffer));
    present = (void *)method_setImplementation(method, (IMP)capture);
}
