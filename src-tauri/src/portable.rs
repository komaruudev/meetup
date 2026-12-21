//! Opt-in Windows portable profile. Only an explicit marker next to the executable
//! lets the application store its data outside the installed user's profile.
use std::{
    env, fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

const MARKER: &str = "meetup.portable";
const REPARSE_POINT: u32 = 0x400;

pub fn prepare_context(
    mut context: tauri::Context<tauri::Wry>,
) -> io::Result<(tauri::Context<tauri::Wry>, Option<PathBuf>)> {
    let data = detect()?;
    if data.is_some() {
        // Avoid Tauri creating a user-profile WebView before our setup runs.
        for window in &mut context.config_mut().app.windows {
            window.create = false;
        }
    }
    Ok((context, data))
}

fn detect() -> io::Result<Option<PathBuf>> {
    let exe = env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("не удалось определить папку приложения"))?;
    let data = from_executable_dir(dir)?;
    if data.is_some() && env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_some() {
        // WebView2 gives this process variable priority over the configured DataDirectory.
        return Err(io::Error::other(
            "уберите WEBVIEW2_USER_DATA_FOLDER для переносимой сборки",
        ));
    }
    Ok(data)
}

fn from_executable_dir(dir: &Path) -> io::Result<Option<PathBuf>> {
    match fs::symlink_metadata(dir.join(MARKER)) {
        Ok(info) if info.is_file() && info.file_attributes() & REPARSE_POINT == 0 => {}
        Ok(_) => {
            return Err(io::Error::other(
                "meetup.portable должен быть обычным файлом",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let data = dir.join("data");
    direct_directory(&data)?;
    direct_directory(&data.join("models"))?;
    direct_directory(&data.join("webview"))?;
    Ok(Some(data))
}

fn direct_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let info = fs::symlink_metadata(path)?;
            if info.is_dir() && info.file_attributes() & REPARSE_POINT == 0 {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "{} должна быть обычной папкой внутри переносимой сборки",
                    path.display()
                )))
            }
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_mode_does_not_create_local_data() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(from_executable_dir(dir.path())?, None);
        assert!(!dir.path().join("data").exists());
        Ok(())
    }

    #[test]
    fn portable_data_and_webview_stay_beside_executable() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join(MARKER), [])?;
        let data = dir.path().join("data");
        assert_eq!(
            from_executable_dir(dir.path())?.as_deref(),
            Some(data.as_path())
        );
        assert!(data.join("models").is_dir());
        assert!(data.join("webview").is_dir());
        assert_eq!(
            from_executable_dir(dir.path())?.as_deref(),
            Some(data.as_path())
        );
        Ok(())
    }

    #[test]
    fn saved_default_models_follow_moved_portable_profile() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let before = dir.path().join("first-profile");
        let after = dir.path().join("relocated-profile");
        let storage =
            crate::storage::Storage::open(before.join("meetup.db"), before.join("models"))?;
        let settings = storage.load_settings()?;
        assert_eq!(
            Path::new(&storage.save_settings(settings)?.models_dir),
            before.join("models")
        );
        fs::rename(&before, &after)?;
        let storage = crate::storage::Storage::open(after.join("meetup.db"), after.join("models"))?;
        let mut settings = storage.load_settings()?;
        assert_eq!(Path::new(&settings.models_dir), after.join("models"));
        let explicit = dir.path().join("external-models");
        settings.models_dir = explicit.to_string_lossy().into_owned();
        storage.save_settings(settings)?;
        assert_eq!(Path::new(&storage.load_settings()?.models_dir), explicit);
        Ok(())
    }

    #[test]
    fn invalid_marker_or_blocked_profile_fail_instead_of_using_installed_data() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join(MARKER);
        fs::create_dir(&marker)?;
        assert!(from_executable_dir(dir.path()).is_err());
        assert!(!dir.path().join("data").exists());

        fs::remove_dir(&marker)?;
        fs::write(marker, [])?;
        fs::write(dir.path().join("data"), [])?;
        assert!(from_executable_dir(dir.path()).is_err());
        Ok(())
    }
}
