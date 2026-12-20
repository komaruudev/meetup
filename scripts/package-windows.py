"""Build Windows NSIS testers with an audited, app-local GGML runtime (Python 3.11+)."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TAURI = ROOT / "src-tauri"
# Official NVIDIA redistrib_13.5.1.json, windows-x86_64. Read only the
# redistributable runtime files and the original terms from these exact ZIPs.
REDIST = (
    ("cuda_cudart-windows-x86_64-13.5.76-archive",
     "63e35198e7eb0a07d109dd57806eeadc35df4234b18a0005e95243268a6309fa",
     ("cudart64_13.dll",)),
    ("libcublas-windows-x86_64-13.11.0.59-archive",
     "4519f1f5e6db7659b2b586cdfbdffa27a1f67366b47f62adbf31a41b8c088ee8",
     ("cublas64_13.dll", "cublasLt64_13.dll")),
)
CUDA = {n.lower() for _, _, names in REDIST for n in names} | {"ggml-cuda.dll", "nvcuda.dll"}
CRT = re.compile(r"(?:msvcp140(?:_[a-z0-9_]+)?|vcruntime140(?:_[a-z0-9_]+)?|concrt140)\.dll")
CPU = re.compile(r"ggml-cpu(?:-[a-z0-9_-]+)?\.dll")
CORE = {"transcribe.dll", "ggml.dll", "ggml-base.dll"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(args, cwd=ROOT, capture=False, **kwargs):
    return subprocess.run([os.fspath(a) for a in args], cwd=cwd, check=True,
                          capture_output=capture, **kwargs)


def output(args, cwd=ROOT):
    return run(args, cwd=cwd, capture=True, encoding="utf-8", errors="replace").stdout


def current_sys():
    meta = json.loads(output(["cargo", "metadata", "--offline", "--locked", "--format-version", "1"], TAURI))
    paths = [Path(p["manifest_path"]).parent for p in meta["packages"]
             if p["name"] == "transcribe-cpp-sys"]
    require(len(paths) == 1, "Expected exactly one transcribe-cpp-sys crate")
    return paths[0]


def native_files(prefix, include_cuda):
    manifest = json.loads((prefix / "lib/transcribe-link.json").read_text("utf-8"))
    require(manifest.get("shared") and manifest.get("backend_dl"), "Not a dynamic GGML install")
    required = {"cpu", "vulkan"} | ({"cuda"} if include_cuda else set())
    require(required <= set(manifest["backends"]), "Native prefix lacks requested backends")
    directory = (prefix / manifest["module_dir"]).resolve()
    require(directory.is_relative_to(prefix), "Module directory is outside native prefix")
    files = {f.name.lower(): f for f in directory.glob("*.dll") if f.is_file()}
    names = CORE | {"ggml-vulkan.dll"} | {n for n in files if CPU.fullmatch(n)}
    require(any(CPU.fullmatch(n) for n in names), "No CPU backend")
    if include_cuda:
        names.add("ggml-cuda.dll")
    require(names <= files.keys(), f"Missing native modules: {names - files.keys()}")
    return {files[n].name: files[n] for n in sorted(names)}


def cuda_files(archives, destination):
    resources = {}
    for stem, expected, dlls in REDIST:
        archive = archives / (stem + ".zip")
        require(digest(archive) == expected, f"NVIDIA SHA-256 mismatch: {archive}")
        with zipfile.ZipFile(archive) as z:
            members = {dll: f"{stem}/bin/x64/{dll}" for dll in dlls}
            members[f"licenses/NVIDIA-{stem.split('-')[0]}.txt"] = f"{stem}/LICENSE"
            for target, member in members.items():
                dest = destination / target
                dest.parent.mkdir(parents=True, exist_ok=True)
                with z.open(member) as src, dest.open("xb") as out:
                    shutil.copyfileobj(src, out, length=1024 * 1024)
                resources[target] = dest
    return resources


def find_crt():
    # Only use designated x64 release CRT redistributables, never System32/debug DLLs.
    tool = Path(os.environ["ProgramFiles(x86)"], "Microsoft Visual Studio/Installer/vswhere.exe")
    vs = output([tool, "-latest", "-products", "*", "-requires",
                 "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-property", "installationPath"]).strip()
    require(vs, "Install the MSVC x64 build tools (or specify --crt-dir)")
    versions = [d for d in (Path(vs) / "VC/Redist/MSVC").iterdir()
                if re.fullmatch(r"\d+(?:\.\d+)+", d.name)]
    for version in sorted(versions, key=lambda p: tuple(map(int, p.name.split("."))), reverse=True):
        dirs = list(version.glob("x64/Microsoft.VC*.CRT"))
        if len(dirs) == 1:
            return dirs[0]
    raise ValueError("No x64 MSVC release CRT redist found; specify --crt-dir")


def read_deps(path):
    with path.open("rb") as f:
        require(f.read(2) == b"MZ", f"Not a PE: {path}")
        f.seek(60)
        f.seek(int.from_bytes(f.read(4), "little"))
        require(f.read(6) == b"PE\0\0" + struct.pack("<H", 0x8664), f"Not x64: {path}")
    if tool := shutil.which("dumpbin"):
        data = output([tool, "/nologo", "/dependents", path])
        return set(re.findall(r"(?im)^\s+([\w.+-]+\.dll)\s*$", data.lower()))
    tool = shutil.which("llvm-readobj")
    require(tool, "Run from an MSVC developer prompt or install llvm-readobj")
    data = output([tool, "--coff-imports", path])
    return set(re.findall(r"(?im)^\s+name:\s+([\w.+-]+\.dll)\s*$", data.lower()))


def audit(exe, resources, crt_dir):
    """Audit the real PE graph. CUDA & Vulkan loaders must not be startup imports."""
    graph = {}
    paths = {name.lower(): source for name, source in resources.items() if name.endswith(".dll")}
    paths["meetup.exe"] = exe
    # MSVC CRT is resolved transitively from its designated redistributable path.
    pending = list(paths)
    while pending:
        name = pending.pop()
        if name in graph:
            continue
        deps = read_deps(paths[name])
        graph[name] = deps
        for dep in sorted(deps):
            if dep in paths:
                continue
            if CRT.fullmatch(dep):
                source = crt_dir / dep
                require(source.is_file(), f"Missing redistributable {dep} for {name}")
                resources[dep] = source
                paths[dep] = source
                pending.append(dep)
            elif dep in {"nvcuda.dll", "vulkan-1.dll"}:
                continue  # provided by the GPU driver, optional module path only
            elif dep.startswith(("api-ms-", "ext-ms-")):
                continue
            else:
                require(dep not in CUDA and not dep.startswith(("ggml", "transcribe")),
                        f"Unpackaged app dependency {name} -> {dep}")
                require((Path(os.environ["SystemRoot"]) / "System32" / dep).is_file(),
                        f"Unknown/unpackaged dependency {name} -> {dep}")
    require("transcribe.dll" in graph["meetup.exe"], "Not the dynamically linked meetup executable")
    for root in ("meetup.exe", *(n for n in paths if CPU.fullmatch(n))):
        pending, reachable = [root], set()
        while pending:
            n = pending.pop()
            if n not in reachable:
                reachable.add(n)
                pending.extend(graph.get(n, set()) - reachable)
        forbidden = {n for n in reachable if n in CUDA or n in {"ggml-vulkan.dll", "vulkan-1.dll"}
                     or n.startswith(("cudart", "cublas", "cudnn", "nvrtc", "nvcuda", "nvml", "nvapi"))}
        require(not forbidden, f"{root} eagerly imports optional GPU components: {forbidden}")
    return {k: sorted(v) for k, v in sorted(graph.items())}


def prepare(args, prefix, sys_dir, exe, out, full):
    resources = native_files(prefix, full)
    for name in CORE:
        require(digest(resources[name]) == digest(exe.parent / name),
                f"{name} beside the release EXE does not match the selected native prefix")
    resources.update({
        "licenses/meetup-MIT.txt": ROOT / "LICENSE",
        "licenses/transcribe-MIT.txt": sys_dir / "LICENSE",
        "licenses/transcribe-third-party.md": sys_dir / "THIRD-PARTY-LICENSES.md",
        "licenses/runtime-notice.txt": ROOT / "scripts/windows-runtime-notice.txt",
        "TESTER.txt": ROOT / "scripts/windows-tester.txt",
    })
    if full:
        resources.update(cuda_files(args.cuda_archives, out / "nvidia-redistributables"))
        manifest = out / "meetup-cuda-dlls.txt"
        manifest.write_text("\n".join(sorted(n for n in resources if n.lower() in CUDA)) + "\n", encoding="ascii")
        resources[manifest.name] = manifest
    graph = audit(exe, resources, args.crt_dir)
    (out / "imports.json").write_text(json.dumps(graph, indent=2), encoding="utf-8")
    config = {"bundle": {"active": True, "resources": {str(src.resolve()): dst for dst, src in resources.items()},
                         "windows": {"nsis": {"compression": "zlib"}}}}
    if full:
        config["bundle"]["licenseFile"] = str(resources["licenses/NVIDIA-cuda_cudart.txt"])
    else:
        config["bundle"]["windows"]["nsis"]["installerHooks"] = str(ROOT / "scripts/windows-base.nsh")
    cfg = out / "tauri-package.json"
    cfg.write_text(json.dumps(config), encoding="utf-8")
    return cfg, resources


def verify_installer(setup, expected, cuda_enabled):
    """Expand NSIS without installing. Prove the loader will see files beside the EXE."""
    seven = shutil.which("7z")
    require(seven, "Install 7-Zip to verify the generated installer")
    with tempfile.TemporaryDirectory(dir=setup.parent) as temp:
        run([seven, "x", "-y", "-bso0", "-bsp0", f"-o{temp}", setup])
        executables = list(Path(temp).rglob("meetup.exe"))
        require(len(executables) == 1, "Installer does not contain exactly one meetup.exe")
        app = executables[0].parent
        for dst, sha in expected.items():
            f = app / dst
            require(f.is_file() and digest(f) == sha, f"Installer payload mismatch: {dst}")
        require(not (app / "nvcuda.dll").exists() and not (app / "vulkan-1.dll").exists(),
                "System driver/loader unexpectedly bundled")
        if not cuda_enabled:
            require(not (app / "meetup-cuda-dlls.txt").exists()
                    and not {p.name.lower() for p in app.glob("*.dll")} & CUDA,
                    "Unexpected CUDA payload in base installer")
        # No model, profile or user data needed. The child checks the registered CPU backend.
        clean_env = dict(os.environ, PATH=str(Path(os.environ["SystemRoot"]) / "System32"))
        run([executables[0], "--meetup-probe-base"], cwd=app, env=clean_env, timeout=60)
        probe = subprocess.run([executables[0], "--meetup-probe-cuda"], cwd=app, env=clean_env,
                               timeout=60, check=False)
        expected_codes = (0, 22) if cuda_enabled else (20, 21)
        require(probe.returncode in expected_codes,
                f"Unexpected CUDA probe status {probe.returncode}; expected {expected_codes}")
        # Mutate only this disposable extraction, never the SDK or an installation.
        if cuda_enabled:
            (app / "ggml-cuda.dll").rename(app / "ggml-cuda.disabled")
            missing = subprocess.run([executables[0], "--meetup-probe-cuda"], cwd=app,
                                     env=clean_env, timeout=60, check=False)
            require(missing.returncode == 21, f"Missing CUDA module not rejected: {missing.returncode}")
        (app / "ggml-vulkan.dll").rename(app / "ggml-vulkan.disabled")
        run([executables[0], "--meetup-probe-base"], cwd=app, env=clean_env, timeout=60)
        return probe.returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--edition", choices=["base", "cuda", "both"], default="both")
    parser.add_argument("--native-prefix", type=Path, default=TAURI / "target/native-dynamic/install")
    parser.add_argument("--cuda-archives", type=Path, default=TAURI / "target/cuda-13.5.1/archives")
    parser.add_argument("--crt-dir", type=Path, help="MSVC redistributable x64/Microsoft.VC*.CRT directory")
    args = parser.parse_args()
    require(os.name == "nt", "Use a Windows x64 build host")
    if args.crt_dir is None:
        args.crt_dir = find_crt()
    prefix = args.native_prefix.resolve(strict=True)
    pnpm = shutil.which("pnpm.cmd") or shutil.which("pnpm")
    require(pnpm, "pnpm executable not found")
    manifest = json.loads((prefix / "lib/transcribe-link.json").read_text("utf-8"))
    features = ["--features", "cuda"] if "cuda" in manifest["backends"] else []
    require(args.edition == "base" or features, "CUDA package requested of a non-CUDA prefix")
    os.environ["TRANSCRIBE_DIR"] = str(prefix)
    target = Path(os.environ.get("CARGO_TARGET_DIR", TAURI / "target")).resolve()
    os.environ["CARGO_TARGET_DIR"] = str(target)
    run([pnpm, "tauri", "build", "--no-bundle", "--ci", *features])
    exe = target / "release/meetup.exe"
    native_src = current_sys()
    parent = TAURI / "target/windows-tester"
    parent.mkdir(parents=True, exist_ok=True)
    delivery = Path(tempfile.mkdtemp(prefix="build-", dir=parent))
    for edition in (["base", "cuda"] if args.edition == "both" else [args.edition]):
        out = delivery / edition
        out.mkdir()
        cfg, files = prepare(args, prefix, native_src, exe, out, edition == "cuda")
        run([pnpm, "tauri", "bundle", "--ci", "--bundles", "nsis", "--no-binary-patching",
             "--config", cfg, *features])
        candidates = list((target / "release/bundle/nsis").glob("*_x64-setup.exe"))
        require(len(candidates) == 1, f"Expected one NSIS setup, found: {candidates}")
        setup = out / f"meetup-windows-x64-{edition}-setup.exe"
        shutil.copyfile(candidates[0], setup)
        sha = digest(setup)
        (out / "SHA256SUMS.txt").write_text(f"{sha}  {setup.name}\n", encoding="ascii")
        expected = {dst: digest(src) for dst, src in {"meetup.exe": exe, **files}.items()}
        status = verify_installer(setup, expected, edition == "cuda")
        (out / "probe-result.json").write_text(json.dumps({"base": 0, "cuda": status, "cpu_without_gpu_modules": 0,
                                                         "missing_cuda_module": 21 if edition == "cuda" else None}), encoding="ascii")
        shutil.copyfile(ROOT / "scripts/windows-tester.txt", out / "TESTER.txt")
        (out / "payload-sha256.json").write_text(json.dumps(expected, indent=2), encoding="utf-8")
        print(f"{sha}  {setup}", flush=True)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f"Packaging failed: {error}")
