#!/usr/bin/env python3
"""ShinYomi installer (Linux). Opens a setup page, downloads the release from GitHub and runs `shinyomi install`.
   python3 shinyomi-setup.py [--bundle shinyomi-linux-x64.tar.gz] [--no-window]"""
import hashlib, json, os, platform, re, secrets, shutil, subprocess, sys, tarfile, tempfile, threading, urllib.request, webbrowser, zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

REPO = "Arthurpendragon9876/Shinyomi"
ELECTRON = "45.5.0"
ARCH = {"x86_64": "x64", "aarch64": "arm64"}.get(platform.machine(), platform.machine())
SHARE = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "shinyomi"
TOKEN = secrets.token_urlsafe(24)
STATE = {"step": "", "pct": 0, "log": [], "error": "", "done": False, "busy": False}
BROWSERS = ["brave", "brave-browser", "brave-origin", "chromium", "chromium-browser", "google-chrome-stable", "google-chrome", "vivaldi-stable", "vivaldi", "microsoft-edge-stable", "helium"]
BUNDLE = sys.argv[sys.argv.index("--bundle") + 1] if "--bundle" in sys.argv else None

def browser():
    return next((p for p in map(shutil.which, BROWSERS) if p), None)

def get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "shinyomi-setup"}), timeout=30)

