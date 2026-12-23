#!/usr/bin/env python3
from contextlib import contextmanager
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "desktop" / "Cargo.toml"
PASSWORD = secrets.token_urlsafe(24)


def free_port(kind):
    with socket.socket(socket.AF_INET, kind) as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def request(opener, base, path, method="GET", body=None):
    headers = {"Origin": base, "Sec-Fetch-Site": "same-origin"}
    data = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        data = json.dumps(body).encode()
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    with opener.open(req, timeout=5) as response:
        payload = response.read()
        return json.loads(payload) if payload else None


def wait_for_server(process, opener, base):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if process.poll() is not None:
            break
        try:
            request(opener, base, "/api/v1/bootstrap")
            return
        except (urllib.error.URLError, TimeoutError):
            time.sleep(0.1)
    raise RuntimeError("could not start the loopback Campfire fixture")


def seed(storage, base):
    def user(name):
        return {"user": {"name": name, "email_address": f"{name}@example.test", "password": PASSWORD}}

    admin = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    request(admin, base, "/api/v1/first_run", "POST", user("administrator"))
    room = request(admin, base, "/api/v1/rooms")["rooms"][0]["id"]
    request(admin, base, f"/rooms/{room}/voice", "PATCH", {"enabled": True})
    with sqlite3.connect(storage / "db" / "production.sqlite3") as connection:
        invite = connection.execute("SELECT join_code FROM accounts").fetchone()[0]
    guest = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    request(guest, base, f"/api/v1/join/{invite}", "POST", user("guest"))
    return room


@contextmanager
def voice_fixture(address="127.0.0.1", *, solid=False, turn=False):
    backend = Path(os.environ.get("CAMPFIRE_FIXTURE_SERVER", ROOT / "target" / "debug" / "campfire")).resolve()
    if not backend.is_file():
        build = 'CAMPFIRE_WEB_DIST="$PWD/web/dist" cargo build -p campfire' if solid else 'cargo build -p campfire'
        raise SystemExit(f"Build the server with {build} or set CAMPFIRE_FIXTURE_SERVER")
    port = free_port(socket.SOCK_STREAM)
    udp = free_port(socket.SOCK_DGRAM)
    base = f"http://127.0.0.1:{port}"
    with tempfile.TemporaryDirectory(prefix="campfire-desktop-smoke-") as temp:
        storage = Path(temp) / "storage"
        environment = {key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR", "SYSTEMROOT") if key in os.environ}
        environment.update(SECRET_KEY_BASE=secrets.token_hex(64), DISABLE_SSL="1", HTTP_PORT="0",
                           TARGET_PORT=str(port), TARGET_BIND="127.0.0.1", CAMPFIRE_STORAGE_PATH=str(storage),
                           CAMPFIRE_VOICE_BIND=f"{address}:{udp}", CAMPFIRE_VOICE_ADVERTISE=f"{address}:{udp}")
        if turn:
            turn_port = free_port(socket.SOCK_DGRAM)
            while turn_port == udp:
                turn_port = free_port(socket.SOCK_DGRAM)
            relay = f"{address}:{turn_port}"
            environment.update(CAMPFIRE_VOICE_TURN_BIND=relay, CAMPFIRE_VOICE_TURN_ADVERTISE=relay)
        if solid:
            environment['CAMPFIRE_SOLID_WEB'] = 'true'
        logfile = Path(temp) / "server.log"
        with logfile.open("wb") as log:
            process = subprocess.Popen([backend, "server"], cwd=ROOT, env=environment, stdout=log, stderr=subprocess.STDOUT)
        try:
            wait_for_server(process, urllib.request.build_opener(), base)
            room = seed(storage, base)
            fixture = dict(os.environ, CAMPFIRE_FIXTURE_ORIGIN=base, CAMPFIRE_FIXTURE_ROOM=str(room),
                           CAMPFIRE_FIXTURE_FIRST_EMAIL="administrator@example.test",
                           CAMPFIRE_FIXTURE_SECOND_EMAIL="guest@example.test", CAMPFIRE_FIXTURE_PASSWORD=PASSWORD)
            yield fixture
        except Exception:
            if solid and process.poll() is not None:
                print('For Solid, run npm --prefix web run build and CAMPFIRE_WEB_DIST="$PWD/web/dist" cargo build -p campfire')
            print(logfile.read_text(errors="replace")[-4000:])
            raise
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    with voice_fixture(turn=True) as fixture:
        subprocess.run(["cargo", "test", "--locked", "--manifest-path", str(MANIFEST), "--",
                        "--include-ignored", "--test-threads=1"], cwd=ROOT, env=fixture, check=True)
