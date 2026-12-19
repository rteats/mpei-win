fn main() {
    // The build script is single-threaded here, before the Slint compiler starts.
    // Keep compiler code generation and the runtime feature in lockstep, even
    // when a shell still has SLINT_LIVE_PREVIEW set from a previous build.
    unsafe {
        if cfg!(feature = "live-preview") {
            std::env::set_var("SLINT_LIVE_PREVIEW", "1");
        } else {
            std::env::remove_var("SLINT_LIVE_PREVIEW");
        }
    }

    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compile Slint UI");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/app.ico", "1");
        res.compile().expect("embed Windows application icon");
    }
}
