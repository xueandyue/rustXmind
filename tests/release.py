"""Run from the repository root. Only --packages executes a built installer."""
import argparse
import hashlib
import os
import uuid
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
import zipfile

NATIVE = False
ROOT = Path(__file__).resolve().parents[1]
MANIFEST = (ROOT / "scripts/source-files.txt").read_text(encoding="utf8").splitlines()
VERSION = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
SETUP = f"RustXmind-{VERSION}-Setup-x64.exe"
PORTABLE = f"RustXmind-{VERSION}-Windows-x64-Portable.zip"


def notices(root):
    doc = root / "THIRD_PARTY_NOTICES.md"
    links = re.findall(r"\]\(([^)]+)\)", doc.read_text(encoding="utf8"))
    if "vendor/PATCHES.md" not in links or "THIRD_PARTY_LICENSES.txt" not in links:
        raise AssertionError("Missing third-party notice links")
    for path in ["LICENSE", doc.name, *links]:
        if (root / path).read_bytes() != (ROOT / path).read_bytes():
            raise AssertionError(f"Incorrect license resource: {path}")


def package_readmes(root):
    for name in ("README.md", "README.zh-CN.md"):
        doc = root / name
        if doc.read_bytes() != (ROOT / "installer/package" / name).read_bytes():
            raise AssertionError(f"Wrong package guide: {doc}")
        for link in re.findall(r"\]\(([^)]+)\)", doc.read_text(encoding="utf8")):
            target = (root / link).resolve()
            if not target.is_relative_to(root.resolve()) or not target.is_file():
                raise AssertionError(f"Broken offline link in {doc}: {link}")


def powershell(root, name, *args):
    subprocess.run(["pwsh", "-NoProfile", "-File", root / "scripts" / name, *args],
                   cwd=root, check=True, timeout=90)


