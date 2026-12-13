// Port of examples/vwebp.c (binary entry point).
// Copyright Google Inc.; BSD-3-Clause, see LICENSE.libwebp
use webp_tools::Ctx;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ctx = Ctx {
        live: true,
        ..Default::default()
    };
    #[cfg(feature = "gui")]
    let code = webp_viewer::vwebp::main_with(&mut ctx, &args, &mut webp_viewer::gui::run_window);
    #[cfg(not(feature = "gui"))]
    let code = webp_viewer::vwebp::main_headless(&mut ctx, &args, "vwebp");
    ctx.sync();
    std::process::exit(code);
}
