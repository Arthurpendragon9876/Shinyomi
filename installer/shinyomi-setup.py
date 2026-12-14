#!/usr/bin/env python3
"""Native GTK setup wizard for ShinYomi on Linux."""

import hashlib
import json
import os
import platform
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath

try:
    import gi

    gi.require_version("Gdk", "3.0")
    gi.require_version("Gtk", "3.0")
    from gi.repository import Gdk, GLib, Gtk
except (ImportError, ValueError) as error:
    Gdk = None
    Gtk = None
    GLib = None
    GTK_IMPORT_ERROR = error
else:
    GTK_IMPORT_ERROR = None

REPO = "Project-DeepSync/Shinyomi"
ELECTRON_VERSION = "45.5.0"
ARCH = {"x86_64": "x64", "aarch64": "arm64"}.get(platform.machine())
WINDOWS = ("native", "electron", "browser")


def _gtk_style_css(dark):
    palette = (
        {
            "page": "#151724",
            "panel": "#202335",
            "choice": "#292d42",
            "ink": "#f1f1fb",
            "muted": "#a5a9c1",
            "accent": "#ad9aff",
            "border": "#373b52",
            "selected": "#302a48",
        }
        if dark
        else {
            "page": "#f3f4fa",
            "panel": "#ffffff",
            "choice": "#f7f7fc",
            "ink": "#1d2032",
            "muted": "#666b82",
            "accent": "#6448df",
            "border": "#e3e4ee",
            "selected": "#f0edff",
        }
    )
    css = f"""
    window.shinyomi-installer {{
      background-color: {palette["page"]};
      color: {palette["ink"]};
      font-family: "Noto Sans", "DejaVu Sans", sans-serif;
      font-size: 14px;
    }}
    window.shinyomi-installer headerbar.installer-header {{
      background-image: none;
      background-color: {palette["panel"]};
      color: {palette["ink"]};
      border: none;
      border-bottom: 1px solid {palette["border"]};
      box-shadow: none;
      min-height: 48px;
      padding: 5px 14px;
    }}
    window.shinyomi-installer headerbar.installer-header .title {{
      color: {palette["ink"]};
      font-size: 16px;
      font-weight: 700;
    }}
    window.shinyomi-installer .installer-card {{
      background-color: {palette["panel"]};
      color: {palette["ink"]};
      border: 1px solid {palette["border"]};
      border-radius: 18px;
      padding: 22px;
    }}
    window.shinyomi-installer label.page-title {{
      color: {palette["ink"]};
      font-size: 25px;
    }}
    window.shinyomi-installer label.intro,
    window.shinyomi-installer label.secondary-copy {{
      color: {palette["muted"]};
    }}
    window.shinyomi-installer label.section-title {{
      color: {palette["ink"]};
      font-size: 14px;
      font-weight: 700;
      margin-top: 5px;
    }}
    window.shinyomi-installer radiobutton.setup-choice {{
      background-color: {palette["choice"]};
      border: 1px solid {palette["border"]};
      border-radius: 12px;
      padding: 9px 12px;
    }}
    window.shinyomi-installer radiobutton.setup-choice:checked {{
      background-color: {palette["selected"]};
      border: 2px solid {palette["accent"]};
      padding: 8px 11px;
    }}
    window.shinyomi-installer entry,
    window.shinyomi-installer combobox,
    window.shinyomi-installer combobox button {{
      background-image: none;
      background-color: {palette["choice"]};
      color: {palette["ink"]};
      border: 1px solid {palette["border"]};
      border-radius: 9px;
      min-height: 34px;
      padding: 4px 10px;
    }}
    window.shinyomi-installer combobox label,
    window.shinyomi-installer combobox arrow {{
      color: {palette["ink"]};
    }}
    window.shinyomi-installer button.install-primary {{
      background-image: none;
      background-color: {palette["accent"]};
      color: {palette["panel"]};
      border: none;
      border-radius: 22px;
      font-weight: 700;
      min-height: 42px;
      padding: 0 22px;
    }}
    window.shinyomi-installer button.install-primary:hover {{
      background-color: {palette["accent"]};
      opacity: 0.9;
    }}
    window.shinyomi-installer button:not(.install-primary) {{
      border-radius: 10px;
      padding: 6px 14px;
    }}
    window.shinyomi-installer progressbar trough {{
      background-color: {palette["choice"]};
      border-radius: 8px;
      min-height: 8px;
    }}
    window.shinyomi-installer progressbar progress {{
      background-color: {palette["accent"]};
      border-radius: 8px;
    }}
    window.shinyomi-installer textview,
    window.shinyomi-installer textview text {{
      background-color: {palette["choice"]};
      color: {palette["muted"]};
    }}
    """
    return css


