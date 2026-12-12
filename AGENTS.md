# Project Constitution & Engineering Guidelines — meetup.

## 1. High-Performance Rust Guidelines (Zero-Slop)
- **NO lazy `.clone()`**: Never use `.clone()` or `.to_owned()` just to appease the borrow checker. Restructure ownership, pass slices (`&[T]`, `&str`), or use `Cow<'_, T>` when conditional ownership is needed.
- **NO knee-jerk `Arc<Mutex<T>>`**: Do not wrap state in `Arc<Mutex<T>>` or `Rc<RefCell<T>>` unless shared mutable state across threads is strictly required. Prefer message passing (`tokio::sync::mpsc`) or clear ownership hierarchies.
- **Static over Dynamic Dispatch**: Prefer generics and `impl Trait` over `Box<dyn Trait>`. Use `enum` dispatch for closed sets of types instead of trait objects.
- **Pre-allocate Memory**: Always use `Vec::with_capacity`, `String::with_capacity`, or `HashMap::with_capacity` when collection bounds are known or estimable. Avoid intermediate `.collect::<Vec<_>>()` inside iterator chains.
- **Borrowing in Signatures**: Accept `&str` instead of `&String`, `&[T]` instead of `&Vec<T>`, and `impl AsRef<Path>` instead of `PathBuf`.
- **Zero Panics in Production**: `unwrap()`, `expect()`, `panic!()`, and `todo!()` are strictly forbidden outside of tests. Propagate errors with `?`. Use `thiserror` for domain errors and `anyhow` (with `.context()`) at command boundaries.
- **Unsafe Code**: Forbidden outside FFI boundaries. Any required FFI `unsafe` block MUST have a `// SAFETY:` comment explaining all invariants.
- **Async & Thread Discipline**: Never run synchronous file I/O, FFmpeg blocking reads, or CPU/GPU GGML inference inside `async fn` on Tokio workers. Run heavy inference on a dedicated OS worker thread (`std::thread::spawn`) communicating via channels. Never hold a `std::sync::MutexGuard` across `.await`.
- **Cargo Lints Enforcement**: Configure `[lints.clippy]` in `Cargo.toml` with `perf = "deny"`, `unwrap_used = "deny"`, `expect_used = "warn"`, `clone_on_ref_ptr = "warn"`, and `needless_pass_by_value = "warn"`.

---

## 2. UI/UX & Tauri v2 Frontend Guidelines (Calm Lowercase & Google Frosted Glass)
- **Brand Identity & Calm Lowercase Aesthetic**:
  - **App Name**: Strictly **`meetup.`** (all lowercase, ending with a single period).
  - **Period Discipline**: The trailing period `.` belongs **ONLY** to the brand wordmark `meetup.` (e.g., in the custom titlebar, window title, and about header). **NEVER** append decorative trailing periods to buttons, menu items, section headings, badges, tabs, or labels (`настройки`, `словарь терминов`, `экспорт` — NO trailing dots!).
  - **Calm Lowercase UI Chrome**: Keep all UI chrome — navigation tabs, buttons, section titles, badges, status pills, empty-state prompts, tooltips, and settings labels — in **calm lowercase** (`настройки модели`, `выбрать файл`, `извлечение аудио`, `спикер 1`). Avoid `UPPERCASE` shouting, aggressive `Title Case`, and exclamation marks.
  - **Natural Casing Exceptions (Do NOT force CSS `lowercase` globally on data)**:
    1. *Recognized transcript text* & *User Custom Vocabulary entries* MUST preserve natural sentence casing and exact technical capitalization (`Rust`, `Kubernetes`, `ClickHouse`, `Orukeet`) so exported transcripts remain professional and accurate.
    2. *Hardware/Format acronyms* where precision matters (`GGUF`, `Q8_0`, `F16`, `GPU`, `CPU`, `VRAM`, `SRT`, `VTT`, `JSON`) may retain standard technical casing or subtle muted small-caps styling, never jarring.
- **Shell & Vibrancy**: Tauri v2 with frameless/transparent native window (`transparent: true`, `decorations: false`) + `window-vibrancy` crate (`apply_acrylic` / `apply_mica` on Windows 10/11 with graceful fallback if DWM composition is disabled, `apply_vibrancy` on macOS).
- **Frontend Stack**: Svelte 5 (strictly using Runes: `$state`, `$derived`, `$effect` — NO legacy Svelte 4 stores or `export let`) + TypeScript + Tailwind CSS v4.
- **Anti-Slop Visual Rules**:
  - NO neon cyberpunk glows, purple-to-blue AI gradients, heavy black drop shadows, or thick opaque borders (`1px solid #ccc`).
  - NO full-screen blocking spinners during transcription.
  - Prioritize generous breathing room, calm contrast, quiet micro-interactions (`180ms cubic-bezier(0.2, 0, 0, 1)`), and visual comfort for long reading sessions.
  - Keep root `html, body` `background: transparent` so OS vibrancy shines through.
- **Layered Frosted Glass System**:
  - *Base Window Tint*: `bg-[#0B0E14]/75` (dark default) / `bg-[#F4F6FA]/70` (light).
  - *Primary Glass Panels (Video container, Transcript pane)*: `bg-white/[0.06] backdrop-blur-2xl backdrop-saturate-150 border border-white/10`.
  - *Floating Controls & Overlays (Titlebar controls, Playback pill, Search, STT progress pill, Modals)*: `bg-white/[0.10] backdrop-blur-3xl border border-white/15 shadow-[0_8px_32px_rgba(0,0,0,0.18)]`.
  - *Concentric Curvature*: Outer containers `rounded-3xl` (`24px`), inner cards/video `rounded-2xl` (`16px`), buttons/chips `rounded-full`. Enforce `inner_radius = outer_radius - padding`.
