// Test-only compositor control: native foreign-toplevel fullscreen requests.
// Protocol: https://github.com/swaywm/wlr-protocols (XML copyright retained).
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wayland-client.h>
#include "toplevel-client.h"
struct window { struct zwlr_foreign_toplevel_handle_v1* handle; char* app; int closed; struct window* next; };
static struct window* windows;
static struct zwlr_foreign_toplevel_manager_v1* manager;
static void output(void* d, struct zwlr_foreign_toplevel_handle_v1* h, struct wl_output* o) { (void)d;(void)h;(void)o; }
static void title(void* d, struct zwlr_foreign_toplevel_handle_v1* h, const char* s) { (void)d;(void)h;(void)s; }
static void app(void* d, struct zwlr_foreign_toplevel_handle_v1* h, const char* s) { (void)h;struct window* w=d;free(w->app);w->app=strdup(s); }
static void state(void* d, struct zwlr_foreign_toplevel_handle_v1* h, struct wl_array* s) { (void)d;(void)h;(void)s; }
static void done(void* d, struct zwlr_foreign_toplevel_handle_v1* h) { (void)d;(void)h; }
static void closed(void* d, struct zwlr_foreign_toplevel_handle_v1* h) { (void)h;((struct window*)d)->closed=1; }
static void parent(void* d, struct zwlr_foreign_toplevel_handle_v1* h, struct zwlr_foreign_toplevel_handle_v1* p) { (void)d;(void)h;(void)p; }
static const struct zwlr_foreign_toplevel_handle_v1_listener handle_listener={
  .title=title,.app_id=app,.output_enter=output,.output_leave=output,
  .state=state,.done=done,.closed=closed,.parent=parent
};
static void toplevel(void* d, struct zwlr_foreign_toplevel_manager_v1* m, struct zwlr_foreign_toplevel_handle_v1* h) {
  (void)d;(void)m;struct window* w=calloc(1,sizeof(*w));
  if(!w) exit(3);
  w->handle=h;w->next=windows;windows=w;
  zwlr_foreign_toplevel_handle_v1_add_listener(h,&handle_listener,w);
}
static void finished(void* d, struct zwlr_foreign_toplevel_manager_v1* m) { (void)d;(void)m; }
static const struct zwlr_foreign_toplevel_manager_v1_listener manager_listener={toplevel,finished};
static void global(void* d,struct wl_registry* r,uint32_t name,const char* iface,uint32_t version) {
  (void)d;
  if(!strcmp(iface,"zwlr_foreign_toplevel_manager_v1") && version>=2) {
    manager=wl_registry_bind(r,name,&zwlr_foreign_toplevel_manager_v1_interface,version<3?version:3);
    zwlr_foreign_toplevel_manager_v1_add_listener(manager,&manager_listener,NULL);
  }
}
static void removed(void* d,struct wl_registry* r,uint32_t name) { (void)d;(void)r;(void)name; }
int main(int argc,char** argv) {
  if(argc!=3 || (strcmp(argv[1],"fullscreen") && strcmp(argv[1],"unfullscreen"))) return 2;
  struct wl_display* display=wl_display_connect(NULL);
  if(!display) return 3;
  struct wl_registry* registry=wl_display_get_registry(display);
  const struct wl_registry_listener listener={global,removed};
  wl_registry_add_listener(registry,&listener,NULL);
  for(int i=0;i<4;i++) if(wl_display_roundtrip(display)<0) return 4;
  if(!manager) return 5;
  unsigned matches=0;
  for(struct window* w=windows;w;w=w->next) {
    if(!w->closed && w->app && !strcmp(w->app,argv[2])) {
      matches++;
      if(!strcmp(argv[1],"fullscreen")) zwlr_foreign_toplevel_handle_v1_set_fullscreen(w->handle,NULL);
      else zwlr_foreign_toplevel_handle_v1_unset_fullscreen(w->handle);
    }
  }
  if(wl_display_roundtrip(display)<0) return 6;
  for(struct window* w=windows;w;) {struct window* next=w->next;zwlr_foreign_toplevel_handle_v1_destroy(w->handle);free(w->app);free(w);w=next;}
  zwlr_foreign_toplevel_manager_v1_destroy(manager);
  wl_registry_destroy(registry);wl_display_disconnect(display);
  if(matches!=1) {fprintf(stderr,"expected one app match, got %u: %s\n",matches,argv[2]);return 7;}
  return 0;
}