def compile_helper(folder, native=False, production=False):
    output = folder / ("Production.exe" if production else "Test.exe")
    compiler = Path(os.environ["WINDIR"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    args = [compiler, "/nologo", "/codepage:65001", "/platform:x64", f"/out:{output}",
            ROOT / "installer/InstallTransaction.cs"]
    if production:
        args.insert(1, "/target:winexe")
    elif native:
        args.insert(1, "/define:TESTING")
    else:
        args.insert(1, "/define:TESTING;FILE_REGISTRY")
        args.append(ROOT / "tests/RegistryFixture.cs")
    subprocess.run(args, check=True, timeout=60)
    return output


def snapshot(folder):
    return {p.relative_to(folder): (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).digest())
            for p in folder.rglob("*") if p.is_file()}


class TransactionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.build = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.build.cleanup)
        cls.helper = compile_helper(Path(cls.build.name), NATIVE)
        cls.production = compile_helper(Path(cls.build.name), production=True)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.root = self.base / ("test-" + uuid.uuid4().hex)
        self.root.mkdir()
        self.stage = self.base / "payload"
        self.marker = self.root / "RustXmind-docs/.owner"
        self.binary = self.root / "rust-xmind.exe"
        self.mode = "portable"
        self.generation = 0
        self.keys = [r"Software\RustXmind-Test-" + self.root.name + suffix
                     for suffix in ("-App", "-Uninstall")]
        if NATIVE:
            self.addCleanup(self.clear_test_keys)

    def clear_test_keys(self):
        import winreg
        for key in self.keys:
            try:
                winreg.DeleteKeyEx(winreg.HKEY_CURRENT_USER, key, winreg.KEY_WOW64_64KEY)
            except FileNotFoundError:
                pass

    def registry(self):
        if not NATIVE:
            folder = self.base / "registry"
            return {p.relative_to(folder): p.read_bytes() for p in folder.rglob("*") if p.is_file()}
        import winreg
        result = {}
        for path in self.keys:
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0,
                                    winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as key:
                    result[path] = sorted(winreg.EnumValue(key, i)
                                          for i in range(winreg.QueryInfoKey(key)[1]))
            except FileNotFoundError:
                pass
        return result

    def execute(self, action="install", expected=0, production=False):
        if action == "install":
            self.generation += 1
            self.stage = self.base / ("staging " + str(self.generation))
            for name in ["rust-xmind.exe", "Uninstall.exe", "portable.flag", "@desktop.lnk",
                         "@menu.lnk", "@uninstall.lnk", "RustXmind-docs/README.md",
                         "RustXmind-docs/README.zh-CN.md", "RustXmind-docs/LICENSE",
                         "RustXmind-docs/THIRD_PARTY_NOTICES.md", "RustXmind-docs/THIRD_PARTY_LICENSES.txt",
                         "RustXmind-docs/vendor/PATCHES.md"]:
                p = self.stage / name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_bytes(f"{name} {self.generation}".encode())
        result = subprocess.run([self.production if production else self.helper, action,
                                 self.root, self.stage, str(self.generation), self.mode],
                                capture_output=True, timeout=60,
                                env=dict(os.environ, RX_TEST_HKCU=str(self.base / "registry")))
        self.assertEqual(result.returncode, expected, result.stderr)

    def test_install_record_committed_last(self):
        fault = self.root / "fail-upgrade"
        fault.touch()
        self.execute(expected=2)
        self.assertFalse(self.marker.exists())
        self.assertFalse(self.binary.exists())
        fault.unlink()
        self.execute()
        self.assertIn(hashlib.sha256(self.binary.read_bytes()).hexdigest().upper(),
                      self.marker.read_text(encoding="utf8"))

    def test_installer_guards_ownership(self):
        docs = self.marker.parent
        docs.mkdir()
        self.marker.write_bytes(b"RustXmind-install-v2")
        self.binary.write_bytes(b"other")
        original = snapshot(self.root)
        self.execute(expected=2, production=True)
        self.execute("remove", 2, production=True)
        self.assertEqual(snapshot(self.root), original)

    def test_upgrade_rollback_retains_original_install(self):
        self.execute()
        installed = snapshot(self.root)
        with self.binary.open("rb"):
            self.execute(expected=2, production=True)
        self.assertEqual(snapshot(self.root), installed)
        fault = self.root / "fail-upgrade"
        fault.touch()
        original = snapshot(self.root)
        self.execute(expected=2)
        self.assertEqual(snapshot(self.root), original)
        fault.unlink()
        self.execute()

    def test_uninstall_recovers_before_unregistering(self):
        self.execute()
        installed = snapshot(self.root)
        with (self.marker.parent / "vendor/PATCHES.md").open("rb"):
            self.execute("remove", 2, production=True)
        self.assertEqual(snapshot(self.root), installed)
        fault = self.root / "fail-removal"
        fault.touch()
        original = snapshot(self.root)
        self.execute("remove", 2)
        self.assertEqual(snapshot(self.root), original)
        fault.unlink()
        self.execute("remove")

    def test_conflicting_restore_keeps_original_backup(self):
        self.execute()
        original = self.binary.read_bytes()
        (self.root / "fail-conflict").touch()
        self.execute(expected=3)
        backup = self.root / ".rustxmind-rollback/rust-xmind.exe"
        self.assertEqual(backup.read_bytes(), original)
        self.assertEqual(self.binary.read_bytes(), b"foreign replacement")
        self.execute("cleanup", 3)
        self.assertEqual(backup.read_bytes(), original)

    def test_same_size_same_timestamp_substitution_is_rejected(self):
        self.execute(production=True)
        original = self.binary.stat()
        self.binary.write_bytes(b"x" * original.st_size)
        os.utime(self.binary, ns=(original.st_atime_ns, original.st_mtime_ns))
        self.assertEqual(self.binary.stat().st_mtime_ns, original.st_mtime_ns)
        before = snapshot(self.root)
        self.execute(expected=2, production=True)
        self.execute("remove", 2, production=True)
        self.assertEqual(snapshot(self.root), before)

    def set_test_value(self, name, value):
        # Both backends use per-test keys, never the application's live uninstall key.
        path = self.keys[1]
        if NATIVE:
            import winreg
            with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, path, 0,
                                    winreg.KEY_WRITE | winreg.KEY_WOW64_64KEY) as key:
                winreg.SetValueEx(key, name, 0, winreg.REG_SZ, value)
        else:
            folder = self.base / "registry" / path
            folder.mkdir(parents=True, exist_ok=True)
            (folder / name).write_text("1:" + value, encoding="utf8")

    def test_registry_requires_ownership_and_preserves_foreign_values(self):
        self.mode = "normal"
        self.set_test_value("UninstallString", "other application")
        foreign = self.registry()
        self.execute(expected=2)
        self.assertEqual(self.registry(), foreign)
        self.assertFalse(self.binary.exists())
        self.set_test_value("InstallLocation", str(self.root))
        same_location = self.registry()
        self.execute(expected=2)
        self.assertEqual(self.registry(), same_location)
        if NATIVE:
            self.clear_test_keys()
        else:
            for name in ("UninstallString", "InstallLocation"):
                (self.base / "registry" / self.keys[1] / name).unlink()
        self.execute()
        self.set_test_value("UninstallString", "other application")
        settings = self.registry()
        files = snapshot(self.root)
        self.execute(expected=2)
        self.assertEqual(self.registry(), settings)
        self.assertEqual(snapshot(self.root), files)
        self.execute("remove", 2)
        self.assertEqual(self.registry(), settings)
        self.assertEqual(snapshot(self.root), files)
        self.set_test_value("UninstallString", f'"{self.root / "Uninstall.exe"}"')
        self.set_test_value("PersonalSetting", "keep")
        self.execute("remove")
        self.assertTrue(self.registry())
        self.execute()

    def test_conflicting_registration_preserves_install_until_repaired(self):
        self.mode = "desktop"
        self.execute()
        command = f'"{self.root / "Uninstall.exe"}"'
        for name, changed, original in [
            ("DisplayVersion", "0.0.0", str(self.generation)),
            ("QuietUninstallString", command + " /s", command + " /S"),
        ]:
            with self.subTest(name=name):
                self.set_test_value(name, changed)
                files, settings = snapshot(self.root), self.registry()
                self.execute("remove", 2)
                self.assertEqual(snapshot(self.root), files)
                self.assertEqual(self.registry(), settings)
                self.set_test_value(name, original)
        self.execute("remove")
        self.assertFalse(self.registry())
        self.execute()

    def test_registry_value_path_case_does_not_leave_orphans(self):
        self.mode = "normal"
        self.execute()
        directory = str(self.root).upper()
        self.set_test_value("InstallLocation", directory)
        self.set_test_value("DisplayIcon", directory + r"\RUST-XMIND.EXE")
        self.set_test_value("QuietUninstallString", f'"{directory}\\UNINSTALL.EXE" /S')
        self.execute("remove")
        self.assertFalse(self.registry())
        self.execute()

    def test_reinstall_reuses_docs_without_overwriting_personal_files(self):
        self.execute(production=True)
        docs = self.marker.parent
        personal = [docs / "personal.txt", docs / "vendor/notes.txt"]
        for path in personal:
            path.write_bytes(b"keep")
        self.execute("remove", production=True)
        conflict = docs / "vendor/PATCHES.md"
        conflict.write_bytes(b"private")
        files = snapshot(self.root)
        self.execute(expected=2, production=True)
        self.assertEqual(snapshot(self.root), files)
        conflict.unlink()
        self.execute(production=True)
        self.assertTrue(self.marker.is_file())
        self.execute("remove", production=True)
        for path in personal:
            self.assertEqual(path.read_bytes(), b"keep")

    def test_missing_registry_owner_stops_removal_before_file_changes(self):
        self.mode = "desktop"
        self.execute()
        path = self.keys[1]
        name = "RustXmindOwner"
        if NATIVE:
            import winreg
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0,
                                winreg.KEY_READ | winreg.KEY_WRITE | winreg.KEY_WOW64_64KEY) as key:
                owner = winreg.QueryValueEx(key, name)[0]
                winreg.DeleteValue(key, name)
        else:
            record = self.base / "registry" / path / name
            owner = record.read_text(encoding="utf8").split(":", 1)[1]
            record.unlink()
        files, settings = snapshot(self.root), self.registry()
        self.execute("remove", 2)
        self.assertEqual(snapshot(self.root), files)
        self.assertEqual(self.registry(), settings)
        self.set_test_value(name, owner)
        self.execute("remove")
        self.assertFalse(self.registry())
        self.execute()

    def test_registry_paths_survive_case_only_upgrade_and_removal(self):
        self.mode = "desktop"
        self.execute()
        original = self.root
        self.root = original.with_name(original.name.upper())
        self.execute()
        self.assertEqual(self.binary.read_bytes(), (self.stage / "rust-xmind.exe").read_bytes())
        self.root = original
        self.execute("remove")
        self.assertFalse(self.registry())
        self.assertFalse(self.binary.exists())
        self.execute()

    def test_readonly_shortcuts_are_preserved(self):
        self.mode = "desktop"
        self.execute()
        links = list(self.root.glob("test-*/*.lnk"))
        self.assertEqual(len(links), 3)
        originals = {link: link.read_bytes() for link in links}
        try:
            for link in links:
                link.chmod(stat.S_IREAD)
            self.execute()
            self.execute("remove")
            self.assertFalse(self.registry())
            self.assertFalse(self.binary.exists())
            for link in links:
                self.assertEqual(link.read_bytes(), originals[link])
                self.assertTrue(link.stat().st_file_attributes & stat.FILE_ATTRIBUTE_READONLY)
        finally:
            for link in links:
                if link.exists():
                    link.chmod(stat.S_IWRITE)

    def test_optional_shortcuts_can_be_missing_or_personalized(self):
        self.mode = "desktop"
        self.execute()
        desktop = self.root / "test-desktop/RustXmind.lnk"
        menu = self.root / "test-menu/RustXmind.lnk"
        desktop.unlink()
        menu.write_bytes(b"custom shortcut")
        self.execute()
        self.assertTrue(desktop.exists())
        self.assertEqual(menu.read_bytes(), b"custom shortcut")
        desktop.write_bytes(b"custom desktop")
        self.execute()
        self.assertEqual(desktop.read_bytes(), b"custom desktop")
        (self.root / "test-menu/卸载.lnk").unlink()
        self.execute("remove")
        self.assertEqual(menu.read_bytes(), b"custom shortcut")
        self.assertEqual(desktop.read_bytes(), b"custom desktop")
        self.assertFalse(self.binary.exists())
        self.assertFalse(self.registry())

    def test_readonly_receipt_is_removed_only_after_validation(self):
        self.execute()
        fault = self.root / "fail-cleanup"
        fault.touch()
        self.execute(expected=4)
        fault.unlink()
        folder = self.root / ".rustxmind-cleanup"
        receipt = folder / "cleanup.txt"
        receipt.chmod(stat.S_IREAD)
        unknown = folder / "unrelated.txt"
        unknown.touch()
        files = snapshot(folder)
        self.execute("cleanup", 5, production=True)
        self.assertEqual(snapshot(folder), files)
        self.assertTrue(receipt.stat().st_file_attributes & stat.FILE_ATTRIBUTE_READONLY)
        unknown.unlink()
        self.execute("cleanup", production=True)
        self.assertFalse(folder.exists())
        self.execute(production=True)

    def test_readonly_backup_does_not_block_cleanup_retry(self):
        self.execute(production=True)
        license_file = self.marker.parent / "LICENSE"
        license_file.chmod(stat.S_IREAD)
        try:
            self.execute("remove", 2, production=True)
            self.assertTrue(license_file.stat().st_file_attributes & stat.FILE_ATTRIBUTE_READONLY)
            self.assertFalse((self.root / ".rustxmind-cleanup").exists())
        finally:
            if license_file.exists():
                license_file.chmod(stat.S_IWRITE)
        # A failed cleanup left by an older version must also be retryable.
        fault = self.root / "fail-cleanup"
        fault.touch()
        self.execute(expected=4)
        fault.unlink()
        folder = self.root / ".rustxmind-cleanup"
        remaining = next(p for p in folder.iterdir() if p.name != "cleanup.txt")
        remaining.chmod(stat.S_IREAD)
        self.execute("cleanup", production=True)
        self.assertFalse(folder.exists())
        self.execute("remove", production=True)
        self.assertFalse(self.binary.exists())

    def test_registration_and_shortcuts_roll_back(self):
        self.mode = "desktop"
        fault = self.root / "fail-registration"
        fault.touch()
        self.execute(expected=2)
        self.assertFalse(self.registry())
        self.assertEqual(set(snapshot(self.root)), {Path("fail-registration")})
        fault.unlink()
        self.execute()
        self.assertTrue(self.registry())
        self.assertTrue((self.root / "test-desktop/RustXmind.lnk").exists())
        fault.touch()
        files, settings = snapshot(self.root), self.registry()
        for action in ("install", "remove"):
            self.execute(action, 2)
            self.assertEqual(snapshot(self.root), files)
            self.assertEqual(self.registry(), settings)
        fault.unlink()
        self.execute("remove")
        self.assertFalse(self.registry())

    def test_menu_junction_is_never_followed_or_removed(self):
        self.mode = "desktop"
        self.execute()
        menu = self.root / "test-menu"
        menu.rename(self.base / "original-menu")
        personal = self.base / "personal"
        personal.mkdir()
        (personal / "notes.txt").write_bytes(b"keep")
        subprocess.run(["pwsh", "-NoProfile", "-Command",
                        "$ErrorActionPreference='Stop'; New-Item -ItemType Junction "
                        "-Path $env:LINK -Target $env:DEST | Out-Null"],
                       env=dict(os.environ, LINK=str(menu), DEST=str(personal)), check=True, timeout=30)
        original = snapshot(personal)
        try:
            for action in ("install", "remove"):
                self.execute(action)
                self.assertTrue(menu.samefile(personal))
                self.assertEqual(snapshot(personal), original)
            self.assertFalse(self.registry())
        finally:
            if menu.is_dir() and menu.samefile(personal):
                menu.rmdir()

    def test_empty_cleanup_directory_survives_install_retry_and_removal(self):
        folder = self.root / ".rustxmind-cleanup"
        folder.mkdir()
        identity = folder.stat().st_ino
        self.execute("cleanup", production=True)
        self.assertEqual(folder.stat().st_ino, identity)
        self.execute()
        fault = self.root / "fail-cleanup"
        fault.touch()
        self.execute(expected=4)
        fault.unlink()
        self.assertTrue((self.root / ".rustxmind-rollback/cleanup.txt").is_file())
        self.execute("cleanup", production=True)
        self.assertFalse((self.root / ".rustxmind-rollback").exists())
        self.execute("remove", production=True)
        self.assertEqual(folder.stat().st_ino, identity)
        self.assertEqual(list(folder.iterdir()), [])
        (folder / "private.txt").write_bytes(b"keep")
        self.execute(expected=5, production=True)
        self.assertEqual((folder / "private.txt").read_bytes(), b"keep")

    def test_reserved_file_conflicts_stop_before_commit(self):
        self.mode = "desktop"
        for name in (".rustxmind-cleanup", ".rustxmind-rollback"):
            conflict = self.root / name
            conflict.write_bytes(b"personal")
            files = snapshot(self.root)
            self.execute(expected=2)
            self.assertEqual(snapshot(self.root), files)
            self.assertFalse(self.registry())
            conflict.unlink()
            self.execute()
            conflict.write_bytes(b"personal")
            files, settings = snapshot(self.root), self.registry()
            for action in ("install", "remove", "cleanup"):
                self.execute(action, 2)
                self.assertEqual(snapshot(self.root), files)
                self.assertEqual(self.registry(), settings)
            conflict.unlink()
            self.execute("remove")

    def test_directory_ownership_survives_upgrade(self):
        docs = self.marker.parent
        vendor = docs / "vendor"
        for existing in (self.root, docs, vendor):
            existing.mkdir(exist_ok=True)
            self.execute(production=True)
            self.execute(production=True)
            self.execute("remove", production=True)
            self.assertTrue(existing.is_dir())
            self.assertEqual(list(existing.iterdir()), [])
        vendor.rmdir()
        docs.rmdir()
        self.root.rmdir()
        self.execute(production=True)
        self.execute("remove", production=True)
        self.assertFalse(self.root.exists())

    def test_legacy_v3_without_directory_records_preserves_folders(self):
        self.execute(production=True)
        self.marker.write_bytes(self.marker.read_bytes().split(b"directories=")[0])
        self.execute(production=True)
        self.execute("remove", production=True)
        self.assertTrue((self.marker.parent / "vendor").is_dir())

    def test_cleanup_failure_is_reported_and_retryable(self):
        self.execute()
        fault = self.root / "fail-cleanup"
        fault.touch()
        self.execute(expected=4)
        self.assertTrue((self.root / ".rustxmind-cleanup/cleanup.txt").is_file())
        committed = self.binary.read_bytes()
        self.execute("cleanup", 5)
        fault.unlink()
        self.execute("cleanup")
        self.assertFalse((self.root / ".rustxmind-cleanup").exists())
        self.assertEqual(self.binary.read_bytes(), committed)
        rename = self.root / "fail-rename"
        rename.touch()
        self.execute(expected=4)
        rename.unlink()
        self.execute("cleanup")
        self.assertFalse((self.root / ".rustxmind-rollback").exists())
        self.execute()
        fault.touch()
        self.execute("remove", 4)
        fault.unlink()
        self.execute("cleanup")
        self.assertFalse(self.binary.exists())
        self.assertFalse((self.root / ".rustxmind-cleanup").exists())
        self.execute()
        self.assertTrue(self.marker.exists())


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.repo = self.base / "source tree"

    def fixture(self):
        for entry in MANIFEST:
            dest = self.repo / entry
            dest.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(ROOT / entry, dest)
        (self.repo / "dist").mkdir()
        (self.repo / "dist/rust-xmind.exe").write_bytes(b"test only")

        (self.base / SETUP).write_bytes(b"test installer")
        self.checksum = self.base / (SETUP + ".sha256")
        self.digest = hashlib.sha256((self.base / SETUP).read_bytes()).hexdigest()
        app_hash = hashlib.sha256((self.repo / "dist/rust-xmind.exe").read_bytes()).hexdigest()
        (self.repo / "dist/release.sha256").write_text(f"{app_hash} {self.digest}\n", encoding="ascii")
        self.checksum.write_bytes(f"{self.digest}  {SETUP}\r\n".encode())

    def installer_fixture(self):
        self.fixture()
        # Stub Cargo and NSIS, keeping the script's actual directory changes and hashing.
        cargo = self.repo / "cargo.ps1"
        cargo.write_text("exit 0\n", encoding="utf8")
        nsis = self.repo / "nsis.ps1"
        nsis.write_text(
            "$out = $args[1].Substring('/DOUTPUT_FILE='.Length)\n"
            "Set-Content -LiteralPath $out -Value 'new installer' -NoNewline -Encoding ascii\n"
            "exit 0\n", encoding="utf8")
        target = self.repo / "target"
        (target / "release").mkdir(parents=True)
        shutil.copyfile(Path(os.environ["WINDIR"]) / "System32/where.exe",
                        target / "release/rust-xmind.exe")
        folder = self.repo / "release output"
        folder.mkdir()
        output = folder / SETUP
        output.write_bytes(b"stale installer")
        def build():
            return subprocess.run(["pwsh", "-NoProfile", "-File", self.repo / "scripts/build_installer.ps1",
                                   "-CargoPath", cargo, "-NsisPath", "./nsis.ps1", "-OutputDirectory", "./release output"],
                                  cwd=self.repo, env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
                                  capture_output=True, timeout=90)
        return output, build

    def test_relative_installer_output_and_checksum_use_same_directory(self):
        output, build = self.installer_fixture()
        folder = output.parent
        build().check_returncode()
        self.assertEqual(output.read_bytes(), b"new installer")
        digest = hashlib.sha256(output.read_bytes()).hexdigest()
        self.assertEqual((folder / (SETUP + ".sha256")).read_text().strip(), f"{digest}  {SETUP}")
        self.assertFalse((self.repo / "installer" / folder.name).exists())

    def test_installer_build_failure_preserves_previous_pair(self):
        output, build = self.installer_fixture()
        checksum = output.with_suffix(".exe.sha256")
        checksum.write_text(f"{hashlib.sha256(output.read_bytes()).hexdigest()}  {SETUP}\n", encoding="ascii")
        original = snapshot(output.parent)
        nsis = self.repo / "nsis.ps1"
        success = nsis.read_text(encoding="utf8")
        nsis.write_text(success.replace("exit 0", "exit 1"), encoding="utf8")
        self.assertNotEqual(build().returncode, 0)
        self.assertEqual(snapshot(output.parent), original)
        nsis.write_text(success, encoding="utf8")
        with checksum.open("rb"):
            self.assertNotEqual(build().returncode, 0)
        self.assertEqual(snapshot(output.parent), original)
        build().check_returncode()
        self.assertEqual(output.read_bytes(), b"new installer")
        self.assertEqual(checksum.read_text().strip(), f"{hashlib.sha256(output.read_bytes()).hexdigest()}  {SETUP}")
        self.assertEqual(set(output.parent.iterdir()), {output, checksum})

    def test_failed_build_preserves_application_and_rejects_mixed_package(self):
        output, build = self.installer_fixture()
        build().check_returncode()
        dist = self.repo / "dist"
        before = snapshot(dist), snapshot(output.parent)
        with (self.repo / "target/release/rust-xmind.exe").open("ab") as binary:
            binary.write(b"next build")
        nsis = self.repo / "nsis.ps1"
        success = nsis.read_text(encoding="utf8")
        nsis.write_text(success.replace("exit 0", "exit 1"), encoding="utf8")
        self.assertNotEqual(build().returncode, 0)
        self.assertEqual((snapshot(dist), snapshot(output.parent)), before)
        nsis.write_text(success, encoding="utf8")
        with (dist / "release.sha256").open("rb"):
            self.assertNotEqual(build().returncode, 0)
        self.assertEqual((snapshot(dist), snapshot(output.parent)), before)
        for item in output.parent.iterdir():
            shutil.copyfile(item, self.base / item.name)
        archive = self.base / "verified.zip"
        args = ("package.ps1", "-OutputPath", archive)
        powershell(self.repo, *args)
        good = archive.read_bytes()
        (dist / "rust-xmind.exe").write_bytes(b"different build")
        self.assertIn(b"same build", self.expect_failure(*args))
        self.assertEqual(archive.read_bytes(), good)

    def test_source_archive_recovers_from_write_failure(self):
        self.fixture()
        output = self.base / "release.zip"
        args = ("package.ps1", "-OutputPath", output)
        powershell(self.repo, *args)
        original = output.read_bytes()
        # The locked input passes metadata checks but fails after ZIP creation.
        lock = """$ErrorActionPreference='Stop'
$h=[IO.File]::Open((Join-Path $PWD 'LICENSE'),'Open','Read','None')
try { ./scripts/package.ps1 -OutputPath (Join-Path (Split-Path $PWD) 'release.zip') }
finally { $h.Dispose() }"""
        result = subprocess.run(["pwsh", "-NoProfile", "-Command", lock], cwd=self.repo,
                                timeout=90, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"LICENSE", result.stderr)
        self.assertEqual(output.read_bytes(), original)
        self.assertFalse(list(self.base.glob("release.zip.*")))
        powershell(self.repo, *args)
        with zipfile.ZipFile(output) as archive:
            self.assertIsNone(archive.testzip())

    def test_installer_checksum_bound_to_packaged_bytes(self):
        self.fixture()
        output = self.base / "release.zip"
        args = ("package.ps1", "-OutputPath", output)
        powershell(self.repo, *args)
        original = output.read_bytes()
        with zipfile.ZipFile(output) as archive:
            digest = hashlib.sha256(archive.read(SETUP)).hexdigest()
            self.assertEqual(archive.read(self.checksum.name).decode().strip(), f"{digest}  {SETUP}")
        for line in [f"{self.digest}  other.exe", "invalid", f"{self.digest}  {SETUP}\nextra",
                     f"{'0' * 64}  {SETUP}"]:
            with self.subTest(line=line):
                self.checksum.write_bytes(line.encode())
                self.expect_failure(*args)
                self.assertEqual(output.read_bytes(), original)

    def test_archive_includes_only_reviewed_files(self):
        self.fixture()
        for path in ["docs/personal.tmp", "examples/private.xmind", "docs/.env",
                     "tests/sample.zip", "dist/unrelated.exe"]:
            (self.repo / path).write_bytes(b"private")
        output = self.base / "package.zip"
        powershell(self.repo, "package.ps1", "-OutputPath", output)
        with zipfile.ZipFile(output) as archive:
            expected = {"rustXmind/" + p for p in MANIFEST}
            expected.update([SETUP, SETUP + ".sha256", "rustXmind/dist/rust-xmind.exe"])
            self.assertEqual(set(archive.namelist()), expected)
            self.assertEqual(len(archive.namelist()), len(expected))
            self.assertIn("rustXmind/examples/quick-start.xmind", expected)
            archive.extractall(self.base / "expanded")
        notices(self.base / "expanded/rustXmind")

    def expect_failure(self, name, *args):
        result = subprocess.run(["pwsh", "-NoProfile", "-File", self.repo / "scripts" / name, *args],
                                cwd=self.repo, capture_output=True, timeout=90)
        self.assertNotEqual(result.returncode, 0)
        return result.stderr

    def test_rejects_unreviewed_public_content(self):
        self.fixture()
        output = self.base / "previous.zip"
        output.write_bytes(b"previous")
        for path in ["examples/quick-start.xmind", "docs/screenshots/demo.png"]:
            with self.subTest(path=path):
                asset = self.repo / path
                original = asset.read_bytes()
                if asset.suffix == ".xmind":
                    with zipfile.ZipFile(asset, "a") as archive:
                        archive.writestr("attachments/private.txt", b"personal")
                else:
                    asset.write_bytes(original + b"personal")
                error = self.expect_failure("package.ps1", "-OutputPath", output)
                self.assertIn(b"Unreviewed public asset", error)
                self.assertEqual(output.read_bytes(), b"previous")
                asset.write_bytes(original)

    def test_portable_retry_preserves_last_good_archive(self):
        self.fixture()
        folder = self.base / "release"
        args = ("build_portable.ps1", "-OutputDirectory", folder)
        patch = self.repo / "vendor/PATCHES.md"
        output = folder / PORTABLE
        for previous in (False, True):
            saved = output.read_bytes() if previous else None
            patch.unlink()
            self.expect_failure(*args)
            self.assertEqual(list(folder.iterdir()), [output] if previous else [])
            if previous:
                self.assertEqual(output.read_bytes(), saved)
            shutil.copyfile(ROOT / "vendor/PATCHES.md", patch)
            powershell(self.repo, *args)
            with zipfile.ZipFile(output) as archive:
                self.assertIsNone(archive.testzip())
                self.assertEqual(archive.read("vendor/PATCHES.md"), patch.read_bytes())

    def test_main_component_required_for_shortcut(self):
        script = (ROOT / "installer/setup.nsi").read_text(encoding="utf-8-sig")
        self.assertRegex(script, r'Section "RustXmind" SEC_APP\s+SectionIn RO\b')
        shortcut = script.split(" SEC_DESKTOP\n")[1].split("SectionEnd")[0]
        self.assertLess(shortcut.index(r'IfFileExists "${STAGE}\rust-xmind.exe"'),
                        shortcut.index("CreateShortcut"))
        self.assertIn('StrCpy $Mode "desktop"', shortcut)

    def test_draft_requires_all_quality_jobs(self):
        workflow = (ROOT / ".github/workflows/desktop.yml").read_text(encoding="utf8")
        quality = (ROOT / ".github/workflows/quality.yml").read_text(encoding="utf8")
        self.assertIn("quality:\n    uses: ./.github/workflows/quality.yml", workflow)
        release = workflow.split("\n  release:\n")[1]
        self.assertIn("needs: [quality, windows, macos]", release)
        self.assertNotIn("always()", release)
        self.assertIn("on: workflow_call", quality)
        for cmd in ["cargo fmt", "cargo clippy", "cargo audit", "scripts/notices.py --check"]:
            self.assertIn(cmd, quality)
        self.assertNotIn("continue-on-error: true", quality)

    def windows_document_folders(self):
        self.fixture()
        powershell(self.repo, "build_portable.ps1", "-OutputDirectory", self.base)
        with zipfile.ZipFile(self.base / PORTABLE) as archive:
            archive.extractall(self.base / "portable")
        nsis = (ROOT / "installer/setup.nsi").read_text(encoding="utf-8-sig")
        # Follow NSIS output-directory changes even with error checks between instructions.
        installed = self.base / "installed"
        for line in nsis.split('Section "RustXmind"')[1].split("SectionEnd")[0].splitlines():
            line = line.strip()
            if line.startswith('SetOutPath "'):
                directory = line.split('"')[1].replace("${STAGE}", ".").replace("$INSTDIR", ".")
                target = installed / directory.replace("\\", "/")
                self.assertTrue(target.resolve().is_relative_to(installed.resolve()))
                target.mkdir(parents=True, exist_ok=True)
            elif line.startswith('File "..\\'):
                path = line.split('"')[1][3:].replace("\\", "/")
                shutil.copyfile(self.repo / path, target / Path(path).name)
        return self.base / "portable", installed / "RustXmind-docs"

    def test_notice_links_in_packages(self):
        for folder in self.windows_document_folders():
            notices(folder)
        mac = (ROOT / "scripts/build_macos.sh").read_text(encoding="utf8")
        self.assertIn('cp vendor/PATCHES.md "$contents/Resources/vendor/PATCHES.md"', mac)

    def test_windows_package_readme_links_work_offline(self):
        for folder in self.windows_document_folders():
            package_readmes(folder)


