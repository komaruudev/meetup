//! Opt-in Windows compute providers. The native registry cannot change after
//! initialization, so the preference takes effect at the next application start.
use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::Manager;
use transcribe_cpp::{Backend, BackendMask};

use crate::{cuda_policy as policy, error::CommandError};

const SUPPORTED: bool = cfg!(all(windows, feature = "cuda"));
const PROBE_ARG: &str = "--meetup-probe-cuda";
const BASE_ARG: &str = "--meetup-probe-base";
const VULKAN_ARG: &str = "--meetup-probe-vulkan";
const CUDA_PACK: &str = "meetup-cuda-dlls.txt";
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
enum Fault {
    #[error("в этой сборке нет поддержки CUDA")]
    Unsupported,
    #[error("пакет CUDA неполный: установите полный комплект библиотек рядом с приложением")]
    Package,
    #[error("не найдено доступное устройство CUDA: проверьте видеокарту NVIDIA и версию драйвера")]
    Device,
    #[error("проверочный процесс CUDA не ответил вовремя")]
    Timeout,
    #[error("проверочный процесс CUDA аварийно завершился или не запустился")]
    Process,
    #[error("не удалось безопасно сохранить настройку CUDA: проверьте доступ к папке данных")]
    Storage,
    #[error("после незавершённого сеанса CUDA отключена для безопасного запуска")]
    Recovered,
    #[error("не удалось загрузить вычислительные модули из папки приложения")]
    Load,
    #[error("настройку CUDA можно изменить в первом открытом окне приложения")]
    Secondary,
    #[error("не найдено доступное устройство Vulkan")]
    VulkanDevice,
}

impl Fault {
    // Exit codes cross a process boundary without parsing localized/native stderr.
    const fn code(self) -> u8 {
        match self {
            Self::Unsupported => 20,
            Self::Package => 21,
            Self::Device => 22,
            Self::Load => 23,
            Self::Timeout => 24,
            Self::Storage => 25,
            Self::Recovered => 26,
            Self::Process => 27,
            Self::Secondary => 28,
            Self::VulkanDevice => 29,
        }
    }

    const fn from_child(code: Option<i32>) -> Self {
        match code {
            Some(20) => Self::Unsupported,
            Some(21) => Self::Package,
            Some(22) => Self::Device,
            Some(23) => Self::Load,
            _ => Self::Process,
        }
    }
}

fn module_dir() -> Result<PathBuf, Fault> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .ok_or(Fault::Package)
}

fn check_pack(dir: &Path) -> Result<(), Fault> {
    const MAX_BYTES: usize = 4096;
    let manifest = fs::File::open(dir.join(CUDA_PACK)).map_err(|_| Fault::Package)?;
    let mut list = String::new();
    manifest
        .take(4097)
        .read_to_string(&mut list)
        .map_err(|_| Fault::Package)?;
    if list.len() > MAX_BYTES {
        return Err(Fault::Package);
    }
    let mut components = [false; 4];
    for name in list.lines() {
        if name.is_empty()
            || !Path::new(name)
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            || name.starts_with('.')
            || name.eq_ignore_ascii_case("nvcuda.dll")
            || !dir.join(name).is_file()
        {
            return Err(Fault::Package);
        }
        let lower = name.to_ascii_lowercase();
        let kind = if lower == "ggml-cuda.dll" {
            Some(0)
        } else if lower.starts_with("cudart64_") {
            Some(1)
        } else if lower.starts_with("cublas64_") {
            Some(2)
        } else if lower.starts_with("cublaslt64_") {
            Some(3)
        } else {
            None
        };
        if let Some(flag) = kind.and_then(|index| components.get_mut(index)) {
            *flag = true;
        }
    }
    if components.into_iter().all(|loaded| loaded) {
        Ok(())
    } else {
        Err(Fault::Package)
    }
}

