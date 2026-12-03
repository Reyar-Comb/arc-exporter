fn main() {
    println!("cargo:rerun-if-changed=native/video.m");
    assert_eq!(
        std::env::var("CARGO_CFG_TARGET_OS").unwrap(),
        "macos",
        "This exporter requires the macOS Metal and AVFoundation frameworks"
    );
    println!("cargo:rustc-link-arg=-Wl,-headerpad_max_install_names");

    cc::Build::new()
        .file("native/video.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .compile("arc_video");
    for framework in [
        "Foundation",
        "Metal",
        "CoreVideo",
        "CoreMedia",
        "AVFoundation",
        "VideoToolbox",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
