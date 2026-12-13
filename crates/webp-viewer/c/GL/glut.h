// Recording stub of the GL/GLUT API surface used by the ORIGINAL examples/vwebp.c. Test infrastructure only; the
// implementation is in vwebp_harness.c. Not a port of anything.
#ifndef VWEBP_STUB_GLUT_H_
#define VWEBP_STUB_GLUT_H_
#include <stddef.h>
typedef int GLint;
typedef int GLsizei;
typedef unsigned int GLenum;
typedef unsigned char GLubyte;
typedef float GLfloat;
typedef double GLdouble;
typedef void GLvoid;
#define GL_VIEWPORT 0x0BA2
#define GL_PROJECTION 0x1701
#define GL_MODELVIEW 0x1700
#define GL_COLOR_BUFFER_BIT 0x4000
#define GL_SCISSOR_TEST 0x0C11
#define GL_BLEND 0x0BE2
#define GL_SRC_ALPHA 0x0302
#define GL_ONE_MINUS_SRC_ALPHA 0x0303
#define GL_UNPACK_ALIGNMENT 0x0CF5
#define GL_UNPACK_ROW_LENGTH 0x0CF2
#define GL_RGBA 0x1908
#define GL_UNSIGNED_BYTE 0x1401
#define GLUT_RGBA 0
#define GLUT_DOUBLE 2
#define GLUT_SCREEN_WIDTH 200
#define GLUT_SCREEN_HEIGHT 201
#define GLUT_BITMAP_9_BY_15 ((void*)2)
void glutInit(int* argc, char** argv);
void glutInitDisplayMode(unsigned int mode);
int glutGet(GLenum what);
void glutInitWindowSize(int w, int h);
int glutCreateWindow(const char* title);
void glutDisplayFunc(void (*f)(void));
void glutReshapeFunc(void (*f)(int, int));
void glutIdleFunc(void (*f)(void));
void glutKeyboardFunc(void (*f)(unsigned char, int, int));
void glutPostRedisplay(void);
void glutTimerFunc(unsigned int ms, void (*f)(int), int value);
void glutMainLoop(void);
void glutBitmapCharacter(void* font, int c);
void glutSwapBuffers(void);
void glBlendFunc(GLenum a, GLenum b);
void glEnable(GLenum cap);
void glDisable(GLenum cap);
void glClearColor(GLfloat r, GLfloat g, GLfloat b, GLfloat a);
void glClear(unsigned int mask);
void glViewport(GLint x, GLint y, GLsizei w, GLsizei h);
void glMatrixMode(GLenum m);
void glLoadIdentity(void);
void glPushMatrix(void);
void glPopMatrix(void);
void glOrtho(GLdouble l, GLdouble r, GLdouble b, GLdouble t, GLdouble n, GLdouble f);
void glGetIntegerv(GLenum pname, GLint* data);
void glColor3ub(GLubyte r, GLubyte g, GLubyte b);
void glColor4f(GLfloat r, GLfloat g, GLfloat b, GLfloat a);
void glRecti(GLint x1, GLint y1, GLint x2, GLint y2);
void glScissor(GLint x, GLint y, GLsizei w, GLsizei h);
void glPixelZoom(GLfloat x, GLfloat y);
void glRasterPos2f(GLfloat x, GLfloat y);
void glPixelStorei(GLenum pname, GLint param);
void glDrawPixels(GLsizei w, GLsizei h, GLenum format, GLenum type, const GLvoid* data);
void glFlush(void);
#endif
