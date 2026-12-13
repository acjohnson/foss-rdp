// Linux finite reference renderer. All entry points run on the owning thread.
#include <EGL/egl.h>
#include <GLES2/gl2.h>
#include <stdlib.h>
#include <stdio.h>
#include <stdatomic.h>
#include <time.h>

typedef struct {
  EGLDisplay display;
  EGLContext context;
  EGLSurface surface;
  GLuint program, textures[3], vertices;
  int width, height, allocated;
} RdpGl;
static _Atomic unsigned live_contexts;
double rdp_gl_cpu_seconds(void) { struct timespec t; if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t)) return -1.0; return (double)t.tv_sec+(double)t.tv_nsec/1e9; }
unsigned rdp_gl_live(void) { return live_contexts; }
static GLuint shader(GLenum type, const char* source) {
  GLuint result = glCreateShader(type);
  glShaderSource(result, 1, &source, NULL);
  glCompileShader(result);
  GLint ok = 0;
  glGetShaderiv(result, GL_COMPILE_STATUS, &ok);
  if (!ok) {
    char log[1024]; glGetShaderInfoLog(result, sizeof(log), NULL, log);
    fprintf(stderr, "GL shader: %s\n", log);
    glDeleteShader(result); return 0;
  }
  return result;
}
int rdp_gl_destroy(RdpGl* self) {
  if (!self) return 1;
  int ok = 1;
  if (self->context != EGL_NO_CONTEXT && self->surface != EGL_NO_SURFACE) {
    if (eglMakeCurrent(self->display, self->surface, self->surface, self->context)) {
      glDeleteTextures(3, self->textures);
      glDeleteBuffers(1, &self->vertices);
      if (self->program) glDeleteProgram(self->program);
      glFinish();
      if (glGetError() != GL_NO_ERROR) ok = 0;
    } else ok = 0;
  }
  if (self->display != EGL_NO_DISPLAY) {
    if (!eglMakeCurrent(self->display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT)) ok = 0;
    if (self->surface != EGL_NO_SURFACE && !eglDestroySurface(self->display, self->surface)) ok = 0;
    if (self->context != EGL_NO_CONTEXT && !eglDestroyContext(self->display, self->context)) ok = 0;
    if (!eglTerminate(self->display)) ok = 0;
  }
  free(self); live_contexts--;
  return ok;
}
RdpGl* rdp_gl_create(int width, int height) {
  RdpGl* self = calloc(1, sizeof(*self));
  if (!self) return NULL;
  live_contexts++;
  self->display = eglGetDisplay(EGL_DEFAULT_DISPLAY);
  self->context = EGL_NO_CONTEXT; self->surface = EGL_NO_SURFACE;
  if (self->display == EGL_NO_DISPLAY || !eglInitialize(self->display, NULL, NULL)) goto fail;
  if (!eglBindAPI(EGL_OPENGL_ES_API)) goto fail;
  const EGLint attrs[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE,
    EGL_OPENGL_ES2_BIT, EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8,
    EGL_ALPHA_SIZE, 8, EGL_NONE};
  EGLConfig config; EGLint count;
  if (!eglChooseConfig(self->display, attrs, &config, 1, &count) || count != 1) goto fail;
  const EGLint surface_attrs[] = {EGL_WIDTH, width, EGL_HEIGHT, height, EGL_NONE};
  self->surface = eglCreatePbufferSurface(self->display, config, surface_attrs);
  const EGLint context_attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
  self->context = eglCreateContext(self->display, config, EGL_NO_CONTEXT, context_attrs);
  if (self->surface == EGL_NO_SURFACE || self->context == EGL_NO_CONTEXT ||
      !eglMakeCurrent(self->display, self->surface, self->surface, self->context)) goto fail;
  const char* vertex = "attribute vec2 position; varying vec2 uv; void main(){uv=(position+1.0)*0.5;gl_Position=vec4(position,0.,1.);}";
  // Same BT.601 limited-range conversion contract as OpenH264 write_rgba8.
  const char* fragment = "precision highp float; varying vec2 uv; uniform sampler2D yp; uniform sampler2D up; uniform sampler2D vp; uniform int rgb; uniform vec2 image_size; void main(){if(rgb==1){gl_FragColor=texture2D(yp,uv);return;}float y=(texture2D(yp,uv).r-16.0/255.0)*255.0/219.0; vec2 cuv=(floor(uv*image_size/2.0)+0.5)/ceil(image_size/2.0); float u=(texture2D(up,cuv).r-128.0/255.0)*255.0/224.0; float v=(texture2D(vp,cuv).r-128.0/255.0)*255.0/224.0;gl_FragColor=vec4(y+1.402*v,y-0.344136*u-0.714136*v,y+1.772*u,1.0);}";
  GLuint vs = shader(GL_VERTEX_SHADER, vertex), fs = shader(GL_FRAGMENT_SHADER, fragment);
  if (!vs || !fs) { if(vs) glDeleteShader(vs); if(fs) glDeleteShader(fs); goto fail; }
  self->program = glCreateProgram();
  glAttachShader(self->program, vs); glAttachShader(self->program, fs);
  glBindAttribLocation(self->program, 0, "position"); glLinkProgram(self->program);
  glDeleteShader(vs); glDeleteShader(fs);
  GLint linked = 0; glGetProgramiv(self->program, GL_LINK_STATUS, &linked);
  if (!linked) goto fail;
  glUseProgram(self->program);
  glUniform2f(glGetUniformLocation(self->program,"image_size"),(float)width,(float)height);
  glUniform1i(glGetUniformLocation(self->program,"yp"),0);
  glUniform1i(glGetUniformLocation(self->program,"up"),1);
  glUniform1i(glGetUniformLocation(self->program,"vp"),2);
  const GLfloat vertices[] = {-1,-1,1,-1,-1,1,1,1};
  glGenBuffers(1, &self->vertices); glBindBuffer(GL_ARRAY_BUFFER, self->vertices);
  glBufferData(GL_ARRAY_BUFFER, sizeof(vertices), vertices, GL_STATIC_DRAW);
  glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, 0); glEnableVertexAttribArray(0);
  glGenTextures(3, self->textures);
  glPixelStorei(GL_UNPACK_ALIGNMENT,1);
  glViewport(0,0,width,height);
  glDisable(GL_DITHER);
  self->width=width; self->height=height;
  if (glGetError() != GL_NO_ERROR) goto fail;
  return self;