- **Typography & Tonal Palette**:
  - Clean sans-serif (`Plus Jakarta Sans` or `Inter`) for UI and transcript (`15px–16px`, `leading-relaxed`, `max-w-[68ch]`); `JetBrains Mono` for timestamps, `xRT` speed metrics, and quantization badges.
  - Enforce `tabular-nums` on ALL timers, timestamps (`00:14:32`), and progress counters to eliminate layout jitter.
  - Soft Google pastel accents: `#A8C7FA` (calm sky blue active), `#81C995` (completed sage), `#F28B82` (soft coral error), `#E8EAED` (soft off-white primary text — avoid harsh `#FFFFFF` glare), `#9AA0A6` (muted secondary text).
- **Media & IPC Performance**:
  - **Zero-Copy Video**: Stream local video directly to `<video>` via Tauri's asset protocol (`convertFileSrc(path)`). NEVER read video files into Rust `Vec<u8>` or Base64 over IPC.
  - **Streaming IPC**: Stream real-time transcript segments and pipeline progress via `tauri::ipc::Channel<TranscribeEvent>`.
  - **GPU Budget**: Never animate `backdrop-filter` and never stack >2 `backdrop-blur` layers directly over the active `<video>` element (critical for 2GB/4GB GPUs like RX 460).
  - **Custom Titlebar**: Use `data-tauri-drag-region` on the top header bar featuring the quiet `meetup.` wordmark on the left and subtle window minimize/maximize/close controls on the right.

---

## 3. Portable Hardware & Meetup STT Architecture
- **Universal Multi-PC GPU Strategy (Vulkan-First + Optional CUDA + CPU Fallback)**:
  - Default cross-vendor GPU acceleration MUST target **GGML Vulkan** (works portably out-of-the-box across AMD GPUs like Radeon RX 460, NVIDIA GTX/RTX, and Intel GPUs on Windows/Linux without bundling 600MB CUDA DLLs, and Metal on macOS).
  - Expose an optional Cargo feature flag `cuda` (`--features cuda`) for dedicated NVIDIA builds, while shipping `vulkan` + `cpu` enabled by default.
  - Runtime Hardware Discovery (`src-tauri/src/hardware`): Enumerate all available compute devices at startup (Vulkan discrete/integrated GPUs with device name & free/total VRAM, CUDA devices if compiled with `cuda`, and CPU logical/physical cores + AVX2 support).
  - Automatic Fallback & VRAM Guard: In `авто` mode, automatically pick the discrete GPU (Vulkan/CUDA/Metal) ONLY if available VRAM is sufficient for the selected `.gguf` file size + safety margin (`model_bytes * 1.35`); if VRAM is too low or GPU init fails, transparently fall back to multi-threaded CPU without crashing and notify the user calmly in the status pill.
- **Module Boundaries (`src-tauri/src/`)**:
  - `media`: Spawn `ffmpeg` (`-nostdin -vn -sn -dn -ar 16000 -ac 1 -f f32le pipe:1`) via `tokio::process::Command` (with `.creation_flags(0x08000000)` `CREATE_NO_WINDOW` on Windows) and stream PCM samples directly into pre-allocated `Vec<f32>`.
  - `models`: External `.gguf` folder manager (`models/` by default, user-changeable). Scan `*.gguf` headers via `BufReader` (magic `GGUF`, architecture metadata, tensor count, file size, quantization tag `Q8_0`/`F16`) without loading weights. Include background downloader with resume, SHA-256 check, and progress for Orukeet `.gguf`, Silero VAD `.gguf`, and Speaker Diarization `.gguf`.
  - `engine`: Dedicated OS worker thread running `transcribe-cpp` / GGML inference for **Orukeet** (Parakeet TDT architecture) + VAD chunking, supporting `CancellationToken`, live segment streaming, and explicit VRAM unloading on model/device switch.
  - `diarization`: Local speaker diarization (`Sortformer` GGUF / speaker embeddings) aligned to Orukeet word timestamps via maximum temporal overlap (IoU) with <400ms hysteresis smoothing.
  - `vocabulary`: Two-stage specialized meetup glossary engine for TDT models (which lack Whisper text prompts):
    1. *Decoder Phrase Boosting*: Capitalized + lowercase BPE token prefix trie for shallow-fusion hotword boosting where supported.
    2. *Fuzzy & Cross-Script Post-Processor*: Fast Rust n-gram matcher mapping phonetic/Cyrillic spoken forms to canonical terms (e.g., `Kubernetes | кубернетес, кубер`) while preserving word timestamps.
  - `storage`: Local `rusqlite` (`bundled`, `FTS5`) for meetup history, speaker names, settings, and vocabulary dictionaries.

---

## 4. Localization & Verification Loop
- **Strict Calm Russian Locale (`ru-RU`)**: Every user-facing string in UI chrome MUST be natural, idiomatic Russian styled in calm lowercase (without trailing periods!).
- **Windows-Specific Polish**: Always apply `.creation_flags(0x08000000)` (`CREATE_NO_WINDOW`) on Windows when spawning external CLI processes (`ffmpeg`, `ffprobe`).
- **Mandatory Pre-Completion Verification**:
  1. `cargo fmt --check`
  2. `cargo clippy --all-targets -- -D warnings -W clippy::pedantic -W clippy::perf`
  3. `cargo test`
  4. `pnpm check` (`svelte-check`)
  Fix all warnings and errors before reporting task completion.
