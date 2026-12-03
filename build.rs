fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "macos" => {
            println!("cargo:rerun-if-changed=native/video.m");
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
        "windows" => {
            println!("cargo:rerun-if-changed=native/video_win.cpp");

            cc::Build::new()
                .cpp(true)
                .flag_if_supported("/std:c++17")
                .flag_if_supported("/EHsc")
                .file("native/video_win.cpp")
                .compile("arc_video");
            for lib in ["d3d11", "dxgi", "d3dcompiler"] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        other => panic!("Unsupported target OS: {other} (expected macos or windows)"),
    }
}
