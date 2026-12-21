"""Small platform-independent tests for Windows installer boundaries."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

spec = importlib.util.spec_from_file_location("windows_package", Path(__file__).resolve().parents[1] / "scripts/package-windows.py")
package = importlib.util.module_from_spec(spec)
spec.loader.exec_module(package)


class RuntimeBoundaryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        (self.root / "lib").mkdir()
        (self.root / "bin").mkdir()
        self.write_manifest("bin")
        self.modules = package.CORE | {"ggml-cpu-x64.dll", "ggml-cpu-haswell.dll", "ggml-vulkan.dll", "ggml-cuda.dll"}
        for n in self.modules | {"nvcuda.dll", "leftover-test.dll"}:
            (self.root / "bin" / n).touch()

    def write_manifest(self, module_dir):
        (self.root / "lib/transcribe-link.json").write_text(json.dumps({
            "shared": True, "backend_dl": True, "module_dir": module_dir,
            "backends": ["cpu", "vulkan", "cuda"],
        }), encoding="utf-8")

    def test_base_and_full_use_identical_base_without_extra_modules(self):
        base = package.native_files(self.root, False)
        full = package.native_files(self.root, True)
        self.assertEqual(full.keys(), self.modules)
        self.assertEqual(base, {k: v for k, v in full.items() if k != "ggml-cuda.dll"})

    def test_manifest_cannot_escape_selected_install(self):
        self.write_manifest("..")
        with self.assertRaisesRegex(ValueError, "outside"):
            package.native_files(self.root, False)

    def test_missing_cpu_module_is_not_a_valid_package(self):
        for f in (self.root / "bin").glob("ggml-cpu*.dll"):
            f.unlink()
        with self.assertRaisesRegex(ValueError, "No CPU"):
            package.native_files(self.root, True)

    def test_gpu_dependency_allowed_only_in_its_runtime_module(self):
        resources = package.native_files(self.root, False)
        deps = {"meetup.exe": {"transcribe.dll"}, "transcribe.dll": {"ggml.dll"},
                "ggml-vulkan.dll": {"vulkan-1.dll"}}
        with patch.object(package, "read_deps", side_effect=lambda p: deps.get(p.name, set())):
            package.audit(self.root / "meetup.exe", resources, self.root)
            deps["ggml.dll"] = {"nvcuda.dll"}
            with self.assertRaisesRegex(ValueError, "eagerly imports"):
                package.audit(self.root / "meetup.exe", resources, self.root)

    def test_unavailable_cuda_payload_is_not_silently_supplied_by_host(self):
        resources = package.native_files(self.root, False)
        deps = {"meetup.exe": {"transcribe.dll"}, "transcribe.dll": {"cublas64_13.dll"}}
        with patch.object(package, "read_deps", side_effect=lambda p: deps.get(p.name, set())):
            with self.assertRaisesRegex(ValueError, "Unpackaged app dependency"):
                package.audit(self.root / "meetup.exe", resources, self.root)

    def test_portable_zip_contains_only_verified_base_and_local_mode_marker(self):
        exe = self.root / "meetup.exe"
        exe.write_bytes(b"fixture executable")
        marker = self.root / package.PORTABLE
        marker.touch()
        resources = package.native_files(self.root, False)
        path = self.root / "license.txt"
        path.write_text("test notice", encoding="utf-8")
        resources["licenses/runtime-notice.txt"] = path
        portable = package.portable_resources(exe, resources, marker)
        archive = self.root / "portable.zip"
        with patch.object(package, "verify_payload", return_value={"base": 0}) as verify:
            expected, result = package.pack_portable(archive, portable)
        self.assertEqual(result, {"base": 0})
        self.assertTrue(verify.call_args.kwargs["portable"])
        self.assertEqual(set(expected), {"meetup.exe", "README.txt", package.PORTABLE, *resources})
        with ZipFile(archive) as z:
            self.assertEqual(z.read(package.PORTABLE), b"")
            self.assertEqual(z.read("meetup.exe"), exe.read_bytes())
            self.assertEqual(z.read("licenses/runtime-notice.txt"), b"test notice")

    def test_portable_rejects_cuda_payload_and_user_data(self):
        file = self.root / "fixture"
        for name in ("ggml-cuda.dll", "licenses/NVIDIA-cuda.txt", "data/meetup.db", "../unexpected"):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, "Unexpected resource"):
                package.portable_resources(file, {name: file}, file)


if __name__ == "__main__":
    unittest.main()
