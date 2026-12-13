// Port of extras/vwebp_sdl.c (binary entry point).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use webp_tools::Ctx;

fn main() {
    #[cfg(feature = "gui")]
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ctx = Ctx {
        live: true,
        ..Default::default()
    };
    #[cfg(feature = "gui")]
    let code = webp_viewer::vwebp_sdl::main_with(
        &mut ctx,
        &args,
        "vwebp_sdl",
        &mut webp_viewer::gui::show_image,
    );
    #[cfg(not(feature = "gui"))]
    let code = webp_viewer::vwebp_sdl::main_headless(&mut ctx, "vwebp_sdl");
    ctx.sync();
    std::process::exit(code);
}
