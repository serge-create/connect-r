fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into());
    slint_build::compile_with_config("../connect-r/ui/app.slint", config)
        .expect("Failed to compile ../connect-r/ui/app.slint");
}