def assert_retryable(command, target, locked=None):
    """Use a real Windows read handle that denies delete sharing."""
    def snapshot():
        return {p.relative_to(target): (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).digest())
                for p in target.rglob("*") if p.is_file()}

    before = snapshot()
    if locked is None:
        result = subprocess.run(command, timeout=90)
    else:
        with locked.open("rb"):
            result = subprocess.run(command, timeout=90)
    if result.returncode == 0 or snapshot() != before or (target / ".rustxmind-rollback").exists():
        raise AssertionError("Failed operation did not preserve the installation during rollback or lock contention")


def verify_interrupted_transactions(nsis):
    """Compile an isolated test-only installer. Never add failure hooks to a release binary."""
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp)
        helper = compile_helper(base, native=True)
        setup = base / "test-setup.exe"
        subprocess.run([nsis, "/V2", f"/DOUTPUT_FILE={setup}", f"/DTRANSACTION_EXE={helper}", "setup.nsi"],
                       cwd=ROOT / "installer", timeout=240, check=True)
        target = base / "test install"
        command = f'"{setup}" /S /PORTABLE /D={target}'
        subprocess.run(command, timeout=90, check=True)
        fault = target / "fail-upgrade"
        fault.touch()
        assert_retryable(command, target)
        fault.unlink()
        subprocess.run(command, timeout=90, check=True)
        copy = base / "uninstall-test.exe"
        shutil.copyfile(target / "Uninstall.exe", copy)
        uninstall = f'"{copy}" /S _?={target}'
        fault = target / "fail-removal"
        fault.touch()
        assert_retryable(uninstall, target)
        fault.unlink()
        subprocess.run(uninstall, timeout=90, check=True)
        if target.exists() and any(target.iterdir()):
            raise AssertionError("Retry left managed files behind")


        # The test-only helper redirects both shortcuts and registry keys to isolated names.
        registered = base / ("ordinary-" + uuid.uuid4().hex)
        ordinary = f'"{setup}" /S /D={registered}'
        subprocess.run(ordinary, timeout=90, check=True)
        if not (registered / "test-desktop/RustXmind.lnk").is_file():
            raise AssertionError("Desktop shortcut was not staged")
        desktop = registered / "test-desktop/RustXmind.lnk"
        menu = registered / "test-menu/RustXmind.lnk"
        desktop.unlink()
        menu.write_bytes(b"personal shortcut")
        subprocess.run(ordinary, timeout=90, check=True)
        if not desktop.exists() or menu.read_bytes() != b"personal shortcut":
            raise AssertionError("Upgrade mishandled missing or personalized shortcuts")
        desktop.unlink()
        fault = registered / "fail-registration"
        fault.touch()
        assert_retryable(ordinary, registered)
        fault.unlink()
        shutil.copyfile(registered / "Uninstall.exe", copy)
        subprocess.run(f'"{copy}" /S _?={registered}', timeout=90, check=True)
        if menu.read_bytes() != b"personal shortcut" or (registered / "rust-xmind.exe").exists():
            raise AssertionError("Uninstall mishandled optional shortcuts")


