// This shim runs in the sandbox. Do not link X11, GIO or image decoders into
// unrelated processes. Delegate normal drawables to the client's own library.
#define _GNU_SOURCE
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/extensions/XShm.h>
#include <dlfcn.h>
#include <stdlib.h>
#include <stdint.h>

static int read_root(Display *d, XImage *img, int x, int y, unsigned long mask) {
    int w = DisplayWidth(d, DefaultScreen(d)), h = DisplayHeight(d, DefaultScreen(d));
    if (!img || !img->data || x < 0 || y < 0 || img->width <= 0 || img->height <= 0 ||
        img->width > w - x || img->height > h - y || img->format != ZPixmap ||
        img->bits_per_pixel != 32 || img->byte_order != LSBFirst ||
        img->bytes_per_line <= 0 || img->width > img->bytes_per_line / 4 ||
        img->red_mask != 0xff0000 || img->green_mask != 0xff00 || img->blue_mask != 0xff)
        return 0;
    const char *path = getenv("AURORA_CAPTURE_IO");
    if (!path || *path != '/') return 0;
    void *module = dlopen(path, RTLD_NOW | RTLD_LOCAL | RTLD_NODELETE);
    if (!module) return 0;
    int (*read_pixels)(XImage *, unsigned, unsigned, unsigned, unsigned, unsigned long)
        = dlsym(module, "aurora_read_root");
    int ok = read_pixels && read_pixels(img, x, y, w, h, mask);
    dlclose(module);
    return ok;
}

XImage *XGetImage(Display *d, Drawable win, int x, int y, unsigned w,
                  unsigned h, unsigned long mask, int format) {
    if (win != DefaultRootWindow(d) || format != ZPixmap) {
        typeof(&XGetImage) original = dlsym(RTLD_NEXT, "XGetImage");
        return original ? original(d, win, x, y, w, h, mask, format) : NULL;
    }
    // A rootless Xwayland server can terminate the caller on a root read.
    // Allocate locally, then copy only pixels from the authorized descriptor.
    if (!w || !h || (uint64_t)w * h > 67108864) return NULL;
    typeof(&XCreateImage) create = dlsym(RTLD_NEXT, "XCreateImage");
    if (!create) return NULL;
    int screen = DefaultScreen(d);
    XImage *image = create(d, DefaultVisual(d, screen), DefaultDepth(d, screen),
                           ZPixmap, 0, NULL, w, h, 32, 0);
    if (!image) return NULL;
    image->data = calloc(h, image->bytes_per_line);
    if (read_root(d, image, x, y, mask)) return image;
    XDestroyImage(image);
    return NULL;
}

Bool XShmGetImage(Display *d, Drawable win, XImage *image, int x, int y,
                  unsigned long mask) {
    if (win != DefaultRootWindow(d) || !image || image->format != ZPixmap) {
        typeof(&XShmGetImage) original = dlsym(RTLD_NEXT, "XShmGetImage");
        return original && original(d, win, image, x, y, mask);
    }
    // The caller owns both the image and the shared segment.
    return read_root(d, image, x, y, mask);
}
