#define _GNU_SOURCE 1
// Test harness: compiles the ORIGINAL examples/vwebp.c (unmodified, included below) against a recording GL/GLUT
// stub and exposes one entry point that runs its main() in-process with stdout/stderr captured and exit() trapped.
#include <setjmp.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <GL/glut.h>

static FILE* g_out;
static FILE* g_err;
static jmp_buf g_exit_jmp;
static int g_exit_code;

static int harness_printf(const char* fmt, ...) {
  va_list ap;
  int n;
  va_start(ap, fmt);
  n = vfprintf(g_out, fmt, ap);
  va_end(ap);
  return n;
}
static int harness_fprintf(FILE* f, const char* fmt, ...) {
  va_list ap;
  int n;
  va_start(ap, fmt);
  n = vfprintf(f == stderr ? g_err : f == stdout ? g_out : f, fmt, ap);
  va_end(ap);
  return n;
}
static void harness_exit(int code) {
  g_exit_code = code;
  longjmp(g_exit_jmp, 1);
}

#define WEBP_HAVE_GL 1
#define main vwebp_main
#define printf harness_printf
#define fprintf harness_fprintf
#define exit harness_exit
#include "../../../oracle/libwebp/imageio/imageio_util.c"
#include "../../../oracle/libwebp/examples/example_util.c"
#include "../../../oracle/libwebp/examples/vwebp.c"
#undef main
#undef printf
#undef fprintf
#undef exit

// ---- recording stub ----------------------------------------------------------------------------------------
static char g_text[4096];
static int g_text_len;
static int g_ortho, g_ortho_saved[16], g_sp;
static GLubyte g_c3;
static GLfloat g_c4[4];
static GLfloat g_tc[4];  // colour in effect for text
static int g_vp[4], g_win_w, g_win_h, g_screen_w, g_screen_h, g_rowlen;
static void (*g_display)(void);
static void (*g_reshape)(int, int);
static void (*g_keyboard)(unsigned char, int, int);
typedef struct {
  unsigned long long due, seq;
  void (*cb)(int);
  int value;
} Timer;
static Timer g_timers[64];
static int g_ntimers;
static unsigned long long g_now, g_seq;
static int g_redisplay;
static int g_keys_at[64], g_keys_val[64], g_nkeys;

static void flush_text(void) {
  if (g_text_len) {
    g_text[g_text_len] = 0;
    fprintf(g_out, "text %.6f %.6f %.6f %.6f \"%s\"\n", (double)g_c4[0], (double)g_c4[1], (double)g_c4[2],
            (double)g_c4[3], g_text);
    g_text_len = 0;
  }
}
#define LOG(...) (flush_text(), fprintf(g_out, __VA_ARGS__))

