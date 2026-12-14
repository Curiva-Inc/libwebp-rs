// TEST ORACLE, not part of the port. Builds the ORIGINAL extras/vwebp_sdl.c and extras/webp_to_sdl.c (unmodified,
// included below) against real SDL2 (dummy video driver, software renderer). The one change: SDL_WaitEvent, which
// would block forever without a window system delivering input, is replaced by a stub that reports a single
// KEYUP 'q' event (what a user pressing q would produce), so ProcessEvents() returns and the next file is shown.
// With SDL_VIDEO_DUMMY_SAVE_FRAMES set, the dummy driver saves the window surface as a BMP on every present.
#include <SDL2/SDL.h>

static int test_wait_event(SDL_Event* event) {
  SDL_memset(event, 0, sizeof(*event));
  event->type = SDL_KEYUP;
  event->key.keysym.sym = SDLK_q;
  return 1;
}
#define SDL_WaitEvent test_wait_event
#define WEBP_HAVE_SDL 1
#include "../../../oracle/libwebp/extras/webp_to_sdl.c"
#include "../../../oracle/libwebp/extras/vwebp_sdl.c"