def download(url, dest, what, sha=None):
    h, got = hashlib.sha256(), 0
    with get(url) as r, open(dest, "wb") as f:
        total = int(r.headers.get("Content-Length") or 0)
        while chunk := r.read(1 << 16):
            f.write(chunk); h.update(chunk); got += len(chunk)
            STATE.update(step=f"Downloading {what}: {got >> 20} MB", pct=got * 100 // total if total else 0)
    if sha and h.hexdigest() != sha:
        raise RuntimeError(f"{what} failed its checksum. Try again.")

def bundle(tmp, shell):
    """Returns the unpacked release folder."""
    archive = BUNDLE
    if not archive:
        name = f"shinyomi-linux-{ARCH}-{shell}.tar.gz"
        STATE["step"] = "Looking for the newest release"
        with get(f"https://api.github.com/repos/{REPO}/releases") as r:
            releases = json.load(r)
        assets = next((a for rel in releases if not rel["draft"] for a in [{x["name"]: x["browser_download_url"] for x in rel["assets"]}] if name in a), None)
        if not assets:
            raise RuntimeError(f"No {shell} package for Linux {ARCH} is available in a published release yet.")
        sha = get(assets[name + ".sha256"]).read().decode().split()[0] if name + ".sha256" in assets else None
        archive = tmp / name
        download(assets[name], archive, "ShinYomi", sha)
    STATE["step"] = "Unpacking"
    with tarfile.open(archive) as t:
        t.extractall(tmp, filter="data")
    return tmp / "shinyomi"

def electron(src, titlebar, tmp):
    """Puts the Electron window files in place, and Electron itself if the system has none."""
    if not (src / "electron/main.js").exists():
        raise RuntimeError("This release has no Electron window yet. Pick the native window.")
    to = SHARE / "electron"
    to.mkdir(parents=True, exist_ok=True)
    for f in ("main.js", "preload.js", "package.json"):
        shutil.copy2(src / "electron" / f, to / f)
    shutil.copy2(src / "build/icon.png", to / "icon.png")
    (to / "titlebar").write_text(titlebar)
    if shutil.which("electron"):
        return
    restrict = Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
    if restrict.exists() and restrict.read_text().strip() == "1":
        raise RuntimeError("This system blocks the sandbox of a downloaded Electron. Install Electron with your package manager, or pick the native window.")
    name = f"electron-v{ELECTRON}-linux-{ARCH}.zip"
    base = f"https://github.com/electron/electron/releases/download/v{ELECTRON}/"
    sums = dict(reversed(l.replace("*", "").split()) for l in get(base + "SHASUMS256.txt").read().decode().splitlines())
    download(base + name, tmp / name, "Electron", sums[name])
    run = to / "runtime"
    shutil.rmtree(run, ignore_errors=True)
    with zipfile.ZipFile(tmp / name) as z:
        for i in z.infolist():
            p = z.extract(i, run)
            if i.external_attr >> 16 and not i.is_dir():
                os.chmod(p, (i.external_attr >> 16) & 0o777)
    link = to / "node_modules/.bin/electron"
    link.parent.mkdir(parents=True, exist_ok=True)
    link.unlink(missing_ok=True)
    link.symlink_to(run / "electron")

def install(c):
    try:
        client = c["role"] == "client"
        shell = c["shell"] if c["shell"] in ("native", "electron", "browser") else "native"
        args = ["install", "--window", shell]
        if client:
            url = c["url"].strip().rstrip("/") + "/"
            if not re.match(r"https?://[^/\s]+", url):
                raise RuntimeError("The server address must start with http:// or https://")
            STATE["step"] = "Checking the server"
            if get(url + "__health").read().strip() != b"ok":
                raise RuntimeError("That address answers, but it is not a ShinYomi server.")
            name = re.sub(r"\W+", "-", urlsplit(url).netloc)
            args += ["--client", name, "--url", url]
        else:
            args += ["--autostart" if c.get("autostart") else "--no-autostart"]
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            src = bundle(tmp, shell)
            if shell == "electron":
                electron(src, "system" if c.get("titlebar") == "system" else "none", tmp)
            STATE.update(step="Installing", pct=100)
            env = {k: v for k, v in os.environ.items() if not k.startswith("SHINYOMI_")}
            p = subprocess.run([src / "shinyomi", *args], capture_output=True, text=True, env=env)
            STATE["log"] = (p.stdout + p.stderr).splitlines()
            if p.returncode:
                raise RuntimeError("Installing failed. See the details below.")
        STATE["open"] = [str(Path.home() / ".local/bin/shinyomi"), "open"] + (["--server", name] if client else [])
        STATE.update(step="ShinYomi is installed", done=True)
    except Exception as e:
        STATE["error"] = str(e)
    STATE["busy"] = False

PAGE = r"""<!doctype html><meta charset=utf-8><meta name=viewport content="width=device-width"><title>ShinYomi Setup</title>
<style>
:root{color-scheme:light dark;--bg:light-dark(#eef0f8,#171a2b);--card:light-dark(#fff,#22263d);--ink:light-dark(#1b1e33,#eef0fb);--dim:light-dark(#5b5f7a,#a5a9c6);--a:light-dark(#5b3fd6,#b4a2ff);--on:light-dark(#fff,#1c1245)}
body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 system-ui,sans-serif}
main{max-width:760px;margin:auto;padding:36px 24px}
h1{font-size:34px;margin:0;letter-spacing:-.02em}h2{font-size:17px;margin:28px 0 10px}p{color:var(--dim);margin:4px 0}
.row{display:grid;grid-template-columns:repeat(auto-fit,minmax(200px,1fr));gap:12px}
label.c{background:var(--card);border:2px solid transparent;border-radius:18px;padding:14px;cursor:pointer}
label.c:has(:checked){border-color:var(--a)}label.c:has(:focus-visible){outline:3px solid var(--a)}
label.c input{position:absolute;opacity:0}b{display:block}small{color:var(--dim)}
.w{height:74px;border-radius:10px;background:var(--bg);margin-bottom:10px;overflow:hidden;position:relative}
.w i{display:block;height:14px;background:var(--dim);opacity:.35}
.w:after{content:"";position:absolute;left:10px;bottom:10px;width:28px;height:28px;border-radius:50%;border:5px solid var(--a);border-right-color:transparent}
.frameless i{width:34px;height:8px;margin:6px 6px 0 auto;border-radius:4px}
input[type=text]{width:100%;box-sizing:border-box;padding:12px;border-radius:12px;border:1px solid var(--dim);background:var(--card);color:inherit;font:inherit}
button{margin-top:28px;border:0;border-radius:99px;padding:14px 34px;font:600 16px system-ui;background:var(--a);color:var(--on);cursor:pointer}
progress{width:100%;accent-color:var(--a)}pre{white-space:pre-wrap;color:var(--dim);font-size:12px}[hidden]{display:none!important}
</style>
<main><h1>Set up ShinYomi</h1><p>Anime, manga and novels. Choose how this computer should run it.</p>
<form id=f>
<h2>What is this computer?</h2><div class=row>
<label class=c><input type=radio name=role value=host checked><b>Host</b><small>Keeps your library and serves it. Installs everything.</small></label>
<label class=c><input type=radio name=role value=client><b>Client</b><small>Opens a ShinYomi server elsewhere. Installs only the window.</small></label></div>
<div id=cl hidden><h2>Server address</h2><input type=text name=url placeholder="http://192.168.1.20:7802"></div>
<h2>Which window?</h2><div class=row>
<label class=c><input type=radio name=shell value=native checked><div class=w><i></i></div><b>Native window</b><small id=nb></small></label>
<label class=c><input type=radio name=shell value=electron><div class="w frameless" id=ew><i></i></div><b>Electron</b><small>Its own engine. Downloads about 120 MB if you don't have it.</small></label>
<label class=c><input type=radio name=shell value=browser><div class=w><i></i><i></i></div><b>Browser</b><small>A normal tab. You can then use your browser's “Install app” button for a web app.</small></label></div>
<div id=tb hidden><h2>Title bar</h2><div class=row>
<label class=c><input type=radio name=titlebar value=none checked><b>No title bar</b><small>Floating window buttons.</small></label>
<label class=c><input type=radio name=titlebar value=system><b>System title bar</b><small>Your desktop's usual frame.</small></label></div></div>
<p id=au><label><input type=checkbox name=autostart checked> Start the server when I log in</label></p>
<button>Install ShinYomi</button></form>
<section hidden id=s aria-live=polite><h2 id=st></h2><progress id=pr max=100></progress><pre id=lg></pre><button id=op hidden>Open ShinYomi</button><button id=bk hidden>Back</button></section></main>
<script>
const T=location.hash.slice(1),$=id=>document.getElementById(id),api=(p,b)=>fetch(p,{method:'POST',headers:{'X-Token':T},body:JSON.stringify(b||{})}).then(r=>r.json())
api('/info').then(i=>$('nb').textContent=i.browser?'Uses your '+i.browser+', no tabs. The browser draws the frame.':'Needs Chromium, Brave, Chrome, Vivaldi or Edge. None found.')
f.onchange=()=>{const d=f.elements;cl.hidden=d.role.value!='client';au.hidden=!cl.hidden;tb.hidden=d.shell.value!='electron';ew.classList.toggle('frameless',d.titlebar.value=='none')}
f.onsubmit=async e=>{e.preventDefault();await api('/install',{...Object.fromEntries(new FormData(f))});f.hidden=true;s.hidden=false;bk.hidden=true;poll()}
async function poll(){const x=await api('/status');$('st').textContent=x.error||x.step;pr.value=x.pct;pr.hidden=!!(x.error||x.done);lg.textContent=x.log.join('\n');op.hidden=!x.done;bk.hidden=!x.error;if(x.busy)setTimeout(poll,500)}
bk.onclick=()=>{s.hidden=true;f.hidden=false};op.onclick=()=>{api('/open');$('st').textContent='Opening ShinYomi. You can close this window.';op.hidden=true}
</script>"""

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send(self, code, body, kind="application/json"):
        data = body.encode()
        self.send_response(code); self.send_header("Content-Type", kind + "; charset=utf-8"); self.send_header("Content-Length", str(len(data))); self.end_headers()
        self.wfile.write(data)
    def do_GET(self):
        self.send(200, PAGE, "text/html") if self.path == "/" else self.send(404, "{}")
    def do_POST(self):
        if not secrets.compare_digest(self.headers.get("X-Token", ""), TOKEN):
            return self.send(403, "{}")
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        if self.path == "/info":
            b = browser()
            return self.send(200, json.dumps({"browser": b and Path(b).name}))
        if self.path == "/install" and not STATE["busy"]:
            STATE.update(busy=True, done=False, error="", log=[], pct=0, step="Starting")
            threading.Thread(target=install, args=(body,), daemon=True).start()
        if self.path == "/open" and STATE.get("open"):
            subprocess.Popen(STATE["open"], start_new_session=True)
        self.send(200, json.dumps(STATE))

if __name__ == "__main__":
    if not sys.platform.startswith("linux"):
        sys.exit("This installer supports Linux only for now.")
    if not hasattr(tarfile, "data_filter"):
        sys.exit("Please update Python 3 (this version cannot unpack downloads safely).")
    server = ThreadingHTTPServer(("127.0.0.1", 0), H)
    url = f"http://127.0.0.1:{server.server_port}/#{TOKEN}"
    print("ShinYomi Setup:", url, "\nPress Ctrl+C when you are done.", flush=True)
    if "--no-window" not in sys.argv:
        b = browser()
        if b:
            subprocess.Popen([b, f"--app={url}", f"--user-data-dir={tempfile.mkdtemp()}", "--no-first-run", "--window-size=900,760"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        else:
            webbrowser.open(url)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
