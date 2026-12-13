#include "include/foss_rdp_texture/foss_rdp_texture_plugin.h"
#include "frame_slot.h"
#include <dlfcn.h>
#include <epoxy/gl.h>
#include <atomic>
#include "upload_policy.h"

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


// This mode uploads CPU RGBA, but retains GL storage between changed frames.
// A private GDK context, shared with the window's renderer contexts, is used
// ONLY for destruction. Never steal Flutter's active raster context on GTK.
static std::atomic<int> live_gl_names{0}, gl_cleanup_failures{0};
struct GlState {
  GLuint name = 0;
  GdkGLContext* cleanup = nullptr;
  UploadPolicy policy;
  std::atomic<uint64_t> allocations{0}, updates{0}, reused{0};
};
typedef struct { FlTextureGL parent; FrameSlot* slot; GlState* gl; } RdpGlTexture;
typedef struct { FlTextureGLClass parent; } RdpGlTextureClass;
G_DEFINE_TYPE(RdpGlTexture, rdp_gl_texture, fl_texture_gl_get_type())
static gboolean populate_gl(FlTextureGL* texture, uint32_t* target, uint32_t* name,
                            uint32_t* width, uint32_t* height, GError** error) {
  auto* self = reinterpret_cast<RdpGlTexture*>(texture);
  bool changed = false;
  auto* frame = self->slot->raster(&changed);
  if (!frame) {
    g_set_error_literal(error, g_quark_from_static_string("rdp-texture"), 1, "No native frame");
    return FALSE;
  }
  auto* state = self->gl;
  const auto action = state->policy.next(frame->width, frame->height, changed);
  if (action != UploadPolicy::Reuse) {
    GLint binding, alignment, row_length, skip_rows, skip_pixels, pbo;
    glGetIntegerv(GL_TEXTURE_BINDING_2D, &binding);
    glGetIntegerv(GL_UNPACK_ALIGNMENT, &alignment);
    glGetIntegerv(GL_UNPACK_ROW_LENGTH, &row_length);
    glGetIntegerv(GL_UNPACK_SKIP_ROWS, &skip_rows);
    glGetIntegerv(GL_UNPACK_SKIP_PIXELS, &skip_pixels);
    glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &pbo);
    if (!state->name) { glGenTextures(1, &state->name); if (state->name) live_gl_names++; }
    glBindTexture(GL_TEXTURE_2D, state->name);
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
    glPixelStorei(GL_UNPACK_ALIGNMENT, 4);
    glPixelStorei(GL_UNPACK_ROW_LENGTH, 0);
    glPixelStorei(GL_UNPACK_SKIP_ROWS, 0);
    glPixelStorei(GL_UNPACK_SKIP_PIXELS, 0);
    if (action == UploadPolicy::Allocate) {
      glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
      glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
      glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
      glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
      glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, frame->width, frame->height, 0,
                   GL_RGBA, GL_UNSIGNED_BYTE, frame->data);
    } else {
      glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, frame->width, frame->height,
                      GL_RGBA, GL_UNSIGNED_BYTE, frame->data);
    }
    const GLenum upload_error = glGetError();
    glBindTexture(GL_TEXTURE_2D, binding);
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, pbo);
    glPixelStorei(GL_UNPACK_ALIGNMENT, alignment);
    glPixelStorei(GL_UNPACK_ROW_LENGTH, row_length);
    glPixelStorei(GL_UNPACK_SKIP_ROWS, skip_rows);
    glPixelStorei(GL_UNPACK_SKIP_PIXELS, skip_pixels);
    if (upload_error != GL_NO_ERROR || !state->name) {
      state->policy.failed();
      g_set_error(error, g_quark_from_static_string("rdp-texture"), 2,
                  "Native GL upload failed: %u", upload_error);
      return FALSE;
    }
    state->policy.succeeded(frame->width, frame->height);
    if (action == UploadPolicy::Allocate) state->allocations++; else state->updates++;
  } else { state->reused++; }
  *target = GL_TEXTURE_2D; *name = state->name;
  *width = frame->width; *height = frame->height;
  return TRUE;
}
static void gl_texture_finalize(GObject* object) {
  auto* self = reinterpret_cast<RdpGlTexture*>(object);
  if (self->gl) {
    if (self->gl->name) {
      GdkGLContext* previous = gdk_gl_context_get_current();
      if (previous) g_object_ref(previous);
      gdk_gl_context_make_current(self->gl->cleanup);
      // GDK window contexts share GL objects. Verify that property rather
      // than deleting an unrelated name if a backend violates it.
      if (glIsTexture(self->gl->name)) {
        glDeleteTextures(1, &self->gl->name);
        if (glGetError() == GL_NO_ERROR) live_gl_names--; else gl_cleanup_failures++;
      } else { gl_cleanup_failures++; }
      if (previous) { gdk_gl_context_make_current(previous); g_object_unref(previous); }
      else { gdk_gl_context_clear_current(); }
    }
    g_clear_object(&self->gl->cleanup);
    delete self->gl;
  }
  delete self->slot;
  G_OBJECT_CLASS(rdp_gl_texture_parent_class)->finalize(object);
}
static void rdp_gl_texture_class_init(RdpGlTextureClass* klass) {
  FL_TEXTURE_GL_CLASS(klass)->populate = populate_gl;
  G_OBJECT_CLASS(klass)->finalize = gl_texture_finalize;
}
static void rdp_gl_texture_init(RdpGlTexture* self) { self->slot = nullptr; self->gl = nullptr; }
static FrameSlot* slot_for(gpointer texture) {
  return G_TYPE_CHECK_INSTANCE_TYPE(texture, rdp_gl_texture_get_type())
    ? reinterpret_cast<RdpGlTexture*>(texture)->slot : reinterpret_cast<RdpTexture*>(texture)->slot;
}

