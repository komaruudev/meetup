use std::{env, fs, io, path::PathBuf};

fn check_prebuilt_windows_modules() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=TRANSCRIBE_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let Some(prefix) = env::var_os("TRANSCRIBE_DIR") else {
        return Ok(()); // Cargo builds the pinned dynamic-backends feature from source.
    };
    let prefix = PathBuf::from(prefix);
    let path = prefix.join("lib/transcribe-link.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    if !["shared", "backend_dl"]
        .into_iter()
        .all(|flag| manifest.get(flag).and_then(serde_json::Value::as_bool) == Some(true))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData,
            "Windows needs dynamic backend modules; rebuild TRANSCRIBE_DIR with TRANSCRIBE_GGML_BACKEND_DL=ON"));
    }
    let backends = manifest
        .get("backends")
        .and_then(serde_json::Value::as_array);
    for (feature, kind, dll) in [
        ("CARGO_FEATURE_CUDA", "cuda", "ggml-cuda.dll"),
        ("CARGO_FEATURE_VULKAN", "vulkan", "ggml-vulkan.dll"),
    ] {
        if env::var_os(feature).is_some()
            && (!backends.is_some_and(|list| list.iter().any(|v| v.as_str() == Some(kind)))
                || !prefix.join("bin").join(dll).is_file())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "TRANSCRIBE_DIR has no real {kind} provider for the requested Cargo feature"
                ),
            ));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    check_prebuilt_windows_modules()?;
    tauri_build::build();
    Ok(())
}
