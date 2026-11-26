mod app;
mod cli;
mod fs;
mod render;
mod term;
mod tui;
mod ui;
mod view;
mod viewer;

fn main() -> std::process::ExitCode {
    app::run(&clap::Parser::parse())
}
