mod app;
mod cli;
mod env;
mod fs;
mod history;
mod init;
mod jump;
mod media;
mod ports;
mod render;
mod term;
mod tui;
mod ui;
mod video;
mod view;
mod viewer;

#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    app::run(&clap::Parser::parse())
}
