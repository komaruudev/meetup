use std::{env, fs, io, path::PathBuf};

fn check_prebuilt_windows_modules() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=TRANSCRIBE_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let Some(prefix) = env::var_os("TRANSCRIBE_DIR") else {
        return Ok(()); // Cargo builds the pinned dynamic-backends feature from source.
    };
    let path = PathBuf::from(prefix).join("lib/transcribe-link.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    if ["shared", "backend_dl"]
        .into_iter()
        .all(|flag| manifest.get(flag).and_then(serde_json::Value::as_bool) == Some(true))
    {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData,
            "Windows needs dynamic backend modules; rebuild TRANSCRIBE_DIR with TRANSCRIBE_GGML_BACKEND_DL=ON"))
    }
}

fn main() -> io::Result<()> {
    check_prebuilt_windows_modules()?;
    tauri_build::build();
    Ok(())
}
