#include "rich-source.h"
#include <gio/gio.h>

#define TEXT_MIME "text/plain;charset=utf-8"
#define HTML_MIME "text/html"

typedef struct {
    MetaSelectionSource parent;
    GBytes *text;
    GBytes *html;
} FossClipboardRichSource;

typedef struct {
    MetaSelectionSourceClass parent;
} FossClipboardRichSourceClass;

G_DEFINE_TYPE (FossClipboardRichSource, foss_clipboard_rich_source, META_TYPE_SELECTION_SOURCE)

static GList *
rich_mimetypes (MetaSelectionSource *source)
{
    (void) source;
    return g_list_prepend (g_list_prepend (NULL, g_strdup (HTML_MIME)), g_strdup (TEXT_MIME));
}

static void
rich_read_async (MetaSelectionSource *source, const char *mime,
                 GCancellable *cancel, GAsyncReadyCallback callback, gpointer user_data)
{
    FossClipboardRichSource *self = (FossClipboardRichSource *) source;
    g_autoptr (GTask) task = g_task_new (source, cancel, callback, user_data);
    GBytes *bytes = NULL;
    if (g_str_equal (mime, TEXT_MIME))
        bytes = self->text;
    else if (g_str_equal (mime, HTML_MIME))
        bytes = self->html;
    if (bytes)
        g_task_return_pointer (task, g_memory_input_stream_new_from_bytes (bytes), g_object_unref);
    else
        g_task_return_new_error (task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED,
                                 "Clipboard MIME type not offered");
}

static GInputStream *
rich_read_finish (MetaSelectionSource *source, GAsyncResult *result, GError **error)
{
    g_return_val_if_fail (g_task_is_valid (result, source), NULL);
    return g_task_propagate_pointer (G_TASK (result), error);
}

static void
rich_finalize (GObject *object)
{
    FossClipboardRichSource *self = (FossClipboardRichSource *) object;
    g_clear_pointer (&self->text, g_bytes_unref);
    g_clear_pointer (&self->html, g_bytes_unref);
    G_OBJECT_CLASS (foss_clipboard_rich_source_parent_class)->finalize (object);
}

static void
foss_clipboard_rich_source_class_init (FossClipboardRichSourceClass *class)
{
    MetaSelectionSourceClass *source_class = META_SELECTION_SOURCE_CLASS (class);
    G_OBJECT_CLASS (class)->finalize = rich_finalize;
    source_class->get_mimetypes = rich_mimetypes;
    source_class->read_async = rich_read_async;
    source_class->read_finish = rich_read_finish;
}

static void
foss_clipboard_rich_source_init (FossClipboardRichSource *self)
{
    (void) self;
}

MetaSelectionSource *
foss_clipboard_rich_source_new (GBytes *text, GBytes *html)
{
    g_return_val_if_fail (text && html, NULL);
    g_return_val_if_fail (g_bytes_get_size (text) <= 65536 && g_bytes_get_size (html) <= 65536, NULL);
    FossClipboardRichSource *source = g_object_new (foss_clipboard_rich_source_get_type (), NULL);
    source->text = g_bytes_ref (text);
    source->html = g_bytes_ref (html);
    return META_SELECTION_SOURCE (source);
}
