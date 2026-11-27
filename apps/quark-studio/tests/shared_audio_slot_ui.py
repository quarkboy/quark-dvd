"""Run from the repository root with xvfb-run -a python3 apps/quark-studio/tests/shared_audio_slot_ui.py.

Exercises the Linux Tauri release using WebKitWebDriver and xdotool for the GTK file picker.
"""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.request import Request, urlopen


ROOT = Path(__file__).resolve().parents[3]
BINARY = ROOT / "apps/quark-studio/src-tauri/target/release/quark-studio"


def fixture(folder):
    template = ROOT / "templates/03_tv_series_boxset_ntsc/project.quark.json"
    project = json.loads(template.read_text())
    # Resolve template-relative media before moving the editable project into a temp directory.
    def resolve(value):
        if isinstance(value, list):
            return [resolve(v) for v in value]
        if isinstance(value, dict):
            return {k: resolve(v) for k, v in value.items()}
        if isinstance(value, str) and value.startswith("../assets/"):
            return str((template.parent / value).resolve())
        return value

    project = resolve(project)
    track = project["titles"][0]["audioTracks"].pop()
    project["assets"].append(dict(id="episode-audio", category="audio", name="Episode audio",
                                  path=track["path"], size=Path(track["path"]).stat().st_size))
    project["settings"].update(outputDir=str(folder / "disc"), isoPath=str(folder / "episodes.iso"))
    doc = folder / "series.quark.json"
    doc.write_text(json.dumps(project))
    return doc


def until(check):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if result := check():
            return result
        time.sleep(0.1)
    raise AssertionError(f"Timed out at {check}")


def exercise(endpoint, doc):
    def request(path, body=None):
        raw = None if body is None else json.dumps(body).encode()
        with urlopen(Request(endpoint + path, raw, {"Content-Type": "application/json"}), timeout=15) as res:
            return json.load(res)["value"]

    def available():
        try:
            return request("/status")["ready"]
        except URLError:
            return False

    until(available)
    options = {"webkitgtk:browserOptions": {"binary": str(BINARY)}}
    session = "/session/" + request("/session", {"capabilities": {"alwaysMatch": options}})["sessionId"]

    def js(src, *args):
        return request(session + "/execute/sync", {"script": src, "args": args})

    def button(label):
        script = """const b=[...document.querySelectorAll('button')].find(b=>
          b.getClientRects().length && !b.disabled && (b.innerText.trim()===arguments[0] || b.title===arguments[0]));
          if(b){b.click();return true}"""
        until(lambda: js(script, label))

    def select(label, text):
        script = """const sel=[...document.querySelectorAll('select')].find(s=>s.getClientRects().length &&
          (s.getAttribute('aria-label')===arguments[0] || s.closest('label')?.innerText.startsWith(arguments[0])));
          const o=sel && [...sel.options].find(o=>o.textContent===arguments[1]);if(!o)return false;
          sel.value=o.value;sel.dispatchEvent(new Event('change',{bubbles:true}));return true"""
        until(lambda: js(script, label, text))

    button("Open…")
    command = lambda *args: subprocess.check_output(["xdotool", *args], text=True, timeout=10)
    window = command("search", "--sync", "--onlyvisible", "--name", "^Open Quark Project").splitlines()[-1]
    time.sleep(0.5)  # GTK creates the picker window before its filename entry is realized.
    command("windowfocus", window)
    command("key", "ctrl+l")
    time.sleep(0.25)
    command("key", "ctrl+a")
    command("type", "--clearmodifiers", str(doc))
    time.sleep(0.4)
    command("key", "Return")
    until(lambda: js("return document.body.innerText.includes(arguments[0])", doc.name))

    button("Asset Library")
    button("Episode audio")
    button("Add Episode audio to Episode 01: Pilot")
    button("Create title from assets…")
    select("Video stream", "Episode 02 (6s)")
    assert js("return [...document.querySelectorAll('.prepared-title label')].find(l=>l.innerText.startsWith('Title set')).querySelector('select').value") == "1"
    assert js("""const s=document.querySelector('[aria-label="Add subtitle track"]');
      return s.options[0].disabled && s.value===''""")
    select("Add audio track", "Episode audio")
    entry = js("""return document.querySelector('input[aria-label="Audio 1 language"]')""")
    element = session + "/element/" + next(iter(entry.values()))
    request(element + "/clear", {})
    request(element + "/value", {"text": "fr"})
    button("Create title")
    until(lambda: js("return !document.querySelector(\x27dialog.prepared-title[open]\x27)"))
    button("Build & Test")
    try:
        until(lambda: js("return document.body.innerText.includes('Use fr for this slot')"))
    except AssertionError as error:
        raise AssertionError(js("return document.body.innerText")) from error
    assert js("""const group=[...document.querySelectorAll('button')].find(b=>b.innerText==='Use fr for this slot').closest('section');
      return group.innerText.includes('Episode 01: Pilot') && group.innerText.includes('Episode 03: Finale') &&
      [...document.querySelectorAll('button')].find(b=>b.innerText==='Build DVD').disabled""")
    button("Use en for this slot")
    until(lambda: js("""return !document.body.innerText.includes('for this slot') &&
      [...document.querySelectorAll('button')].some(b=>b.innerText==='Build DVD' && !b.disabled)"""))
    print("Shared-slot conflict blocks mastering and the group language repair unblocks it.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory, socket.socket() as sock:
        folder = Path(directory)
        doc = fixture(folder)
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.close()
        env = dict(os.environ, GDK_BACKEND="x11", TAURI_WEBVIEW_AUTOMATION="true", GTK_USE_PORTAL="0",
                   XDG_CONFIG_HOME=str(folder / "config"), XDG_CACHE_HOME=str(folder / "cache"),
                   XDG_DATA_HOME=str(folder / "data"))
        driver = subprocess.Popen(["WebKitWebDriver", "--host=127.0.0.1", f"--port={port}"], env=env)
        try:
            exercise(f"http://127.0.0.1:{port}", doc)
        finally:
            driver.terminate()
            driver.wait(timeout=10)