def _install_gtk_style():
    settings = Gtk.Settings.get_default()
    provider = Gtk.CssProvider()
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
    )

    def update_style(*_args):
        theme_name = settings.get_property("gtk-theme-name") or ""
        dark = settings.get_property("gtk-application-prefer-dark-theme") or "dark" in theme_name.lower()
        provider.load_from_data(_gtk_style_css(dark).encode("utf-8"))

    settings.connect("notify::gtk-application-prefer-dark-theme", update_style)
    settings.connect("notify::gtk-theme-name", update_style)
    update_style()
    return provider


class InstallationCancelled(Exception):
    pass


def request(url):
    req = urllib.request.Request(url, headers={"User-Agent": "ShinYomi-Setup"})
    try:
        return urllib.request.urlopen(req, timeout=30)
    except (OSError, urllib.error.URLError) as error:
        raise RuntimeError(f"Network request failed: {error}") from error


def safe_asset_url(url):
    parsed = urllib.parse.urlparse(url)
    return (
        parsed.scheme == "https"
        and parsed.hostname == "github.com"
        and parsed.path.startswith(f"/{REPO}/releases/download/")
    )


def package_asset_urls(releases, name):
    for release in releases:
        if release.get("draft"):
            continue
        assets = {asset["name"]: asset["browser_download_url"] for asset in release.get("assets", [])}
        package_url = assets.get(name)
        checksum_url = assets.get(f"{name}.sha256")
        if package_url and checksum_url and safe_asset_url(package_url) and safe_asset_url(checksum_url):
            return package_url, checksum_url
    return None


def safe_remote_name(host):
    name = re.sub(r"[^A-Za-z0-9_-]+", "-", host)
    return name.strip("-")


def validate_server(input_url, progress=lambda _message: None):
    value = input_url.strip().rstrip("/")
    parsed = urllib.parse.urlparse(value)
    if (
        parsed.scheme not in ("http", "https")
        or not parsed.hostname
        or parsed.username
        or parsed.password
        or parsed.query
        or parsed.fragment
    ):
        raise RuntimeError("Enter a server address starting with http:// or https://.")

    url = f"{value}/"
    progress("Checking the ShinYomi server")
    with request(f"{url}__health") as response:
        if response.read().decode("utf-8", errors="replace").strip() != "ok":
            raise RuntimeError("That address does not appear to be a ShinYomi server.")

    host = parsed.hostname
    if parsed.port:
        host += f"-{parsed.port}"
    return url, safe_remote_name(host)


def _safe_archive_path(destination, member_name):
    relative = PurePosixPath(member_name)
    if relative.is_absolute() or any(part in ("..", "") for part in relative.parts):
        raise RuntimeError("The package contains an unsafe file path.")
    target = destination.joinpath(*relative.parts)
    if not target.resolve().is_relative_to(destination.resolve()):
        raise RuntimeError("The package contains an unsafe file path.")
    return target


