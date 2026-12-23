#![windows_subsystem = "windows"]
mod core;
mod desktop;
mod gui;
mod panel;
mod profile;
fn main() -> eframe::Result<()> {
    if panel::existing() {
        return Ok(());
    }
    gui::run()
}
