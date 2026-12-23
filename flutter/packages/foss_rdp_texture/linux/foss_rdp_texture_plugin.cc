#include "include/foss_rdp_texture/foss_rdp_texture_plugin.h"
#include "frame_slot.h"
#include "wayland_clipboard.h"
#include <dlfcn.h>

// No session pointer crosses into this plugin. Dart transfers only independent
// owned FrdpFrame allocations after polling the shared session normally.
typedef struct { FlPixelBufferTexture parent; FrameSlot* slot; } RdpTexture;
typedef struct { FlPixelBufferTextureClass parent; } RdpTextureClass;
G_DEFINE_TYPE(RdpTexture, rdp_texture, fl_pixel_buffer_texture_get_type())
static gboolean copy_pixels(FlPixelBufferTexture* texture, const uint8_t** buffer,
                            uint32_t* width, uint32_t* height, GError**) {
  auto* frame = reinterpret_cast<RdpTexture*>(texture)->slot->raster();
  if (!frame) return FALSE;
  *buffer = frame->data; *width = frame->width; *height = frame->height;
  return TRUE;
}
static void texture_finalize(GObject* object) {
  delete reinterpret_cast<RdpTexture*>(object)->slot;
  G_OBJECT_CLASS(rdp_texture_parent_class)->finalize(object);
}
static void rdp_texture_class_init(RdpTextureClass* klass) {
  FL_PIXEL_BUFFER_TEXTURE_CLASS(klass)->copy_pixels = copy_pixels;
  G_OBJECT_CLASS(klass)->finalize = texture_finalize;
}
static void rdp_texture_init(RdpTexture* self) { self->slot = nullptr; }

struct Manager { FlTextureRegistrar* registrar; GHashTable* textures; void* library; void (*release)(NativeFrame*); };
static void destroy_manager(gpointer data) {
  auto* m = static_cast<Manager*>(data);
  GHashTableIter iter; gpointer key, value;
  g_hash_table_iter_init(&iter, m->textures);
  while (g_hash_table_iter_next(&iter, &key, &value))
    fl_texture_registrar_unregister_texture(m->registrar, FL_TEXTURE(value));
  g_hash_table_unref(m->textures);
  g_object_unref(m->registrar);
  // Keep the Rust image mapped: outstanding raster-owned texture references
  // can outlive channel teardown and still need frdp_frame_free at finalization.
  delete m;
}
static int64_t integer(FlValue* args, const char* key) {
  FlValue* v = args && fl_value_get_type(args) == FL_VALUE_TYPE_MAP ? fl_value_lookup_string(args, key) : nullptr;
  return v && fl_value_get_type(v) == FL_VALUE_TYPE_INT ? fl_value_get_int(v) : 0;
}
static void method_call(FlMethodChannel*, FlMethodCall* call, gpointer data) {
  auto* m = static_cast<Manager*>(data);
  const char* method = fl_method_call_get_name(call);
  FlValue* args = fl_method_call_get_args(call);
  g_autoptr(FlMethodResponse) response = nullptr;
  if (g_str_equal(method, "create")) {
    if (!m->release) {
      response = FL_METHOD_RESPONSE(fl_method_error_response_new("unavailable", "Rust frame-free API unavailable", nullptr));
    } else {
      auto* texture = reinterpret_cast<RdpTexture*>(g_object_new(rdp_texture_get_type(), nullptr));
      texture->slot = new FrameSlot(m->release);
      if (fl_texture_registrar_register_texture(m->registrar, FL_TEXTURE(texture))) {
        const int64_t id = fl_texture_get_id(FL_TEXTURE(texture));
        auto* key = g_new(int64_t, 1); *key = id;
        g_hash_table_insert(m->textures, key, texture);
        g_autoptr(FlValue) value = fl_value_new_int(id);
        response = FL_METHOD_RESPONSE(fl_method_success_response_new(value));
      } else {
        g_object_unref(texture);
        response = FL_METHOD_RESPONSE(fl_method_error_response_new("unavailable", "Texture registration rejected", nullptr));
      }
    }
  } else if (g_str_equal(method, "active")) {
    g_autoptr(FlValue) value = fl_value_new_int(g_hash_table_size(m->textures));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(value));
  } else {
    int64_t id = integer(args, "id");
    auto* texture = static_cast<RdpTexture*>(g_hash_table_lookup(m->textures, &id));
    if (!texture) {
      response = FL_METHOD_RESPONSE(fl_method_error_response_new("closed", "Unknown texture", nullptr));
    } else if (g_str_equal(method, "present")) {
      auto* frame = reinterpret_cast<NativeFrame*>(static_cast<intptr_t>(integer(args, "frame")));
      if (texture->slot->submit(frame)) {
        // Ownership has transferred even if the engine is shutting down. The
        // caller must never free this frame again after a successful response.
        fl_texture_registrar_mark_texture_frame_available(m->registrar, FL_TEXTURE(texture));
        response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
      } else {
        response = FL_METHOD_RESPONSE(fl_method_error_response_new("layout", "Invalid tightly packed RGBA frame", nullptr));
      }
    } else if (g_str_equal(method, "stats")) {
      const auto stats = texture->slot->counts();
      g_autoptr(FlValue) value = fl_value_new_map();
      fl_value_set_string_take(value, "submitted", fl_value_new_int(stats.submitted));
      fl_value_set_string_take(value, "superseded", fl_value_new_int(stats.superseded));
      fl_value_set_string_take(value, "raster_acquisitions", fl_value_new_int(stats.rasterized));
      fl_value_set_string_take(value, "raster_repeats", fl_value_new_int(stats.raster_repeats));
      fl_value_set_string_take(value, "raster_empty", fl_value_new_int(stats.raster_empty));
      fl_value_set_string_take(value, "pending", fl_value_new_int(stats.pending));
      fl_value_set_string_take(value, "submit_to_raster_mean_us", stats.rasterized
          ? fl_value_new_float(static_cast<double>(stats.wait_sum_us) / stats.rasterized)
          : fl_value_new_null());
      fl_value_set_string_take(value, "submit_to_raster_max_us", stats.rasterized
          ? fl_value_new_int(stats.wait_max_us) : fl_value_new_null());
      response = FL_METHOD_RESPONSE(fl_method_success_response_new(value));
    } else if (g_str_equal(method, "dispose")) {
      fl_texture_registrar_unregister_texture(m->registrar, FL_TEXTURE(texture));
      g_hash_table_remove(m->textures, &id);
      response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
    } else {
      response = FL_METHOD_RESPONSE(fl_method_not_implemented_response_new());
    }
  }
  fl_method_call_respond(call, response, nullptr);
}
void foss_rdp_texture_plugin_register_with_registrar(FlPluginRegistrar* registrar) {
  register_wayland_clipboard(registrar);
  auto* m = new Manager{};
  m->registrar = FL_TEXTURE_REGISTRAR(g_object_ref(fl_plugin_registrar_get_texture_registrar(registrar)));
  m->textures = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, g_object_unref);
  m->library = dlopen("libfoss_rdp_ffi.so", RTLD_NOW | RTLD_LOCAL);
  if (m->library) m->release = reinterpret_cast<void (*)(NativeFrame*)>(dlsym(m->library, "frdp_frame_free"));
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  g_autoptr(FlMethodChannel) channel = fl_method_channel_new(
      fl_plugin_registrar_get_messenger(registrar), "foss_rdp/native_texture", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call, m, destroy_manager);
}
