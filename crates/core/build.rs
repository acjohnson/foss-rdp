use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output.status.success().then_some(())?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

fn stamp_build() {
    println!("cargo:rerun-if-env-changed=GITHUB_ACTIONS");
    // Track a detached HEAD and the ref it may point to (including worktrees).
    let reference = git(&["symbolic-ref", "-q", "HEAD"]);
    for name in [Some("HEAD"), Some("packed-refs"), reference.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name])
            .filter(|path| Path::new(path).exists())
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    let commit = git(&["rev-parse", "--verify", "HEAD"]);
    assert!(
        commit.is_some() || std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true"),
        "GitHub release builds must have a readable source commit"
    );
    let short = commit
        .as_deref()
        .and_then(|sha| sha.get(..12))
        .unwrap_or("unknown");
    println!("cargo:rustc-env=FOSS_RDP_BUILD_COMMIT={short}");
}

fn main() {
    stamp_build();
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
    println!("cargo:rerun-if-changed=src/platform/macos/clipboard.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var_os("CARGO_FEATURE_MACOS_CLIPBOARD").is_some()
    {
        cc::Build::new()
            .file("src/platform/macos/clipboard.m")
            .flag("-fobjc-arc")
            .warnings_into_errors(true)
            .compile("foss_macos_clipboard");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=objc");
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
