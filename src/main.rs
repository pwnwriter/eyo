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
mod view;
mod viewer;

fn main() -> std::process::ExitCode {
    app::run(&clap::Parser::parse())
}
