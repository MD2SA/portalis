//! Print the platform capability report for the current environment.
//!
//! Used by `scripts/portability` to check that missing tools (sudo, doas,
//! systemd, ...) degrade to typed `unavailable` entries instead of panics.
//!
//! ```text
//! cargo run --example capability_report
//! ```

use gp_tui::platform::Platform;

fn main() {
    let platform = Platform::detect_linux();
    print!("{}", platform.capabilities().render_text());
}
