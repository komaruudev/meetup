use std::{env, io, path::PathBuf};

fn link_windows_cuda() -> io::Result<()> {
    const LIBRARIES: [&str; 4] = ["cudart", "cublas", "cublasLt", "cuda"];

    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc")
        || env::var_os("CARGO_FEATURE_CUDA").is_none()
    {
        return Ok(());
    }

    // transcribe-cpp-sys 0.6 exports ggml-cuda.lib but omits its CUDA import libraries
    // from the static link manifest. Match the CUDA dependencies of the native CMake target.
    let roots = ["CUDAToolkit_ROOT", "CUDA_PATH"];
    for key in roots {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let lib_dir = roots
        .iter()
        .filter_map(env::var_os)
        .map(|root| PathBuf::from(root).join("lib").join("x64"))
        .find(|dir| LIBRARIES.iter().all(|lib| dir.join(format!("{lib}.lib")).is_file()))
        .ok_or_else(|| io::Error::new(
            io::ErrorKind::NotFound,
            "CUDA x64 import libraries not found; set CUDAToolkit_ROOT or CUDA_PATH to the NVIDIA CUDA Toolkit directory",
        ))?;

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    for lib in LIBRARIES {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    Ok(())
}

fn main() -> io::Result<()> {
    link_windows_cuda()?;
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
    Ok(())
}