struct Manager { GWeakRef view; FlTextureRegistrar* registrar; GHashTable* textures; void* library; void (*release)(NativeFrame*); };
static void destroy_manager(gpointer data) {
  auto* m = static_cast<Manager*>(data);
  GHashTableIter iter; gpointer key, value;
  g_hash_table_iter_init(&iter, m->textures);
  while (g_hash_table_iter_next(&iter, &key, &value))
    fl_texture_registrar_unregister_texture(m->registrar, FL_TEXTURE(value));
  g_hash_table_unref(m->textures);
  g_object_unref(m->registrar);
  g_weak_ref_clear(&m->view);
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
      gpointer texture = nullptr;
      FlValue* mode = args && fl_value_get_type(args) == FL_VALUE_TYPE_MAP ? fl_value_lookup_string(args, "reuse_storage") : nullptr;
      const bool gl_mode = mode && fl_value_get_type(mode) == FL_VALUE_TYPE_BOOL && fl_value_get_bool(mode);
      if (gl_mode) {
        g_autoptr(FlView) view = FL_VIEW(g_weak_ref_get(&m->view));
        GdkWindow* window = view ? gtk_widget_get_window(GTK_WIDGET(view)) : nullptr;
        g_autoptr(GError) error = nullptr;
        GdkGLContext* cleanup = window ? gdk_window_create_gl_context(window, &error) : nullptr;
        if (!cleanup || !gdk_gl_context_realize(cleanup, &error)) {
          if (cleanup) g_object_unref(cleanup);
          g_autoptr(FlMethodResponse) failure = FL_METHOD_RESPONSE(fl_method_error_response_new(
            "unavailable", error ? error->message : "No realized GL window", nullptr));
          fl_method_call_respond(call, failure, nullptr); return;
        }
        auto* gl = reinterpret_cast<RdpGlTexture*>(g_object_new(rdp_gl_texture_get_type(), nullptr));
        gl->slot = new FrameSlot(m->release); gl->gl = new GlState(); gl->gl->cleanup = cleanup;
        texture = gl;
      } else {
        auto* pixels = reinterpret_cast<RdpTexture*>(g_object_new(rdp_texture_get_type(), nullptr));
        pixels->slot = new FrameSlot(m->release); texture = pixels;
      }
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
  } else if (g_str_equal(method, "resources")) {
    g_autoptr(FlValue) value = fl_value_new_map();
    fl_value_set_string_take(value, "live_gl_names", fl_value_new_int(live_gl_names.load()));
    fl_value_set_string_take(value, "cleanup_failures", fl_value_new_int(gl_cleanup_failures.load()));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(value));
  } else if (g_str_equal(method, "active")) {
    g_autoptr(FlValue) value = fl_value_new_int(g_hash_table_size(m->textures));
    response = FL_METHOD_RESPONSE(fl_method_success_response_new(value));
  } else {
    int64_t id = integer(args, "id");
    gpointer texture = g_hash_table_lookup(m->textures, &id);
    if (!texture) {
      response = FL_METHOD_RESPONSE(fl_method_error_response_new("closed", "Unknown texture", nullptr));
    } else if (g_str_equal(method, "present")) {
      auto* frame = reinterpret_cast<NativeFrame*>(static_cast<intptr_t>(integer(args, "frame")));
      if (slot_for(texture)->submit(frame)) {
        // Ownership has transferred even if the engine is shutting down. The
        // caller must never free this frame again after a successful response.
        fl_texture_registrar_mark_texture_frame_available(m->registrar, FL_TEXTURE(texture));
        response = FL_METHOD_RESPONSE(fl_method_success_response_new(nullptr));
      } else {
        response = FL_METHOD_RESPONSE(fl_method_error_response_new("layout", "Invalid tightly packed RGBA frame", nullptr));
      }
    } else if (g_str_equal(method, "stats")) {
      uint64_t submitted, superseded, rasterized;
      slot_for(texture)->counts(&submitted, &superseded, &rasterized);
      g_autoptr(FlValue) value = fl_value_new_map();
      const bool gl_mode = G_TYPE_CHECK_INSTANCE_TYPE(texture, rdp_gl_texture_get_type());
      fl_value_set_string_take(value, "backend", fl_value_new_string(gl_mode ? "linux_gl_reuse" : "linux_pixel_buffer"));
      if (gl_mode) {
        auto* state = reinterpret_cast<RdpGlTexture*>(texture)->gl;
        fl_value_set_string_take(value, "storage_allocations", fl_value_new_int(state->allocations.load()));
        fl_value_set_string_take(value, "subimage_uploads", fl_value_new_int(state->updates.load()));
        fl_value_set_string_take(value, "cached_raster_calls", fl_value_new_int(state->reused.load()));
      }
      fl_value_set_string_take(value, "submitted", fl_value_new_int(submitted));
      fl_value_set_string_take(value, "superseded", fl_value_new_int(superseded));
      fl_value_set_string_take(value, "raster_acquisitions", fl_value_new_int(rasterized));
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
  auto* m = new Manager{};
  g_weak_ref_init(&m->view, G_OBJECT(fl_plugin_registrar_get_view(registrar)));
  m->registrar = FL_TEXTURE_REGISTRAR(g_object_ref(fl_plugin_registrar_get_texture_registrar(registrar)));
  m->textures = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, g_object_unref);
  m->library = dlopen("libfoss_rdp_ffi.so", RTLD_NOW | RTLD_LOCAL);
  if (m->library) m->release = reinterpret_cast<void (*)(NativeFrame*)>(dlsym(m->library, "frdp_frame_free"));
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  g_autoptr(FlMethodChannel) channel = fl_method_channel_new(
      fl_plugin_registrar_get_messenger(registrar), "foss_rdp/native_texture", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call, m, destroy_manager);
}
