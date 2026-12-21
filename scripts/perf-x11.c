// An XWayland toplevel with one changed rectangle per 60 Hz tick.
#include <X11/Xlib.h>
#include <time.h>
#include <stdlib.h>

int main(int argc, char **argv) {
    Display *d = XOpenDisplay(NULL);
    if (!d || argc != 2) return 1;
    int full = atoi(argv[1]);
    Window w = XCreateSimpleWindow(d, DefaultRootWindow(d), 180, 180,
                                   800, 520, 0, 0, 0);
    XStoreName(d, w, "Aurora X11 benchmark");
    GC gc = XCreateGC(d, w, 0, NULL);
    XMapWindow(d, w);
    struct timespec next;
    clock_gettime(CLOCK_MONOTONIC, &next);
    for (unsigned frame = 0; ; ++frame) {
        XSetForeground(d, gc, frame % 2 ? 0x1fc97a : 0x285dec);
        XFillRectangle(d, w, gc, full ? 0 : 200, full ? 0 : 140,
                       full ? 800 : 64, full ? 520 : 64);
        XFlush(d);
        next.tv_nsec += 1000000000 / 60;
        if (next.tv_nsec >= 1000000000) {
            next.tv_nsec -= 1000000000;
            ++next.tv_sec;
        }
        clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &next, NULL);
    }
}
