/* A library preloaded into gnome-keyring-daemon 48 to 51 by the secret store's test: it makes
 * every program's first call meet the fault of
 * https://gitlab.gnome.org/GNOME/gnome-keyring/-/work_items/206, which by itself is rare, and
 * changes nothing else.
 *
 * For every message that comes in, the daemon's filter, service_message_filter(), runs on GDBus's
 * thread and queues the registration of the sender as a client: g_idle_add_full() with
 * G_PRIORITY_HIGH. GDBus then queues the handling of the message, a method call or a property's
 * read, on the same main context with G_PRIORITY_DEFAULT. The fault is the main loop taking the
 * handling first.
 *
 * Here the registration is held back on GDBus's thread. Once GDBus attaches a source of its own to
 * the main context for the same message, the registration is attached behind it, with the same
 * priority, so that it always runs after the handling. A message GDBus answers on its own thread,
 * as Introspect, or a signal, is followed by no such source: its registration is queued as the
 * daemon does it, when the next message comes.
 *
 * Built and used by run.sh. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <glib.h>
#include <unistd.h>

typedef struct {
	GSourceFunc function;
	gpointer data;
	GDestroyNotify notify;
} Registration;

static __thread Registration *held;

static guint (*next_idle_add_full) (gint, GSourceFunc, gpointer, GDestroyNotify);
static guint (*next_source_attach) (GSource *, GMainContext *);

__attribute__ ((constructor)) static void
find_next (void)
{
	next_idle_add_full = dlsym (RTLD_NEXT, "g_idle_add_full");
	next_source_attach = dlsym (RTLD_NEXT, "g_source_attach");
}

static int
on_main_thread (void)
{
	return gettid () == getpid ();
}

guint
g_idle_add_full (gint priority, GSourceFunc function, gpointer data, GDestroyNotify notify)
{
	if (priority != G_PRIORITY_HIGH || on_main_thread ())
		return next_idle_add_full (priority, function, data, notify);
	if (held) {
		next_idle_add_full (G_PRIORITY_HIGH, held->function, held->data, held->notify);
		g_free (held);
	}
	held = g_new0 (Registration, 1);
	held->function = function;
	held->data = data;
	held->notify = notify;
	/* The daemon does not use the number. */
	return 1;
}

guint
g_source_attach (GSource *source, GMainContext *context)
{
	guint id = next_source_attach (source, context);

	if (held && !on_main_thread () && (context == NULL || context == g_main_context_default ())) {
		GSource *late = g_idle_source_new ();

		g_source_set_priority (late, G_PRIORITY_DEFAULT);
		g_source_set_callback (late, held->function, held->data, held->notify);
		g_free (held);
		held = NULL;
		next_source_attach (late, context);
		g_source_unref (late);
	}
	return id;
}
