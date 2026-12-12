use std::path::PathBuf;

fn main() {
    // Ensure CMake 4.x compatibility for native GGML/transcribe.cpp dependencies
    if std::env::var_os("CMAKE_POLICY_VERSION_MINIMUM").is_none() {
        println!("cargo:rustc-env=CMAKE_POLICY_VERSION_MINIMUM=3.5");
    }

    // Automatically locate `vulkan-1.lib` from the installed Vulkan SDK on Windows
    #[cfg(target_os = "windows")]
    if std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        println!("cargo:rerun-if-env-changed=VULKAN_SDK");
        println!("cargo:rerun-if-env-changed=VK_SDK_PATH");
        for var in ["VULKAN_SDK", "VK_SDK_PATH"] {
            if let Some(sdk) = std::env::var_os(var) {
                let lib_dir = PathBuf::from(sdk).join("Lib");
                if lib_dir.is_dir() {
                    println!("cargo:rustc-link-search=native={}", lib_dir.display());
                    break;
                }
            }
        }
    }

    tauri_build::build();
}
