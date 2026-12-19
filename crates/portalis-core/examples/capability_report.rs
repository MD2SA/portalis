use portalis_core::platform::Platform;

fn main() {
    let platform = Platform::detect_linux();
    print!("{}", platform.capabilities().render_text());
}
