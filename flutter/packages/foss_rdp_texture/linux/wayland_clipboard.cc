#include "wayland_clipboard.h"

#include <gdk/gdkwayland.h>
#include <gtk/gtk.h>

#include <cstdint>
#include <cstring>
#include <memory>
#include <utility>
#include <vector>

namespace {
constexpr size_t kTextLimit = 64 * 1024;
constexpr size_t kPngLimit = 4 * 1024 * 1024;
constexpr char kHtml[] = "text/html";
constexpr char kPng[] = "image/png";

bool gnome_wayland(GtkWidget* view) {
  if (!view || !GDK_IS_WAYLAND_DISPLAY(gtk_widget_get_display(view))) return false;
  const char* desktop = g_getenv("XDG_CURRENT_DESKTOP");
  if (!desktop) return false;
  g_auto(GStrv) names = g_strsplit(desktop, ":", -1);
  for (size_t i = 0; names[i]; ++i)
    if (g_ascii_strcasecmp(names[i], "GNOME") == 0) return true;
  return false;
}

bool focused(GtkWidget* view) {
  if (!gnome_wayland(view) || !gtk_widget_get_realized(view)) return false;
  GtkWidget* window = gtk_widget_get_toplevel(view);
  return GTK_IS_WINDOW(window) && gtk_window_is_active(GTK_WINDOW(window));
}

void respond(FlMethodCall* call, FlValue* value = nullptr) {
  g_autoptr(FlMethodResponse) response =
      FL_METHOD_RESPONSE(fl_method_success_response_new(value));
  fl_method_call_respond(call, response, nullptr);
}

void respond_bool(FlMethodCall* call, bool value) {
  g_autoptr(FlValue) result = fl_value_new_bool(value);
  respond(call, result);
}

struct Offer {
  std::vector<uint8_t> text, html, png;
};

enum Target : guint { kPlainTarget, kHtmlTarget, kPngTarget };

void provide(GtkClipboard*, GtkSelectionData* selection, guint info, gpointer data) {
  const auto& offer = *static_cast<Offer*>(data);
  if (info == kPlainTarget) {
    const char* plain = offer.text.empty() ? "" : reinterpret_cast<const char*>(offer.text.data());
    gtk_selection_data_set_text(selection, plain, static_cast<gint>(offer.text.size()));
  } else {
    const auto& bytes = info == kHtmlTarget ? offer.html : offer.png;
    gtk_selection_data_set(selection, gtk_selection_data_get_target(selection), 8,
                           bytes.data(), static_cast<gint>(bytes.size()));
  }
}

void clear(GtkClipboard*, gpointer data) { delete static_cast<Offer*>(data); }

bool valid_utf8(const uint8_t* data, size_t size) {
  return size == 0 || g_utf8_validate(reinterpret_cast<const char*>(data), size, nullptr);
}

bool publish(GtkClipboard* clipboard, FlValue* value) {
  if (!value || fl_value_get_type(value) != FL_VALUE_TYPE_UINT8_LIST) return false;
  const size_t size = fl_value_get_length(value);
  if (size == 0) return false;
  const uint8_t* bytes = fl_value_get_uint8_list(value);
  auto offer = std::make_unique<Offer>();
  g_autoptr(GtkTargetList) targets = gtk_target_list_new(nullptr, 0);
  if (bytes[0] == 1 && size >= 5) {
    const size_t plain = (uint32_t(bytes[1]) << 24) | (uint32_t(bytes[2]) << 16) |
                         (uint32_t(bytes[3]) << 8) | bytes[4];
    if (plain > kTextLimit || plain > size - 5 || size - 5 - plain > kTextLimit ||
        !valid_utf8(bytes + 5, plain) || !valid_utf8(bytes + 5 + plain, size - 5 - plain))
      return false;
    offer->text.assign(bytes + 5, bytes + 5 + plain);
    offer->html.assign(bytes + 5 + plain, bytes + size);
    gtk_target_list_add_text_targets(targets, kPlainTarget);
    if (!offer->html.empty())
      gtk_target_list_add(targets, gdk_atom_intern_static_string(kHtml), 0, kHtmlTarget);
  } else if (bytes[0] == 2 && size > 1 && size - 1 <= kPngLimit) {
    offer->png.assign(bytes + 1, bytes + size);
    gtk_target_list_add(targets, gdk_atom_intern_static_string(kPng), 0, kPngTarget);
  } else {
    return false;
  }
  gint count = 0;
  GtkTargetEntry* entries = gtk_target_table_new_from_list(targets, &count);
  Offer* owner = offer.release();
  const bool ok = gtk_clipboard_set_with_data(clipboard, entries, count, provide, clear, owner);
  gtk_target_table_free(entries, count);
  if (!ok) delete owner;
  return ok;
}

struct Read {
  FlMethodCall* call;
  GtkWidget* view;
  GdkAtom html;
  std::vector<uint8_t> bytes;
  ~Read() { g_object_unref(call); g_object_unref(view); }
};

void finish(std::unique_ptr<Read> request) {
  if (!focused(request->view) || request->bytes.empty()) {
    respond(request->call);
    return;
  }
  g_autoptr(FlValue) result = fl_value_new_uint8_list(request->bytes.data(), request->bytes.size());
  respond(request->call, result);
}

void got_html(GtkClipboard*, GtkSelectionData* selection, gpointer data) {
  std::unique_ptr<Read> request(static_cast<Read*>(data));
  const gint len = gtk_selection_data_get_length(selection);
  const uint8_t* bytes = gtk_selection_data_get_data(selection);
  if (len > 0 && static_cast<size_t>(len) <= kTextLimit && valid_utf8(bytes, len))
    request->bytes.insert(request->bytes.end(), bytes, bytes + len);
  finish(std::move(request));
}

void got_text(GtkClipboard* clipboard, const gchar* text, gpointer data) {
  std::unique_ptr<Read> request(static_cast<Read*>(data));
  if (!text || !focused(request->view)) return finish(std::move(request));
  const size_t len = strnlen(text, kTextLimit + 1);
  if (len > kTextLimit || !g_utf8_validate(text, len, nullptr)) return finish(std::move(request));
  request->bytes = {1, 0, static_cast<uint8_t>(len >> 16),
                    static_cast<uint8_t>(len >> 8), static_cast<uint8_t>(len)};
  request->bytes.insert(request->bytes.end(), text, text + len);
  if (request->html != GDK_NONE) {
    const GdkAtom html = request->html;
    gtk_clipboard_request_contents(clipboard, html, got_html, request.release());
  } else {
    finish(std::move(request));
  }
}

void got_png(GtkClipboard*, GtkSelectionData* selection, gpointer data) {
  std::unique_ptr<Read> request(static_cast<Read*>(data));
  const gint len = gtk_selection_data_get_length(selection);
  if (len > 0 && static_cast<size_t>(len) <= kPngLimit) {
    const uint8_t* bytes = gtk_selection_data_get_data(selection);
    request->bytes.push_back(2);
    request->bytes.insert(request->bytes.end(), bytes, bytes + len);
  }
  finish(std::move(request));
}

void got_targets(GtkClipboard* clipboard, GdkAtom* atoms, gint count, gpointer data) {
  std::unique_ptr<Read> request(static_cast<Read*>(data));
  if (!focused(request->view) || !atoms || count <= 0) return finish(std::move(request));
  const GdkAtom html = gdk_atom_intern_static_string(kHtml);
  const GdkAtom png = gdk_atom_intern_static_string(kPng);
  for (gint i = 0; i < count; ++i) {
    if (atoms[i] == png) {
      gtk_clipboard_request_contents(clipboard, png, got_png, request.release());
      return;
    }
    if (atoms[i] == html) request->html = html;
  }
  if (!gtk_targets_include_text(atoms, count)) return finish(std::move(request));
  gtk_clipboard_request_text(clipboard, got_text, request.release());
}

void method(FlMethodChannel*, FlMethodCall* call, gpointer data) {
  auto* weak = static_cast<GWeakRef*>(data);
  g_autoptr(GObject) object = G_OBJECT(g_weak_ref_get(weak));
  auto* view = object ? GTK_WIDGET(object) : nullptr;
  const char* name = fl_method_call_get_name(call);
  if (g_str_equal(name, "available")) return respond_bool(call, gnome_wayland(view));
  if (g_str_equal(name, "focused")) return respond_bool(call, focused(view));
  if (g_str_equal(name, "write")) {
    return respond_bool(call, focused(view) && publish(
        gtk_clipboard_get_for_display(gtk_widget_get_display(view), GDK_SELECTION_CLIPBOARD),
        fl_method_call_get_args(call)));
  }
  if (g_str_equal(name, "read")) {
    if (!focused(view)) return respond(call);
    auto* request = new Read{FL_METHOD_CALL(g_object_ref(call)), GTK_WIDGET(g_object_ref(view)),
                             GDK_NONE, {}};
    gtk_clipboard_request_targets(
        gtk_clipboard_get_for_display(gtk_widget_get_display(view), GDK_SELECTION_CLIPBOARD),
        got_targets, request);
    return;
  }
  g_autoptr(FlMethodResponse) response =
      FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
  fl_method_call_respond(call, response, nullptr);
}
}  // namespace

void register_wayland_clipboard(FlPluginRegistrar* registrar) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  g_autoptr(FlMethodChannel) channel = fl_method_channel_new(
      fl_plugin_registrar_get_messenger(registrar), "foss_rdp/clipboard", FL_METHOD_CODEC(codec));
  auto* view = new GWeakRef{};
  g_weak_ref_init(view, G_OBJECT(fl_plugin_registrar_get_view(registrar)));
  fl_method_channel_set_method_call_handler(channel, method, view, [](gpointer data) {
    auto* weak = static_cast<GWeakRef*>(data);
    g_weak_ref_clear(weak);
    delete weak;
  });
}
