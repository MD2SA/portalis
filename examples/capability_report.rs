//! Print the platform capability report for the current environment.
//!

use gp_tui::platform::Platform;

fn main() {
    let platform = Platform::detect_linux();
    print!("{}", platform.capabilities().render_text());
}