def unpack_package(archive_path, destination):
    with tarfile.open(archive_path, "r:gz") as archive:
        for member in archive.getmembers():
            target = _safe_archive_path(destination, member.name)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if not member.isfile():
                raise RuntimeError("The package contains an unsupported file type.")
            target.parent.mkdir(parents=True, exist_ok=True)
            source = archive.extractfile(member)
            if source is None:
                raise RuntimeError("Could not read a package file.")
            with source, target.open("wb") as output:
                shutil.copyfileobj(source, output)
            os.chmod(target, member.mode & 0o777)


def unpack_electron_zip(archive_path, destination):
    with zipfile.ZipFile(archive_path) as archive:
        for member in archive.infolist():
            target = _safe_archive_path(destination, member.filename)
            mode = member.external_attr >> 16
            if stat.S_ISLNK(mode):
                raise RuntimeError("The Electron archive contains an unsupported link.")
            if member.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(member) as source, target.open("wb") as output:
                shutil.copyfileobj(source, output)
            if mode & 0o777:
                os.chmod(target, mode & 0o777)


def _download_to(url, destination, expected_sha=None, progress=lambda _message: None, description="file"):
    digest = hashlib.sha256()
    received = 0
    with request(url) as response, destination.open("wb") as output:
        while True:
            chunk = response.read(64 * 1024)
            if not chunk:
                break
            output.write(chunk)
            digest.update(chunk)
            received += len(chunk)
            progress(f"Downloading {description}: {received >> 20} MB")
    actual_sha = digest.hexdigest()
    if expected_sha and actual_sha.lower() != expected_sha.lower():
        raise RuntimeError(f"{description} failed its checksum. Please try again.")
    return actual_sha


def _package_checksum(url, temp_dir):
    checksum_path = temp_dir / "package.sha256"
    _download_to(url, checksum_path, description="package checksum")
    fields = checksum_path.read_text(encoding="utf-8").split()
    if not fields or not re.fullmatch(r"[a-fA-F0-9]{64}", fields[0]):
        raise RuntimeError("The package checksum is missing or invalid.")
    return fields[0]


def _find_release_package(shell, temp_dir, progress):
    package_name = f"shinyomi-linux-{ARCH}-{shell}.tar.gz"
    progress("Looking for the latest ShinYomi release")
    with request(f"https://api.github.com/repos/{REPO}/releases") as response:
        releases = json.load(response)
    urls = package_asset_urls(releases, package_name)
    if not urls:
        raise RuntimeError(f"No verified {shell} package for Linux {ARCH} is available yet.")
    package_url, checksum_url = urls
    checksum = _package_checksum(checksum_url, temp_dir)
    package_path = temp_dir / package_name
    _download_to(package_url, package_path, checksum, progress, "ShinYomi package")
    return package_path


def _share_dir():
    root = os.environ.get("XDG_DATA_HOME")
    if root and Path(root).is_absolute():
        return Path(root) / "shinyomi"
    return Path.home() / ".local/share/shinyomi"


