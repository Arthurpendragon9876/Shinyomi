import importlib.util
import io
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("shinyomi-setup.py")
SPEC = importlib.util.spec_from_file_location("shinyomi_setup", SCRIPT)
setup = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(setup)


class InstallerSafetyTests(unittest.TestCase):
    def test_only_matching_release_assets_from_this_repository_are_used(self):
        release = {
            "draft": False,
            "assets": [
                {
                    "name": "shinyomi-linux-x64-native.tar.gz",
                    "browser_download_url": "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/package",
                },
                {
                    "name": "shinyomi-linux-x64-native.tar.gz.sha256",
                    "browser_download_url": "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/checksum",
                },
            ],
        }
        self.assertEqual(
            setup.package_asset_urls([release], "shinyomi-linux-x64-native.tar.gz"),
            (
                "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/package",
                "https://github.com/Project-DeepSync/Shinyomi/releases/download/v1/checksum",
            ),
        )
        release["assets"][1]["browser_download_url"] = "https://example.com/checksum"
        self.assertIsNone(setup.package_asset_urls([release], "shinyomi-linux-x64-native.tar.gz"))

    def test_remote_names_are_safe_for_launcher_arguments(self):
        self.assertEqual(setup.safe_remote_name("192.168.1.20-7802"), "192-168-1-20-7802")

    def test_tar_extraction_accepts_files_and_rejects_traversal(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            archive_path = directory / "package.tar.gz"
            with setup.tarfile.open(archive_path, "w:gz") as archive:
                content = b"safe"
                member = setup.tarfile.TarInfo("shinyomi/shinyomi")
                member.size = len(content)
                member.mode = 0o755
                archive.addfile(member, io.BytesIO(content))
            destination = directory / "unpacked"
            destination.mkdir()
            setup.unpack_package(archive_path, destination)
            self.assertEqual((destination / "shinyomi/shinyomi").read_bytes(), b"safe")

            bad_archive = directory / "bad.tar.gz"
            with setup.tarfile.open(bad_archive, "w:gz") as archive:
                member = setup.tarfile.TarInfo("../outside")
                member.size = 0
                archive.addfile(member, io.BytesIO())
            with self.assertRaisesRegex(RuntimeError, "unsafe file path"):
                setup.unpack_package(bad_archive, destination)

    def test_electron_extraction_rejects_links(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            archive_path = directory / "electron.zip"
            info = zipfile.ZipInfo("runtime/link")
            info.create_system = 3
            info.external_attr = (0o120777 << 16)
            with zipfile.ZipFile(archive_path, "w") as archive:
                archive.writestr(info, "target")
            with self.assertRaisesRegex(RuntimeError, "unsupported link"):
                setup.unpack_electron_zip(archive_path, directory / "runtime")

    @unittest.skipIf(setup.Gtk is None, "GTK 3 bindings are unavailable")
    def test_electron_install_persists_shinyomi_controls_by_default(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "package"
            (source / "electron").mkdir(parents=True)
            (source / "build").mkdir()
            (source / "electron/main.js").write_text("main")
            for name in ("preload.js", "package.json"):
                (source / "electron" / name).write_text("{}")
            (source / "build/icon.png").write_bytes(b"icon")
            # Pretend a system Electron exists so the test never reaches the download / AppArmor check,
            # which depends on the machine running it (the CI runner blocks unprivileged user namespaces).
            with patch.object(setup, "_share_dir", return_value=root / "share"), \
                    patch.object(setup.shutil, "which", return_value="/usr/bin/electron"):
                setup._prepare_electron(source, root, "none", lambda _message: None)
            self.assertEqual((root / "share/electron/titlebar").read_text(), "none")


class ProcessShutdownTests(unittest.TestCase):
    def test_close_terminates_the_active_installer_process_group(self):
        process = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(30)"],
            start_new_session=True,
        )
        try:
            setup.SetupWizard._terminate(process)
            process.wait(timeout=3)
            self.assertIsNotNone(process.returncode)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()


@unittest.skipIf(setup.Gtk is None, "GTK 3 bindings are unavailable")
class NativeGtkWindowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        initialized, _args = setup.Gtk.init_check([])
        if not initialized:
            raise unittest.SkipTest("No graphical display is available")

    def test_native_gtk_headerbar_has_a_close_button_and_window_close_exits(self):
        wizard = setup.SetupWizard()
        header = wizard.window.get_titlebar()
        self.assertIsInstance(header, setup.Gtk.HeaderBar)
        self.assertTrue(header.get_show_close_button())
        self.assertTrue(wizard.window.get_decorated())

        setup.GLib.timeout_add(50, lambda: (wizard.window.close(), False)[1])
        setup.GLib.timeout_add(
            1500,
            lambda: (wizard.window.destroy(), False)[1] if setup.Gtk.main_level() else False,
        )
        setup.Gtk.main()

        self.assertTrue(wizard.shutting_down)
        self.assertFalse(wizard.window.get_visible())

    def test_fresh_setup_defaults_to_electron_with_shinyomi_controls(self):
        wizard = setup.SetupWizard()
        try:
            self.assertTrue(wizard.electron.get_active())
            self.assertEqual(wizard.electron_style.get_active_id(), "none")
            self.assertTrue(wizard.electron_style_row.get_visible())
            self.assertTrue(
                wizard.window.get_style_context().has_class("shinyomi-installer")
            )
            self.assertTrue(
                wizard.window.get_titlebar().get_style_context().has_class(
                    "installer-header"
                )
            )
        finally:
            if wizard.window.get_visible():
                wizard.window.destroy()

    def test_installer_palette_has_system_light_and_dark_variants(self):
        self.assertIn("background-color: #f3f4fa;", setup._gtk_style_css(False))
        self.assertIn("background-color: #151724;", setup._gtk_style_css(True))

    def test_installer_palette_updates_when_system_dark_mode_changes(self):
        settings = setup.Gtk.Settings.get_default()
        original_theme = settings.get_property("gtk-theme-name")
        original_dark = settings.get_property("gtk-application-prefer-dark-theme")
        wizard = setup.SetupWizard()
        try:
            settings.set_property("gtk-theme-name", "Adwaita")
            settings.set_property("gtk-application-prefer-dark-theme", False)
            while setup.Gtk.events_pending():
                setup.Gtk.main_iteration_do(False)
            context = wizard.window.get_style_context()
            light = context.get_background_color(setup.Gtk.StateFlags.NORMAL)

            settings.set_property("gtk-application-prefer-dark-theme", True)
            while setup.Gtk.events_pending():
                setup.Gtk.main_iteration_do(False)
            dark = context.get_background_color(setup.Gtk.StateFlags.NORMAL)

            self.assertEqual(
                tuple(round(channel * 255) for channel in (light.red, light.green, light.blue)),
                (243, 244, 250),
            )
            self.assertEqual(
                tuple(round(channel * 255) for channel in (dark.red, dark.green, dark.blue)),
                (21, 23, 36),
            )
        finally:
            settings.set_property("gtk-theme-name", original_theme)
            settings.set_property("gtk-application-prefer-dark-theme", original_dark)
            if wizard.window.get_visible():
                wizard.window.destroy()

    def test_successful_install_schedules_auto_close(self):
        wizard = setup.SetupWizard()
        timers = []
        original_timeout = setup.GLib.timeout_add_seconds
        setup.GLib.timeout_add_seconds = lambda delay, callback: timers.append((delay, callback)) or 1
        try:
            wizard._show_success("ShinYomi is installed.", None)
            self.assertEqual(len(timers), 1)
            self.assertEqual(timers[0][0], 5)

            timers[0][1]()

            self.assertFalse(wizard.window.get_visible())
        finally:
            setup.GLib.timeout_add_seconds = original_timeout
            if wizard.window.get_visible():
                wizard.window.destroy()

    def test_install_failure_stays_open_and_back_returns_to_retry_form(self):
        wizard = setup.SetupWizard()
        try:
            wizard.stack.set_visible_child_name("result")
            wizard._show_error("Could not reach the server")

            self.assertEqual(wizard.status.get_text(), "Could not reach the server")
            self.assertTrue(wizard.back_button.get_visible())
            self.assertEqual(wizard.stack.get_visible_child_name(), "result")

            wizard._back()

            self.assertEqual(wizard.stack.get_visible_child_name(), "form")
        finally:
            if wizard.window.get_visible():
                wizard.window.destroy()


if __name__ == "__main__":
    unittest.main()