void glutInit(int* argc, char** argv) { (void)argc; (void)argv; }
void glutInitDisplayMode(unsigned int mode) { (void)mode; }
int glutGet(GLenum what) { return what == GLUT_SCREEN_WIDTH ? g_screen_w : g_screen_h; }
void glutInitWindowSize(int w, int h) { g_win_w = w; g_win_h = h; }
int glutCreateWindow(const char* title) {
  g_vp[0] = g_vp[1] = 0; g_vp[2] = g_win_w; g_vp[3] = g_win_h;
  LOG("window %d %d %s\n", g_win_w, g_win_h, title);
  return 1;
}
void glutDisplayFunc(void (*f)(void)) { g_display = f; }
void glutReshapeFunc(void (*f)(int, int)) { g_reshape = f; }
void glutIdleFunc(void (*f)(void)) { (void)f; }
void glutKeyboardFunc(void (*f)(unsigned char, int, int)) { g_keyboard = f; }
void glutPostRedisplay(void) { LOG("post_redisplay\n"); g_redisplay = 1; }
void glutTimerFunc(unsigned int ms, void (*f)(int), int value) {
  LOG("timer %u %d\n", ms, value);
  g_timers[g_ntimers].due = g_now + ms;
  g_timers[g_ntimers].seq = g_seq++;
  g_timers[g_ntimers].cb = f;
  g_timers[g_ntimers].value = value;
  ++g_ntimers;
}
static void flush_redisplay(void) {
  if (g_redisplay) { g_redisplay = 0; LOG("display\n"); g_display(); }
}
void glutMainLoop(void) {
  int step, i, last_key = -1;
  for (i = 0; i < g_nkeys; ++i) if (g_keys_at[i] > last_key) last_key = g_keys_at[i];
  LOG("mainloop\n");
  g_reshape(g_win_w, g_win_h);
  LOG("display\n");
  g_display();
  for (step = 0; step < 100; ++step) {
    for (i = 0; i < g_nkeys; ++i) {
      if (g_keys_at[i] == step) {
        LOG("key %d\n", g_keys_val[i]);
        g_keyboard((unsigned char)g_keys_val[i], 0, 0);
        flush_redisplay();
      }
    }
    if (g_ntimers == 0) {
      if (last_key < 0 || step >= last_key) break;
      continue;
    } else {
      int best = 0;
      Timer t;
      for (i = 1; i < g_ntimers; ++i) {
        if (g_timers[i].due < g_timers[best].due ||
            (g_timers[i].due == g_timers[best].due && g_timers[i].seq < g_timers[best].seq)) best = i;
      }
      t = g_timers[best];
      g_timers[best] = g_timers[--g_ntimers];
      g_now = t.due;
      LOG("fire %llu\n", g_now);
      t.cb(t.value);
      flush_redisplay();
    }
  }
  LOG("loop end\n");
}
void glutBitmapCharacter(void* font, int c) {
  (void)font;
  if (g_text_len < (int)sizeof(g_text) - 1) g_text[g_text_len++] = (char)c;
}
void glutSwapBuffers(void) { LOG("present\n"); }
void glBlendFunc(GLenum a, GLenum b) { (void)a; (void)b; }
void glEnable(GLenum cap) { (void)cap; }
void glDisable(GLenum cap) { if (cap == GL_SCISSOR_TEST) LOG("scissor_off\n"); }
void glClearColor(GLfloat r, GLfloat g, GLfloat b, GLfloat a) { (void)r; (void)g; (void)b; (void)a; }
void glClear(unsigned int mask) { (void)mask; LOG("clear\n"); }
void glViewport(GLint x, GLint y, GLsizei w, GLsizei h) {
  g_vp[0] = x; g_vp[1] = y; g_vp[2] = w; g_vp[3] = h;
  LOG("viewport %d %d\n", w, h);
}
void glMatrixMode(GLenum m) { (void)m; }
void glLoadIdentity(void) { g_ortho = 0; }
void glPushMatrix(void) { g_ortho_saved[g_sp++] = g_ortho; }
void glPopMatrix(void) { g_ortho = g_ortho_saved[--g_sp]; }
void glOrtho(GLdouble l, GLdouble r, GLdouble b, GLdouble t, GLdouble n, GLdouble f) {
  (void)l; (void)r; (void)b; (void)t; (void)n; (void)f;
  g_ortho = 1;
}
void glGetIntegerv(GLenum pname, GLint* data) { (void)pname; memcpy(data, g_vp, sizeof(g_vp)); }
void glColor3ub(GLubyte r, GLubyte g, GLubyte b) { (void)g; (void)b; g_c3 = r; }
void glColor4f(GLfloat r, GLfloat g, GLfloat b, GLfloat a) {
  flush_text();
  g_c4[0] = r; g_c4[1] = g; g_c4[2] = b; g_c4[3] = a;
}
void glRecti(GLint x1, GLint y1, GLint x2, GLint y2) {
  if (g_ortho) {
    LOG("rect_px %d %d %d %d %d\n", x1, y1, x2, y2, (int)g_c3);
  } else if (x1 == -1 && y1 == -1 && x2 == 1 && y2 == 1) {
    LOG("rect_ndc %.6f %.6f %.6f %.6f\n", (double)g_c4[0], (double)g_c4[1], (double)g_c4[2], (double)g_c4[3]);
  } else {
    LOG("rect_ndc_other %d %d %d %d\n", x1, y1, x2, y2);
  }
}
void glScissor(GLint x, GLint y, GLsizei w, GLsizei h) { LOG("scissor %d %d %d %d\n", x, y, w, h); }
void glPixelZoom(GLfloat x, GLfloat y) { LOG("zoom %.6f %.6f\n", (double)x, (double)y); }
void glRasterPos2f(GLfloat x, GLfloat y) { LOG("rasterpos %.6f %.6f\n", (double)x, (double)y); }
void glPixelStorei(GLenum pname, GLint param) {
  if (pname == GL_UNPACK_ROW_LENGTH) { g_rowlen = param; LOG("rowlen %d\n", param); }
}
void glDrawPixels(GLsizei w, GLsizei h, GLenum format, GLenum type, const GLvoid* data) {
  uint64_t hash = 0xcbf29ce484222325ull;
  int j, i;
  (void)format; (void)type;
  for (j = 0; j < h; ++j) {
    const uint8_t* row = (const uint8_t*)data + (size_t)j * g_rowlen * 4;
    for (i = 0; i < w * 4; ++i) { hash ^= row[i]; hash *= 0x100000001b3ull; }
  }
  LOG("drawpixels %d %d %016llx\n", w, h, (unsigned long long)hash);
}
void glFlush(void) {}

// ---- entry point -------------------------------------------------------------------------------------------
// keys: "step:key,step:key" (key as decimal). Returns the exit code; *out / *err are malloc'd.
int shim_vwebp_run(int argc, const char* const* argv_in, const char* keys, int screen_w, int screen_h,
                   char** out, size_t* out_len, char** err, size_t* err_len) {
  char* argv[64];
  int i, code;
  *out = *err = NULL;
  *out_len = *err_len = 0;
  g_out = open_memstream(out, out_len);
  g_err = open_memstream(err, err_len);
  memset(&kParams, 0, sizeof(kParams));
  g_text_len = 0; g_ortho = 0; g_sp = 0; g_c3 = 0; memset(g_c4, 0, sizeof(g_c4)); g_rowlen = 0;
  g_ntimers = 0; g_now = 0; g_seq = 0; g_redisplay = 0; g_nkeys = 0;
  g_screen_w = screen_w; g_screen_h = screen_h;
  while (keys != NULL && *keys) {
    int at, val, n = 0;
    if (sscanf(keys, "%d:%d%n", &at, &val, &n) < 2) break;
    g_keys_at[g_nkeys] = at; g_keys_val[g_nkeys] = val; ++g_nkeys;
    keys += n;
    if (*keys == ',') ++keys;
  }
  for (i = 0; i < argc && i < 63; ++i) argv[i] = (char*)argv_in[i];
  argv[argc] = NULL;
  if (setjmp(g_exit_jmp) == 0) {
    code = vwebp_main(argc, argv);
  } else {
    flush_text();
    fprintf(g_out, "quit\n");
    code = g_exit_code;
  }
  flush_text();
  fclose(g_out);
  fclose(g_err);
  return code;
}