def _prepare_electron(source, temp_dir, titlebar, progress):
    bundled = source / "electron"
    if not (bundled / "main.js").is_file():
        raise RuntimeError("The Electron package is incomplete. Download it again.")
    target = _share_dir() / "electron"
    target.mkdir(parents=True, exist_ok=True)
    for filename in ("main.js", "preload.js", "package.json"):
        shutil.copy2(bundled / filename, target / filename)
    shutil.copy2(source / "build/icon.png", target / "icon.png")
    (target / "titlebar").write_text(titlebar, encoding="utf-8")
    if any(shutil.which(name) for name in ("electron", "electron30")):
        return

    apparmor = Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
    if apparmor.is_file() and apparmor.read_text().strip() == "1":
        raise RuntimeError(
            "This system blocks downloaded Electron. Install Electron with your package manager, "
            "or choose another window."
        )
    if ARCH not in ("x64", "arm64"):
        raise RuntimeError(f"Electron is not available for Linux {platform.machine()} yet.")

    filename = f"electron-v{ELECTRON_VERSION}-linux-{ARCH}.zip"
    base = f"https://github.com/electron/electron/releases/download/v{ELECTRON_VERSION}"
    progress("Checking the Electron runtime")
    with request(f"{base}/SHASUMS256.txt") as response:
        checksums = response.read().decode("utf-8", errors="replace")
    expected = next(
        (
            fields[0]
            for line in checksums.splitlines()
            if len(fields := line.split()) >= 2 and fields[1].lstrip("*") == filename
        ),
        None,
    )
    if not expected:
        raise RuntimeError("Could not find a checksum for the Electron runtime.")
    archive_path = temp_dir / filename
    _download_to(f"{base}/{filename}", archive_path, expected, progress, "Electron runtime")
    runtime = target / "runtime"
    if runtime.exists():
        shutil.rmtree(runtime)
    runtime.mkdir(parents=True)
    unpack_electron_zip(archive_path, runtime)
    if not (runtime / "electron").is_file():
        raise RuntimeError("The Electron download did not contain its executable.")
    link_dir = target / "node_modules/.bin"
    link_dir.mkdir(parents=True, exist_ok=True)
    link = link_dir / "electron"
    if link.is_symlink() or link.exists():
        link.unlink()
    link.symlink_to(runtime / "electron")


def run_install(
    role,
    shell,
    server_url,
    autostart,
    titlebar,
    bundle_path,
    progress,
    cancelled,
    process_started,
    process_finished,
):
    if sys.platform != "linux":
        raise RuntimeError("The ShinYomi installer currently supports Linux only.")
    if shell not in WINDOWS:
        raise RuntimeError("Choose a supported window type.")
    if ARCH not in ("x64", "arm64"):
        raise RuntimeError(f"Linux {platform.machine()} packages are not available yet.")

    remote = validate_server(server_url, progress) if role == "client" else None
    if role not in ("host", "client"):
        raise RuntimeError("Choose Host or Client to continue.")

    with tempfile.TemporaryDirectory(prefix="shinyomi-setup-") as directory:
        temp_dir = Path(directory)
        if cancelled.is_set():
            raise InstallationCancelled()
        if bundle_path:
            package_path = Path(bundle_path).expanduser().resolve()
            if not package_path.is_file():
                raise RuntimeError(f"Could not find the package: {package_path}")
        else:
            package_path = _find_release_package(shell, temp_dir, progress)
        progress("Unpacking ShinYomi")
        unpack_package(package_path, temp_dir)
        source = temp_dir / "shinyomi"
        binary = source / "shinyomi"
        if not binary.is_file():
            raise RuntimeError("The downloaded package is missing the ShinYomi program.")

        if shell == "electron":
            _prepare_electron(source, temp_dir, titlebar, progress)
        if cancelled.is_set():
            raise InstallationCancelled()

        args = [str(binary), "install", "--window", shell]
        if remote:
            name, url = remote
            args.extend(["--client", name, "--url", url])
        else:
            args.append("--autostart" if autostart else "--no-autostart")
        env = {key: value for key, value in os.environ.items() if not key.startswith("SHINYOMI_")}
        progress("Installing ShinYomi")
        process = subprocess.Popen(
            args,
            cwd=source,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            start_new_session=True,
        )
        process_started(process)
        try:
            output, _ = process.communicate()
        finally:
            process_finished(process)
        messages = output.strip()
        if process.returncode:
            raise RuntimeError(messages or "ShinYomi could not be installed. Please try again.")
        return messages or "ShinYomi is installed.", remote[0] if remote else None


