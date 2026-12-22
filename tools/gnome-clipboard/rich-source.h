#pragma once
#include <meta/meta-selection-source.h>

/**
 * foss_clipboard_rich_source_new:
 * @text: UTF-8 plain text bytes
 * @html: sanitized UTF-8 HTML bytes
 *
 * Returns: (transfer full): a Mutter selection source offering both formats
 */
MetaSelectionSource *foss_clipboard_rich_source_new (GBytes *text, GBytes *html);