fn register(cuda: bool) -> Result<(), Fault> {
    if cfg!(windows) {
        let dir = module_dir()?;
        let mut allowed = BackendMask::CPU.union(BackendMask::VULKAN);
        if cuda {
            if !SUPPORTED {
                return Err(Fault::Unsupported);
            }
            check_pack(&dir)?;
            allowed = allowed.union(BackendMask::CUDA);
        }
        transcribe_cpp::init_backends_with(Some(&dir), allowed).map_err(|_| Fault::Load)?;
    }
    if !transcribe_cpp::backend_available(Backend::Cpu) {
        return Err(Fault::Load);
    }
    if cuda && (!SUPPORTED || !transcribe_cpp::backend_available(Backend::Cuda) || !has_gpu("cuda"))
    {
        return Err(Fault::Device);
    }
    Ok(())
}

fn has_gpu(backend: &str) -> bool {
    transcribe_cpp::devices().iter().any(|device| {
        device.kind == backend
            && matches!(
                device.device_type,
                transcribe_cpp::DeviceType::Gpu | transcribe_cpp::DeviceType::Igpu
            )
    })
}

/// Handle native-probe modes before constructing any app state.
/// A probe never opens the settings database or starts a webview.
pub fn probe_argument(arg: &std::ffi::OsStr) -> Option<ExitCode> {
    if arg == VULKAN_ARG {
        let result = register(false).and_then(|()| {
            if has_gpu("vulkan") {
                Ok(())
            } else {
                Err(Fault::VulkanDevice)
            }
        });
        return Some(result.map_or_else(|e| ExitCode::from(e.code()), |()| ExitCode::SUCCESS));
    }
    let want_cuda = if arg == PROBE_ARG {
        true
    } else if arg == BASE_ARG {
        false
    } else {
        return None;
    };
    let result = if want_cuda && !SUPPORTED {
        Err(Fault::Unsupported)
    } else {
        register(want_cuda)
    };
    Some(result.map_or_else(|e| ExitCode::from(e.code()), |()| ExitCode::SUCCESS))
}

fn wait_probe(child: &mut Child, budget: Duration) -> Result<(), Fault> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(Fault::from_child(s.code())),
            Ok(None) if start.elapsed() < budget => std::thread::sleep(Duration::from_millis(50)),
            result => {
                let fault = if result.is_err() {
                    Fault::Process
                } else {
                    Fault::Timeout
                };
                match child.kill() {
                    Ok(()) => {
                        let grace = Instant::now();
                        loop {
                            match child.try_wait() {
                                Ok(Some(_)) => break,
                                Ok(None) if grace.elapsed() < Duration::from_secs(1) => {
                                    std::thread::sleep(Duration::from_millis(10));
                                }
                                _ => {
                                    tracing::warn!("CUDA probe termination still pending");
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => tracing::warn!(%e, "could not terminate CUDA probe"),
                }
                return Err(fault);
            }
        }
    }
}

fn probe() -> Result<(), Fault> {
    if !SUPPORTED {
        return Err(Fault::Unsupported);
    }
    let mut command = Command::new(std::env::current_exe().map_err(|_| Fault::Process)?);
    command
        .arg(PROBE_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|_| Fault::Process)?;
    wait_probe(&mut child, PROBE_TIMEOUT)
}

#[derive(Debug, Clone, Copy)]
struct State {
    requested: bool,
    active: bool,
    fault: Option<Fault>,
}

fn ownership(dir: &Path) -> Result<fs::File, Fault> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("cuda-session.lock"))
        .map_err(|_| Fault::Storage)?;
    file.try_lock().map_err(|err| match err {
        fs::TryLockError::WouldBlock => Fault::Secondary,
        fs::TryLockError::Error(_) => Fault::Storage,
    })?;
    Ok(file)
}

pub struct Control {
    // All access to the persisted intent belongs to a single live GUI process.
    // The OS automatically releases this kernel lock on process death.
    owner: Result<fs::File, Fault>,
    closing: Mutex<bool>,
    db: PathBuf,
    token: String,
    state: Mutex<State>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    configurable: bool,
    requested: bool,
    active: bool,
    notice: Option<String>,
}