class SetupWizard:
    def __init__(self, bundle_path=None):
        self.bundle_path = bundle_path
        self.cancelled = threading.Event()
        self.process_lock = threading.Lock()
        self.active_process = None
        self.remote_name = None
        self.shutting_down = False
        self._pulse_source = 0

        self.style_provider = _install_gtk_style()
        self.window = Gtk.Window(title="ShinYomi Setup")
        self.window.get_style_context().add_class("shinyomi-installer")
        self.window.set_default_size(900, 720)
        self.window.set_position(Gtk.WindowPosition.CENTER)
        self.window.set_decorated(True)
        header = Gtk.HeaderBar()
        header.get_style_context().add_class("installer-header")
        header.set_title("ShinYomi Setup")
        header.set_subtitle("LINUX INSTALLER")
        header.set_show_close_button(True)
        self.window.set_titlebar(header)
        self.window.connect("delete-event", self._on_delete)
        self.window.connect("destroy", self._on_destroy)

        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        outer.set_border_width(24)
        outer.get_style_context().add_class("installer-card")
        self.window.add(outer)
        heading = Gtk.Label()
        heading.set_markup("<big><b>Set up ShinYomi</b></big>")
        heading.get_style_context().add_class("page-title")
        heading.set_xalign(0)
        outer.pack_start(heading, False, False, 0)
        intro = Gtk.Label(label="Choose how you want to use ShinYomi on this computer.")
        intro.get_style_context().add_class("intro")
        intro.set_xalign(0)
        outer.pack_start(intro, False, False, 0)

        self.stack = Gtk.Stack()
        outer.pack_start(self.stack, True, True, 0)
        self._build_form()
        self._build_result()
        self.stack.add_named(self.form, "form")
        self.stack.add_named(self.result, "result")
        self.stack.set_visible_child_name("form")
        self.window.show_all()
        self._update_fields()

    @staticmethod
    def _section(text):
        label = Gtk.Label()
        label.set_markup(f"<b>{text}</b>")
        label.get_style_context().add_class("section-title")
        label.set_xalign(0)
        return label

    def _build_form(self):
        self.form = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        self.form.pack_start(self._section("What is this computer?"), False, False, 0)
        self.host = Gtk.RadioButton.new_with_label_from_widget(None, "Host — keep your library here")
        self.client = Gtk.RadioButton.new_with_label_from_widget(self.host, "Client — connect to another ShinYomi server")
        self.host.get_style_context().add_class("setup-choice")
        self.client.get_style_context().add_class("setup-choice")
        self.host.set_active(True)
        self.role_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.role_box.pack_start(self.host, False, False, 0)
        self.role_box.pack_start(self.client, False, False, 0)
        self.form.pack_start(self.role_box, False, False, 0)

        self.server_row = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=5)
        self.server_row.pack_start(Gtk.Label(label="Server address", xalign=0), False, False, 0)
        self.server_url = Gtk.Entry()
        self.server_url.set_placeholder_text("http://192.168.1.20:7802")
        self.server_row.pack_start(self.server_url, False, False, 0)
        self.form.pack_start(self.server_row, False, False, 0)

        self.form.pack_start(self._section("Choose a window"), False, False, 0)
        self.native = Gtk.RadioButton.new_with_label_from_widget(None, "App window — uses Chromium already installed")
        self.electron = Gtk.RadioButton.new_with_label_from_widget(self.native, "Electron — downloads Electron if needed")
        self.browser = Gtk.RadioButton.new_with_label_from_widget(self.native, "Browser tab — opens a normal browser tab")
        for choice in (self.native, self.electron, self.browser):
            choice.get_style_context().add_class("setup-choice")
        self.electron.set_active(True)
        self.window_choices = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        for choice in (self.native, self.electron, self.browser):
            self.window_choices.pack_start(choice, False, False, 0)
        self.form.pack_start(self.window_choices, False, False, 0)

        self.electron_style_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.electron_style_row.pack_start(Gtk.Label(label="Electron title bar", xalign=0), False, False, 0)
        self.electron_style = Gtk.ComboBoxText()
        self.electron_style.append("none", "ShinYomi controls")
        self.electron_style.append("system", "System title bar")
        self.electron_style.set_active_id("none")
        self.electron_style_row.pack_start(self.electron_style, False, False, 0)
        self.form.pack_start(self.electron_style_row, False, False, 0)

        self.autostart = Gtk.CheckButton(label="Start ShinYomi when I log in")
        self.autostart.set_active(True)
        self.form.pack_start(self.autostart, False, False, 0)

        self.install_button = Gtk.Button(label="Install ShinYomi")
        self.install_button.get_style_context().add_class("install-primary")
        self.install_button.set_halign(Gtk.Align.START)
        self.install_button.connect("clicked", self._start_install)
        self.form.pack_start(self.install_button, False, False, 0)
        self.host.connect("toggled", self._update_fields)
        self.client.connect("toggled", self._update_fields)
        self.electron.connect("toggled", self._update_fields)

    def _build_result(self):
        self.result = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        self.result_title = Gtk.Label()
        self.result_title.set_markup("<big><b>Preparing installation</b></big>")
        self.result_title.set_xalign(0)
        self.result.pack_start(self.result_title, False, False, 0)
        self.status = Gtk.Label(label="This may take a few minutes.")
        self.status.set_xalign(0)
        self.status.set_line_wrap(True)
        self.result.pack_start(self.status, False, False, 0)
        self.progress = Gtk.ProgressBar()
        self.result.pack_start(self.progress, False, False, 0)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.AUTOMATIC, Gtk.PolicyType.AUTOMATIC)
        self.details = Gtk.TextView()
        self.details.set_editable(False)
        self.details.set_cursor_visible(False)
        self.details.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        scroll.add(self.details)
        self.result.pack_start(scroll, True, True, 0)
        self.result_actions = Gtk.ButtonBox(orientation=Gtk.Orientation.HORIZONTAL)
        self.open_button = Gtk.Button(label="Open ShinYomi")
        self.open_button.connect("clicked", self._open_shinyomi)
        self.close_button = Gtk.Button(label="Close")
        self.close_button.connect("clicked", lambda *_args: self.window.destroy())
        self.back_button = Gtk.Button(label="Back")
        self.back_button.connect("clicked", self._back)
        self.result_actions.add(self.open_button)
        self.result_actions.add(self.close_button)
        self.result.pack_start(self.result_actions, False, False, 0)
        self.result.pack_start(self.back_button, False, False, 0)

    def _update_fields(self, *_args):
        is_client = self.client.get_active()
        self.server_row.set_visible(is_client)
        self.autostart.set_visible(not is_client)
        self.electron_style_row.set_visible(self.electron.get_active())

    def _set_status(self, message):
        if not self.shutting_down:
            self.status.set_text(message)
            self.progress.pulse()
        return False

    def _set_active_process(self, process):
        with self.process_lock:
            self.active_process = process
            if self.cancelled.is_set() and process.poll() is None:
                self._terminate(process)

    def _clear_active_process(self, process):
        with self.process_lock:
            if self.active_process is process:
                self.active_process = None

    @staticmethod
    def _terminate(process):
        try:
            os.killpg(process.pid, signal.SIGTERM)
        except ProcessLookupError:
            return
        except OSError:
            process.terminate()

    def _on_delete(self, *_args):
        self.shutting_down = True
        self.cancelled.set()
        self._stop_pulse()
        with self.process_lock:
            process = self.active_process
        if process and process.poll() is None:
            self._terminate(process)
        return False

    def _stop_pulse(self):
        if self._pulse_source:
            GLib.source_remove(self._pulse_source)
            self._pulse_source = 0

    @staticmethod
    def _on_destroy(*_args):
        if Gtk.main_level():
            Gtk.main_quit()

    def _start_install(self, *_args):
        role = "client" if self.client.get_active() else "host"
        shell = "native" if self.native.get_active() else "electron" if self.electron.get_active() else "browser"
        if role == "client" and not self.server_url.get_text().strip():
            self.stack.set_visible_child_name("result")
            self._show_error("Enter the server address shown in ShinYomi on the host computer.")
            return

        self.stack.set_visible_child_name("result")
        self.result_title.set_markup("<big><b>Installing ShinYomi</b></big>")
        self.status.set_text("Starting the installer")
        self.progress.set_fraction(0)
        self.details.get_buffer().set_text("")
        self.result_actions.hide()
        self.back_button.hide()
        self._pulse_source = GLib.timeout_add(120, self._pulse)
        args = (
            role,
            shell,
            self.server_url.get_text(),
            self.autostart.get_active(),
            self.electron_style.get_active_id() or "system",
        )
        thread = threading.Thread(target=self._install_worker, args=args, daemon=True)
        thread.start()

    def _pulse(self):
        if self.shutting_down:
            return False
        self.progress.pulse()
        return True

    def _install_worker(self, role, shell, server_url, autostart, titlebar):
        try:
            messages, remote_name = run_install(
                role,
                shell,
                server_url,
                autostart,
                titlebar,
                self.bundle_path,
                lambda message: GLib.idle_add(self._set_status, message),
                self.cancelled,
                self._set_active_process,
                self._clear_active_process,
            )
        except InstallationCancelled:
            return
        except Exception as error:
            GLib.idle_add(self._show_error, str(error))
            return
        GLib.idle_add(self._show_success, messages, remote_name)

    def _set_details(self, text):
        self.details.get_buffer().set_text(text)

    def _show_error(self, message):
        if self.shutting_down:
            return False
        self._stop_pulse()
        self.progress.hide()
        self.result_title.set_markup("<big><b>Setup could not finish</b></big>")
        self.status.set_text(message)
        self.result_actions.hide()
        self.back_button.show()
        return False

    def _show_success(self, messages, remote_name):
        if self.shutting_down:
            return False
        self._stop_pulse()
        self.remote_name = remote_name
        self.progress.hide()
        self.result_title.set_markup("<big><b>ShinYomi is ready</b></big>")
        self.status.set_text("Installation completed. This window will close automatically in 5 seconds.")
        self._set_details(messages)
        self.open_button.show()
        self.close_button.show()
        self.result_actions.show()
        GLib.timeout_add_seconds(5, self._auto_close)
        return False

    def _auto_close(self):
        if not self.shutting_down:
            self.window.destroy()
        return False

    def _back(self, *_args):
        self.progress.show()
        self.stack.set_visible_child_name("form")

    def _open_shinyomi(self, *_args):
        binary = Path.home() / ".local/bin/shinyomi"
        command = [str(binary), "open"]
        if self.remote_name:
            command.extend(["--server", self.remote_name])
        try:
            subprocess.Popen(
                command,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            self.status.set_text("ShinYomi is opening. This window will close automatically.")
        except OSError as error:
            self.status.set_text(f"Could not open ShinYomi: {error}")


def main():
    if sys.platform != "linux":
        raise SystemExit("The ShinYomi installer currently supports Linux only.")
    if Gtk is None:
        raise SystemExit(
            "The native setup window needs Python GTK 3 bindings. Install python3-gi and "
            f"gir1.2-gtk-3.0, then retry. ({GTK_IMPORT_ERROR})"
        )
    initialized, _args = Gtk.init_check([])
    if not initialized:
        raise SystemExit("Could not connect to a graphical desktop session.")
    if not ARCH:
        raise SystemExit(f"Linux {platform.machine()} packages are not available yet.")

    bundle_path = None
    if "--bundle" in sys.argv:
        index = sys.argv.index("--bundle")
        if index + 1 >= len(sys.argv):
            raise SystemExit("--bundle requires a package path.")
        bundle_path = sys.argv[index + 1]

    wizard = SetupWizard(bundle_path)
    Gtk.main()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