def verify_windows(directory):
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp)
        with zipfile.ZipFile(directory / PORTABLE) as archive:
            archive.extractall(base / "portable")
        notices(base / "portable")
        package_readmes(base / "portable")
        target = base / "Install target"
        target.mkdir()
        user_files = [target / name for name in ["LICENSE", "README.md", "README.zh-CN.md",
                                                 "THIRD_PARTY_NOTICES.md", "map.xmind"]]
        for f in user_files:
            f.write_bytes(b"personal")
        exe = directory.resolve() / SETUP
        # NSIS expects /D and _?= last and unquoted, including spaces.
        command = f'"{exe}" /S /PORTABLE /D={target}'
        docs = target / "RustXmind-docs"
        docs.mkdir()
        conflict = docs / "LICENSE"
        conflict.write_bytes(b"private")
        result = subprocess.run(command, timeout=90)
        if result.returncode == 0 or conflict.read_bytes() != b"private" or (target / "rust-xmind.exe").exists():
            raise AssertionError("Unowned installation directory was modified")
        # Simulate a failed v1 setup leaving an early marker and unrelated files.
        stale = docs / ".owner"
        stale.write_bytes(b"RustXmind-install-v1")
        foreign = target / "Uninstall.exe"
        foreign.write_bytes(b"personal")
        if subprocess.run(command, timeout=90).returncode == 0 or foreign.read_bytes() != b"personal":
            raise AssertionError("Stale marker authorized overwrite")
        foreign.unlink()
        stale.unlink()
        conflict.unlink()
        docs.rmdir()
        subprocess.run(command, check=True, timeout=90)
        notices(docs)
        package_readmes(docs)
        binary = target / "rust-xmind.exe"
        if not binary.is_file():
            raise AssertionError("Required application was not installed")
        backup = target / "saved.exe"
        binary.rename(backup)
        binary.write_bytes(b"replacement")
        if subprocess.run(command, timeout=90).returncode == 0 or binary.read_bytes() != b"replacement":
            raise AssertionError("Replaced application was overwritten")
        backup.replace(binary)
        assert_retryable(command, target, binary)
        subprocess.run(command, check=True, timeout=90)
        (docs / "personal.txt").write_bytes(b"personal")
        user_files.append(docs / "personal.txt")
        uninstaller = target / "Uninstall.exe"
        # Execute a copy so the installed uninstaller can remove itself.
        copy = base / "remove.exe"
        shutil.copyfile(uninstaller, copy)
        uninstall = f'"{copy}" /S _?={target}'
        marker = docs / ".owner"
        original = marker.read_bytes()
        marker.write_bytes(b"unknown")
        if subprocess.run(uninstall, timeout=90).returncode == 0 or not (target / "rust-xmind.exe").exists():
            raise AssertionError("Uninstall ignored invalid ownership")
        marker.write_bytes(original)
        assert_retryable(uninstall, target, docs / "vendor/PATCHES.md")
        subprocess.run(uninstall, check=True, timeout=90)
        if (target / "rust-xmind.exe").exists() or (docs / "LICENSE").exists():
            raise AssertionError("Installation files still present")
        if any(f.read_bytes() != b"personal" for f in user_files):
            raise AssertionError("Uninstall modified user files")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--resources", type=Path)
    parser.add_argument("--packages", type=Path)
    parser.add_argument("--nsis", type=Path)
    parser.add_argument("--native-registry", action="store_true")
    args = parser.parse_args()
    NATIVE = args.native_registry
    if args.resources:
        notices(args.resources)
    elif args.packages:
        verify_windows(args.packages)
        if args.nsis:
            verify_interrupted_transactions(args.nsis)
    else:
        unittest.main(argv=["release.py"], verbosity=2)
