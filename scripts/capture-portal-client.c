// Verify that the frontend returns an accessible PNG inside the sandbox.
#include <gio/gio.h>
#include <stdio.h>
#include <errno.h>

static int status = 1;
static void response(GDBusConnection *bus, const char *sender, const char *path,
                     const char *interface, const char *signal, GVariant *args, gpointer data) {
    guint32 code;
    g_autoptr(GVariant) results = NULL;
    const char *uri;
    g_variant_get(args, "(u@a{sv})", &code, &results);
    if (code == 0 && g_variant_lookup(results, "uri", "&s", &uri)) {
        g_autofree char *file = g_filename_from_uri(uri, NULL, NULL);
        // The nested test session lives in a temporary XDG_RUNTIME_DIR.
        // xdg-desktop-portal returns its doc mount there, while Flatpak
        // exposes the same grant under /run/user/<uid>/doc in the sandbox.
        const char *host = g_getenv("TEST_DOCUMENT_MOUNT");
        if (file && host && g_str_has_prefix(file, host)) {
            char *mapped = g_build_filename(g_get_user_runtime_dir(), "doc",
                                            file + strlen(host), NULL);
            g_free(file);
            file = mapped;
        }
        FILE *input = file ? fopen(file, "rb") : NULL;
        if (!input) g_printerr("Fixture portal URI %s: %s\n",uri,g_strerror(errno));
        if (input) {
            char bytes[8];
            if (fread(bytes, 1, 8, input) == 8 && !memcmp(bytes, "\211PNG\r\n\032\n", 8))
                status = 0;
            fclose(input);
        }
    }
    if (status) g_printerr("Screenshot response %u did not deliver a readable PNG\n", code);
    g_main_loop_quit(data);
}

int main(void) {
    g_autoptr(GError) error = NULL;
    g_autoptr(GMainLoop) loop = g_main_loop_new(NULL, FALSE);
    g_autoptr(GDBusConnection) bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, &error);
    if (!bus) return 1;
    const char *service = "org.freedesktop.portal.Desktop";
    g_dbus_connection_signal_subscribe(bus, service, "org.freedesktop.portal.Request",
        "Response", NULL, NULL, 0, response, loop, NULL);
    GVariantBuilder options;
    g_variant_builder_init(&options, G_VARIANT_TYPE_VARDICT);
    g_variant_builder_add(&options, "{sv}", "interactive", g_variant_new_boolean(TRUE));
    g_autoptr(GVariant) result = g_dbus_connection_call_sync(bus, service,
        "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Screenshot", "Screenshot",
        g_variant_new("(sa{sv})", "", &options), G_VARIANT_TYPE("(o)"), 0, 3000, NULL, &error);
    if (!result) {
        g_printerr("%s\n", error->message);
        return 1;
    }
    g_main_loop_run(loop);
    return status;
}