fail:
  fprintf(stderr,"EGL/GL initialization failed: EGL 0x%x\n", eglGetError());
  rdp_gl_destroy(self); return NULL;
}
int rdp_gl_draw(RdpGl* self, const unsigned char* y, const unsigned char* u, const unsigned char* v, const unsigned char* rgba) {
  if (!eglMakeCurrent(self->display,self->surface,self->surface,self->context)) return 0;
  const unsigned char* planes[] = {y,u,v};
  glUniform1i(glGetUniformLocation(self->program,"rgb"), rgba ? 1 : 0);
  for (int i=0; i<(rgba ? 1 : 3); i++) {
    GLenum format=rgba ? GL_RGBA : GL_LUMINANCE;
    const unsigned char* data=rgba ? rgba : planes[i];
    int w=i ? (self->width+1)/2 : self->width;
    int h=i ? (self->height+1)/2 : self->height;
    glActiveTexture(GL_TEXTURE0+i); glBindTexture(GL_TEXTURE_2D,self->textures[i]);
    if (!self->allocated) {
      glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MIN_FILTER,GL_NEAREST);
      glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MAG_FILTER,GL_NEAREST);
      glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_S,GL_CLAMP_TO_EDGE);
      glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_T,GL_CLAMP_TO_EDGE);
      glTexImage2D(GL_TEXTURE_2D,0,format,w,h,0,format,GL_UNSIGNED_BYTE,data);
    } else glTexSubImage2D(GL_TEXTURE_2D,0,0,0,w,h,format,GL_UNSIGNED_BYTE,data);
  }
  self->allocated=1;
  glDrawArrays(GL_TRIANGLE_STRIP,0,4);
  return glGetError()==GL_NO_ERROR;
}
int rdp_gl_finish(RdpGl* self) {
  if (!eglMakeCurrent(self->display,self->surface,self->surface,self->context)) return 0;
  glFinish(); return glGetError()==GL_NO_ERROR;
}
int rdp_gl_read(RdpGl* self, unsigned char* pixels) {
  if (!eglMakeCurrent(self->display,self->surface,self->surface,self->context)) return 0;
  glPixelStorei(GL_PACK_ALIGNMENT,1);
  glReadPixels(0,0,self->width,self->height,GL_RGBA,GL_UNSIGNED_BYTE,pixels);
  return glGetError()==GL_NO_ERROR;
}
