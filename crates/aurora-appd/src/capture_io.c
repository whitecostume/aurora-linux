// Loaded only when an application needs pixels, never on ordinary X11 reads.
#include <X11/Xlib.h>
#include <fcntl.h>
#include <gio/gio.h>
#include <png.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static int capture_fd(const char *method) {
    const char *address = getenv("AURORA_CAPTURE_BUS");
    if (!address) address = getenv("DBUS_SESSION_BUS_ADDRESS");
    if (!address) return -1;
    g_autoptr(GDBusConnection) bus = g_dbus_connection_new_for_address_sync(address,
            G_DBUS_CONNECTION_FLAGS_AUTHENTICATION_CLIENT |
            G_DBUS_CONNECTION_FLAGS_MESSAGE_BUS_CONNECTION, NULL, NULL, NULL);
    if (!bus) return -1;
    g_autoptr(GUnixFDList) fds = NULL;
    g_autoptr(GVariant) reply = g_dbus_connection_call_with_unix_fd_list_sync(
        bus, "org.freedesktop.impl.portal.desktop.aurora",
        "/org/freedesktop/portal/desktop", "org.aurora.AppImageScreenshot",
        method, NULL, G_VARIANT_TYPE("(h)"), G_DBUS_CALL_FLAGS_NONE,
        70000, NULL, &fds, NULL, NULL);
    if (!reply || !fds) return -1;
    int handle;
    g_variant_get(reply, "(h)", &handle);
    return g_unix_fd_list_get(fds, handle, NULL);
}

#ifdef CAPTURE_CLI
// Mirror the sandbox-local AppImage grim subset. Only the process inside the
// sandbox handles the destination file. No path reaches the desktop portal.
int main(int argc, char **argv) {
    const char *path = argc == 2 ? argv[1] :
        argc == 4 && !strcmp(argv[1], "-t") && !strcmp(argv[2], "png") ? argv[3] : NULL;
    if (!path || !*path || (path[0] == '-' && path[1])) return 2;
    int src = capture_fd("Capture");
    if (src < 0) return 1;
    int out = !strcmp(path, "-") ? STDOUT_FILENO :
        open(path, O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW | O_NONBLOCK, 0600);
    if (out < 0) return 1;
    char buf[16384];
    ssize_t n;
    while ((n = read(src, buf, sizeof(buf))) > 0) {
        for (ssize_t off = 0; off < n;) {
            ssize_t count = write(out, buf + off, n - off);
            if (count <= 0) return 1;
            off += count;
        }
    }
    return n < 0 || close(out) != 0;
}
#else
static int paint(XImage *dst, FILE *stream, unsigned x0, unsigned y0,
                 unsigned screen_w, unsigned screen_h, unsigned long mask) {
    png_image src = {.version = PNG_IMAGE_VERSION};
    if (!png_image_begin_read_from_stdio(&src, stream)) return 0;
    src.format = PNG_FORMAT_BGRA;
    unsigned w = src.width, h = src.height;
    // The private Xvfb screen is normally 1280x1024, independent of the
    // Wayland output. Preserve the XImage dimensions expected by the caller.
    size_t pixels = (size_t)w * h;
    g_autofree guint32 *data = pixels && pixels <= 67108864
        ? g_try_malloc_n(pixels, sizeof(*data)) : NULL;
    int ok = data && png_image_finish_read(&src, NULL, data, 0, NULL);
    png_image_free(&src);
    if (!ok) return 0;
    for (int y = 0; y < dst->height; ++y) {
        guint32 *row = (guint32 *)(dst->data + (size_t)y * dst->bytes_per_line);
        const guint32 *line = data + (size_t)(y0 + y) * h / screen_h * w;
        for (int x = 0; x < dst->width; ++x)
            row[x] = line[(size_t)(x0 + x) * w / screen_w] & mask & 0x00ffffff;
    }
    return 1;
}


int aurora_read_root(XImage *dst, unsigned x, unsigned y, unsigned w, unsigned h,
                     unsigned long mask) {
    // Only a full desktop read may precede an interactive selection surface.
    int full = !x && !y && w == (unsigned)dst->width && h == (unsigned)dst->height;
    int fd = capture_fd(full ? "CaptureSelection" : "Capture");
    if (fd < 0) return 0;
    FILE *stream = fdopen(fd, "rb");
    if (!stream) { close(fd); return 0; }
    int ok = paint(dst, stream, x, y, w, h, mask);
    fclose(stream);
    return ok;
}
#endif
