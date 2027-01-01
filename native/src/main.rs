#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod artwork;
mod autostart;
mod benchmark;
mod close_prompt;
mod credentials;
mod discovery;
mod downloads;
mod effects;
mod gallery;
mod hero;
mod island;
mod library;
mod playback;
mod profile;
mod render;
mod review;
mod settings;
mod tray;
mod updater;
mod view;
mod welcome;
mod window;

fn main() {
    if let Err(error) = window::run() {
        window::show_error(&error.to_string());
    }
}
