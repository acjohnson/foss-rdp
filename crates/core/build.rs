fn main() {
    println!("cargo:rerun-if-changed=src/render/native_gl.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && std::env::var_os("CARGO_FEATURE_NATIVE_GL").is_some()
    {
        cc::Build::new()
            .file("src/render/native_gl.c")
            .warnings_into_errors(true)
            .compile("foss_native_gl");
        println!("cargo:rustc-link-lib=EGL");
        println!("cargo:rustc-link-lib=GLESv2");
        println!("cargo:rustc-link-lib=X11");
        println!("cargo:rustc-link-lib=wayland-egl");
    }
    println!("cargo:rerun-if-changed=src/platform/macos/screen_capture.m");
    println!("cargo:rerun-if-changed=src/platform/macos/screen_audio.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var_os("CARGO_FEATURE_MACOS_SERVER").is_some()
    {
        cc::Build::new()
            .file("src/platform/macos/screen_capture.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wall")
            .flag("-Wextra")
            .flag("-Werror")
            .compile("foss_screen_capture");
        cc::Build::new()
            .file("src/platform/macos/screen_audio.c")
            .warnings_into_errors(true)
            .compile("foss_screen_audio");
        for framework in ["Foundation", "CoreMedia", "CoreVideo", "AudioToolbox"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