impl Control {
    pub(crate) fn start(dir: &Path) -> io::Result<Self> {
        Self::start_with(dir, SUPPORTED, probe, register, || {
            transcribe_cpp::backend_available(Backend::Cpu)
        })
    }

    fn start_with(
        dir: &Path,
        supported: bool,
        probe_child: impl FnOnce() -> Result<(), Fault>,
        register_main: impl Fn(bool) -> Result<(), Fault>,
        cpu_registered: impl FnOnce() -> bool,
    ) -> io::Result<Self> {
        let db = dir.join("cuda-guard.sqlite");
        let token = uuid::Uuid::new_v4().to_string();
        let owner = if supported {
            ownership(dir)
        } else {
            Err(Fault::Unsupported)
        };
        let claim = match &owner {
            Ok(_) => policy::claim(&db, &token).map_err(|_| Fault::Storage),
            Err(Fault::Unsupported) => Ok(policy::Claim::Disabled),
            Err(fault) => Err(*fault),
        };
        let mut state = State {
            requested: false,
            active: false,
            fault: None,
        };
        let try_cuda = match claim {
            Ok(policy::Claim::Armed) => match probe_child() {
                Ok(()) => true,
                Err(fault) => {
                    state.fault = Some(fault);
                    false
                }
            },
            Ok(policy::Claim::Recovered) => {
                state.fault = Some(Fault::Recovered);
                false
            }
            Err(fault) => {
                state.fault = Some(fault);
                false
            }
            Ok(policy::Claim::Disabled) => false,
        };
        match register_main(try_cuda) {
            Ok(()) => {
                state.active = try_cuda;
                state.requested = try_cuda;
            }
            Err(fault @ (Fault::Package | Fault::Unsupported)) if try_cuda => {
                // The pack disappeared between the probe and registration; no provider was touched.
                register_main(false).map_err(io::Error::other)?;
                state.fault = Some(fault);
            }
            Err(fault) if try_cuda && cpu_registered() => {
                state.fault = Some(fault);
            }
            Err(fault) => return Err(io::Error::other(fault)),
        }
        if claim == Ok(policy::Claim::Armed) && !state.active && policy::disable(&db).is_err() {
            // The durable claim is already non-retriable; even a read-only disk stays safe.
            state.fault = Some(Fault::Storage);
        }
        Ok(Self {
            closing: Mutex::new(false),
            owner,
            db,
            token,
            state: Mutex::new(state),
        })
    }

    fn snapshot(&self, state: State) -> Status {
        Status {
            configurable: self.owner.is_ok(),
            requested: state.requested,
            active: state.active,
            notice: state.fault.map(|fault| fault.to_string()),
        }
    }

    fn status(&self) -> Status {
        self.snapshot(
            *self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn change(&self, enable: bool) -> Status {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.requested == enable && state.fault.is_none() {
            return self.snapshot(*state);
        }
        let result = self.set_preference(enable, state.active, probe);
        if result != Err(Fault::Storage) {
            state.requested = enable && result.is_ok();
        }
        state.fault = result.err();
        let updated = *state;
        drop(state);
        self.snapshot(updated)
    }

    fn set_preference(
        &self,
        enable: bool,
        active: bool,
        verify: impl FnOnce() -> Result<(), Fault>,
    ) -> Result<(), Fault> {
        self.owner.as_ref().map_err(|fault| *fault)?;
        // Never run third-party native code unless the previous choice was durably disarmed.
        policy::disable(&self.db).map_err(|_| Fault::Storage)?;
        if enable {
            verify()?;
            // Serialize publication, not the potentially slow native probe, with app exit.
            let closing = self
                .closing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *closing {
                return Err(Fault::Process);
            }
            if active {
                policy::set(&self.db, &self.token)
            } else {
                policy::arm(&self.db)
            }
            .map_err(|_| Fault::Storage)?;
            drop(closing); // Covers publication; never release before the SQLite commit.
        }
        Ok(())
    }

    pub(crate) fn clean_exit(&self, worker_stopped: impl FnOnce() -> bool) {
        *self
            .closing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        // A probe in progress disarmed its old intent. Do not wait on a stalled driver.
        let Ok(state) = self.state.try_lock() else {
            return;
        };
        if state.requested && state.active && worker_stopped() {
            if let Err(err) = policy::clean_exit(&self.db, &self.token) {
                tracing::warn!(%err, "CUDA remains disarmed after shutdown");
            }
        }
    }
}

#[tauri::command]
pub async fn get_cuda_status(app: tauri::AppHandle) -> Result<Status, CommandError> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Control>().status())
        .await
        .map_err(|_| CommandError::new("cuda", Fault::Process.to_string()))
}

