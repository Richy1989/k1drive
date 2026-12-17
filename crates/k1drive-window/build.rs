//! The window's `.slint` files, compiled into the program in Slint's Fluent style as it comes.
//! A debug build keeps the elements' names, which the page tests look elements up by; a
//! release build leaves them out.

fn main() {
    let debug = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_edition((1, 19))
        .with_debug_info(debug);
    slint_build::compile_with_config("ui/main.slint", config).expect("the .slint files compile");
}
