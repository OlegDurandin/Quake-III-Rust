/* macOS build shims for the 1999 q3map and bspc sources: POSIX names they lack. */
#include <unistd.h>
#include <ctype.h>
#include <string.h>
typedef int ATOM;
#define getwd(b) getcwd((b), 256)
static inline char *q3map_strlwr(char *s) { for (char *p = s; *p; p++) *p = (char)tolower((unsigned char)*p); return s; }
#define strlwr q3map_strlwr
#include <time.h>
#define CLK_TCK CLOCKS_PER_SEC
#include <stdint.h>