#[tauri::command]
pub async fn set_cuda_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<Status, CommandError> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Control>().change(enabled))
        .await
        .map_err(|_| CommandError::new("cuda", Fault::Process.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn testing_control(path: PathBuf, owner: fs::File) -> Control {
        Control {
            db: path,
            owner: Ok(owner),
            closing: Mutex::new(false),
            token: "session".into(),
            state: Mutex::new(State {
                requested: false,
                active: false,
                fault: None,
            }),
        }
    }

    #[test]
    fn failed_probe_leaves_disk_off_and_refuses_unwritable_storage() -> anyhow::Result<()> {
        let d = tempfile::tempdir()?;
        let ctrl = testing_control(d.path().join("guard.db"), tempfile::tempfile()?);
        policy::arm(&ctrl.db)?;
        assert_eq!(
            ctrl.set_preference(true, false, || Err(Fault::Device)),
            Err(Fault::Device)
        );
        assert_eq!(policy::claim(&ctrl.db, "next")?, policy::Claim::Disabled);
        let invalid = testing_control(d.path().to_path_buf(), tempfile::tempfile()?);
        let called = Cell::new(false);
        assert_eq!(
            invalid.set_preference(true, false, || {
                called.set(true);
                Ok(())
            }),
            Err(Fault::Storage)
        );
        assert!(!called.get());
        Ok(())
    }

    #[test]
    fn failed_second_launch_cannot_rearm_or_require_a_retry() -> anyhow::Result<()> {
        let d = tempfile::tempdir()?;
        let ctrl = testing_control(d.path().join("guard.db"), tempfile::tempfile()?);
        ctrl.set_preference(true, false, || Ok(()))?;
        assert_eq!(policy::claim(&ctrl.db, "next")?, policy::Claim::Armed);
        // The helper or host dies here with a newly broken driver.
        assert_eq!(policy::claim(&ctrl.db, "third")?, policy::Claim::Recovered);
        assert_eq!(policy::claim(&ctrl.db, "fourth")?, policy::Claim::Disabled);
        Ok(())
    }

    #[test]
    fn stalled_native_shutdown_stays_disarmed() -> anyhow::Result<()> {
        let d = tempfile::tempdir()?;
        let ctrl = testing_control(d.path().join("guard.db"), tempfile::tempfile()?);
        ctrl.set_preference(true, true, || Ok(()))?;
        {
            let mut s = ctrl
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.active = true;
            s.requested = true;
        }
        ctrl.clean_exit(|| false);
        assert_eq!(policy::claim(&ctrl.db, "later")?, policy::Claim::Recovered);
        Ok(())
    }

    #[test]
    fn cuda_manifest_cannot_escape_bundle_or_accept_missing_dlls() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let manifest = dir.path().join(CUDA_PACK);
        assert_eq!(check_pack(dir.path()), Err(Fault::Package));
        fs::write(&manifest, "ggml-cuda.dll\n")?;
        assert_eq!(check_pack(dir.path()), Err(Fault::Package));
        fs::write(dir.path().join("ggml-cuda.dll"), [])?;
        fs::write(&manifest, "ggml-cuda.dll\n../some.dll\n")?;
        assert_eq!(check_pack(dir.path()), Err(Fault::Package));
        fs::write(&manifest, "ggml-cuda.dll\nnvcuda.dll\n")?;
        assert_eq!(check_pack(dir.path()), Err(Fault::Package));
        let names = [
            "ggml-cuda.dll",
            "cudart64_13.dll",
            "cublas64_13.dll",
            "cublasLt64_13.dll",
        ];
        for file in names {
            fs::write(dir.path().join(file), [])?;
        }
        fs::write(&manifest, names.join("\n"))?;
        assert_eq!(check_pack(dir.path()), Ok(()));
        Ok(())
    }

    #[test]
    fn probe_timeout_child() {
        if std::env::var_os("MEETUP_TIMEOUT_TEST_CHILD").is_some() {
            std::thread::sleep(Duration::from_secs(8));
        }
    }

    #[test]
    fn concurrent_instance_cannot_claim_or_change_cuda() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let owner = ownership(dir.path())?;
        let ctrl = testing_control(dir.path().join("guard.db"), owner);
        let mut secondary = testing_control(dir.path().join("guard.db"), tempfile::tempfile()?);
        secondary.owner = ownership(dir.path());
        assert_eq!(secondary.owner.as_ref().err(), Some(&Fault::Secondary));
        ctrl.set_preference(true, false, || Ok(()))?;
        let called = Cell::new(false);
        assert_eq!(
            secondary.set_preference(false, false, || {
                called.set(true);
                Ok(())
            }),
            Err(Fault::Secondary)
        );
        assert!(!called.get());
        assert_eq!(policy::claim(&ctrl.db, "first")?, policy::Claim::Armed);
        drop(ctrl);
        assert!(ownership(dir.path()).is_ok());
        Ok(())
    }

    #[test]
    fn simulated_driver_crash_child() -> anyhow::Result<()> {
        if let Some(root) = std::env::var_os("MEETUP_TEST_CUDA_CRASH_DIR") {
            Control::start_with(
                Path::new(&root),
                true,
                || Ok(()),
                |cuda| {
                    if cuda {
                        std::process::exit(76);
                    }
                    Ok(())
                },
                || false,
            )?;
            anyhow::bail!("test subprocess did not enter CUDA registration");
        }
        Ok(())
    }

    #[test]
    fn process_death_during_host_registration_starts_cleanly_without_cuda() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        policy::arm(&dir.path().join("cuda-guard.sqlite"))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "cuda::tests::simulated_driver_crash_child"])
            .env("MEETUP_TEST_CUDA_CRASH_DIR", dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        assert_eq!(
            wait_probe(&mut child, Duration::from_secs(8)),
            Err(Fault::Process)
        );
        assert_eq!(child.try_wait()?.and_then(|s| s.code()), Some(76));
        let probed = Cell::new(false);
        let mode = Cell::new(None);
        let recovered = Control::start_with(
            dir.path(),
            true,
            || {
                probed.set(true);
                Ok(())
            },
            |cuda| {
                mode.set(Some(cuda));
                Ok(())
            },
            || true,
        )?;
        assert!(!probed.get());
        assert_eq!(mode.get(), Some(false));
        let snap = recovered.status();
        assert!(!snap.active && !snap.requested);
        assert!(snap.notice.is_some());
        Ok(())
    }

    #[test]
    fn closing_during_probe_does_not_publish_success() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let ctrl = testing_control(dir.path().join("guard.db"), tempfile::tempfile()?);
        assert_eq!(
            ctrl.set_preference(true, false, || {
                ctrl.clean_exit(|| true);
                Ok(())
            }),
            Err(Fault::Process)
        );
        assert_eq!(policy::claim(&ctrl.db, "future")?, policy::Claim::Disabled);
        Ok(())
    }

    #[test]
    fn hung_probe_is_terminated_and_reaped() -> anyhow::Result<()> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "cuda::tests::probe_timeout_child"])
            .env("MEETUP_TIMEOUT_TEST_CHILD", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        assert_eq!(
            wait_probe(&mut child, Duration::from_millis(150)),
            Err(Fault::Timeout)
        );
        assert!(child.try_wait()?.is_some());
        Ok(())
    }
}
