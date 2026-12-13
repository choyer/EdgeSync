#!/usr/bin/env python3
"""EdgeSync Strava API v3 helper (Python standard library only, zero PyPI deps).

Handles Strava OAuth2 loopback login, automatic token refresh, athlete bike
listing, direct FIT uploads (`POST /api/v3/uploads`), and post-upload gear /
sport_type assignment (`PUT /api/v3/activities/{id}`).

All API credentials and tokens are stored privately (0600) inside the
supplied `--state-file`.
"""

from __future__ import annotations

import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import time
from typing import Any
from urllib.error import HTTPError, URLError
from urllib.parse import parse_qs, urlencode, urlparse
from urllib.request import Request, urlopen
import uuid

STRAVA_API = "https://www.strava.com/api/v3"
STRAVA_AUTH_URL = "https://www.strava.com/oauth/authorize"
STRAVA_TOKEN_URL = "https://www.strava.com/oauth/token"
DEFAULT_PORT = 8765


def http_request(
    method: str,
    url: str,
    *,
    headers: dict[str, str] | None = None,
    body: bytes | None = None,
    content_type: str | None = None,
    timeout: float = 20.0,
) -> tuple[int, str]:
    """Performs an HTTPS request using Python's stdlib and returns (status_code, text)."""
    req_headers = {"User-Agent": "EdgeSync/0.1"}
    if headers:
        req_headers.update(headers)
    if content_type:
        req_headers["Content-Type"] = content_type
    req = Request(url, data=body, headers=req_headers, method=method)
    try:
        with urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, raw
    except HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace") if exc.fp else str(exc)
        return exc.code, raw
    except URLError as exc:
        raise RuntimeError(f"Network error contacting Strava: {exc.reason}") from exc


def encode_multipart_formdata(
    fields: dict[str, str],
    file_field: str,
    filename: str,
    file_bytes: bytes,
) -> tuple[bytes, str]:
    """Builds a RFC 7578 multipart/form-data payload using only the Python stdlib."""
    boundary = f"----EdgeSync{uuid.uuid4().hex}"
    safe_name = filename.replace("\r", "").replace("\n", "").replace('"', "_")
    chunks: list[bytes] = []
    for key, value in fields.items():
        chunks.append(
            f"--{boundary}\r\n"
            f'Content-Disposition: form-data; name="{key}"\r\n\r\n'
            f"{value}\r\n".encode("utf-8")
        )
    chunks.append(
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="{file_field}"; filename="{safe_name}"\r\n'
        f"Content-Type: application/octet-stream\r\n\r\n".encode("utf-8")
    )
    chunks.append(file_bytes)
    chunks.append(f"\r\n--{boundary}--\r\n".encode("utf-8"))
    return b"".join(chunks), f"multipart/form-data; boundary={boundary}"


def emit(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload) + "\n")
    sys.stdout.flush()


def load_state(path: Path) -> dict[str, Any]:
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def save_state(path: Path, state: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    fd = os.open(str(tmp), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(state, fh, indent=2)
        os.replace(tmp, path)
    except Exception:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def ensure_fresh_token(path: Path, state: dict[str, Any]) -> str | None:
    access_token = state.get("access_token")
    refresh_token = state.get("refresh_token")
    expires_at = int(state.get("expires_at") or 0)
    client_id = str(state.get("client_id") or "").strip()
    client_secret = str(state.get("client_secret") or "").strip()

    if not access_token or not refresh_token:
        return None

    if expires_at > int(time.time()) + 300:
        return str(access_token)

    if not client_id or not client_secret:
        return None

    form_bytes = urlencode(
        {
            "client_id": client_id,
            "client_secret": client_secret,
            "grant_type": "refresh_token",
            "refresh_token": refresh_token,
        }
    ).encode("utf-8")
    status, text = http_request(
        "POST",
        STRAVA_TOKEN_URL,
        body=form_bytes,
        content_type="application/x-www-form-urlencoded",
        timeout=20.0,
    )
    if not (200 <= status < 300):
        raise RuntimeError(f"Strava token refresh failed ({status}): {text}")

    data = json.loads(text)
    state["access_token"] = data["access_token"]
    state["refresh_token"] = data.get("refresh_token", refresh_token)
    state["expires_at"] = int(data.get("expires_at", 0))
    save_state(path, state)
    return str(state["access_token"])


def fetch_athlete_and_bikes(token: str) -> tuple[str, list[dict[str, Any]]]:
    status, text = http_request(
        "GET",
        f"{STRAVA_API}/athlete",
        headers={"Authorization": f"Bearer {token}"},
        timeout=20.0,
    )
    if not (200 <= status < 300):
        raise RuntimeError(f"Strava athlete fetch failed ({status}): {text}")

    athlete = json.loads(text)
    first = str(athlete.get("firstname") or "").strip()
    last = str(athlete.get("lastname") or "").strip()
    name = f"{first} {last}".strip() or str(athlete.get("username") or "Strava Athlete")

    bikes = []
    for bike in athlete.get("bikes") or []:
        if not isinstance(bike, dict) or not bike.get("id"):
            continue
        raw_dist = bike.get("distance")
        distance_m = (
            float(raw_dist)
            if isinstance(raw_dist, (int, float)) and not isinstance(raw_dist, bool)
            else None
        )
        display_name = (
            str(bike.get("nickname") or "").strip()
            or str(bike.get("name") or "").strip()
            or str(bike["id"])
        )
        bikes.append(
            {
                "id": str(bike["id"]),
                "name": display_name,
                "primary": bool(bike.get("primary", False)),
                "gear_type": "BIKE",
                "status": "RETIRED" if bike.get("retired") else "ACTIVE",
                "distance_m": distance_m,
            }
        )
    return name, bikes


def cmd_status(path: Path) -> int:
    state = load_state(path)
    client_id = str(state.get("client_id") or "")
    has_secret = bool(str(state.get("client_secret") or "").strip())
    configured = bool(client_id and has_secret)

    try:
        token = ensure_fresh_token(path, state)
        if not token:
            emit(
                {
                    "ok": True,
                    "configured": configured,
                    "authenticated": False,
                    "client_id": client_id,
                    "has_secret": has_secret,
                    "bikes": state.get("bikes") or [],
                }
            )
            return 0

        athlete_name = state.get("athlete_name")
        bikes = state.get("bikes") or []
        try:
            athlete_name, bikes = fetch_athlete_and_bikes(token)
            state["athlete_name"] = athlete_name
            state["bikes"] = bikes
            save_state(path, state)
        except Exception:
            pass

        emit(
            {
                "ok": True,
                "configured": configured,
                "authenticated": True,
                "client_id": client_id,
                "has_secret": has_secret,
                "athlete_name": athlete_name or "Strava Athlete",
                "bikes": bikes,
            }
        )
        return 0
    except Exception as exc:
        emit(
            {
                "ok": True,
                "configured": configured,
                "authenticated": False,
                "client_id": client_id,
                "has_secret": has_secret,
                "bikes": [],
                "error": str(exc),
            }
        )
        return 0


def cmd_save_config(path: Path) -> int:
    raw = sys.stdin.readline()
    if not raw:
        emit({"ok": False, "error": "Missing Strava API config on stdin"})
        return 1
    try:
        payload = json.loads(raw)
        client_id = str(payload.get("client_id", "")).strip()
        client_secret = str(payload.get("client_secret", "")).strip()
    except Exception as exc:
        emit({"ok": False, "error": f"Invalid config payload: {exc}"})
        return 1

    state = load_state(path)
    state["client_id"] = client_id
    if client_secret:
        state["client_secret"] = client_secret
    save_state(path, state)
    emit(
        {
            "ok": True,
            "configured": bool(state.get("client_id") and state.get("client_secret")),
            "client_id": state.get("client_id", ""),
            "has_secret": bool(state.get("client_secret")),
        }
    )
    return 0


def cmd_connect(path: Path, port: int) -> int:
    state = load_state(path)
    client_id = str(state.get("client_id") or "").strip()
    client_secret = str(state.get("client_secret") or "").strip()
    if not client_id or not client_secret:
        emit(
            {
                "ok": False,
                "error": "Save your Strava Client ID and Client Secret in Settings first.",
            }
        )
        return 1

    redirect_uri = f"http://localhost:{port}/callback"
    oauth_state = secrets.token_urlsafe(16)
    params = urlencode(
        {
            "client_id": client_id,
            "response_type": "code",
            "redirect_uri": redirect_uri,
            "approval_prompt": "auto",
            "scope": "read,profile:read_all,activity:read_all,activity:write",
            "state": oauth_state,
        }
    )
    auth_url = f"{STRAVA_AUTH_URL}?{params}"

    result: dict[str, str | None] = {"code": None, "error": None}

    class CallbackHandler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            parsed = urlparse(self.path)
            if parsed.path != "/callback":
                self.send_response(404)
                self.end_headers()
                return
            qs = parse_qs(parsed.query)
            returned_state = (qs.get("state") or [None])[0]
            if returned_state != oauth_state:
                result["error"] = "OAuth state mismatch (CSRF check failed)"
                body = b"<html><body><h2>Authorization rejected (state mismatch).</h2></body></html>"
            elif "error" in qs:
                result["error"] = qs["error"][0]
                body = b"<html><body><h2>Strava authorization cancelled.</h2><p>You can close this tab.</p></body></html>"
            elif "code" in qs:
                result["code"] = qs["code"][0]
                body = b"<html><body><h2>EdgeSync connected to Strava!</h2><p>You can close this tab and return to EdgeSync.</p></body></html>"
            else:
                result["error"] = "Missing OAuth authorization code"
                body = b"<html><body><h2>Missing authorization code.</h2></body></html>"

            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, format: str, *args: Any) -> None:
            pass

    try:
        server = HTTPServer(("127.0.0.1", port), CallbackHandler)
    except OSError as exc:
        emit({"ok": False, "error": f"Could not listen on localhost:{port}: {exc}"})
        return 1

    server.timeout = 180.0
    emit({"event": "auth_url", "url": auth_url})
    try:
        subprocess.Popen(
            ["xdg-open", auth_url],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        pass

    try:
        deadline = time.time() + 180.0
        while result["code"] is None and result["error"] is None and time.time() < deadline:
            server.handle_request()
    finally:
        server.server_close()

    if result["error"]:
        emit({"ok": False, "error": f"Strava authorization failed: {result['error']}"})
        return 1
    if not result["code"]:
        emit({"ok": False, "error": "Timed out waiting for Strava OAuth callback."})
        return 1

    try:
        form_bytes = urlencode(
            {
                "client_id": client_id,
                "client_secret": client_secret,
                "code": result["code"],
                "grant_type": "authorization_code",
            }
        ).encode("utf-8")
        status, text = http_request(
            "POST",
            STRAVA_TOKEN_URL,
            body=form_bytes,
            content_type="application/x-www-form-urlencoded",
            timeout=20.0,
        )
        if not (200 <= status < 300):
            emit(
                {
                    "ok": False,
                    "error": f"Strava token exchange failed ({status}): {text}",
                }
            )
            return 1

        data = json.loads(text)
        state["access_token"] = data["access_token"]
        state["refresh_token"] = data["refresh_token"]
        state["expires_at"] = int(data.get("expires_at", 0))
        athlete_name, bikes = fetch_athlete_and_bikes(state["access_token"])
        state["athlete_name"] = athlete_name
        state["bikes"] = bikes
        save_state(path, state)

        emit(
            {
                "ok": True,
                "authenticated": True,
                "athlete_name": athlete_name,
                "bikes": bikes,
            }
        )
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def cmd_refresh_gear(path: Path) -> int:
    state = load_state(path)
    try:
        token = ensure_fresh_token(path, state)
        if not token:
            emit({"ok": False, "error": "Not connected to Strava"})
            return 1
        athlete_name, bikes = fetch_athlete_and_bikes(token)
        state["athlete_name"] = athlete_name
        state["bikes"] = bikes
        save_state(path, state)
        emit({"ok": True, "athlete_name": athlete_name, "bikes": bikes})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def cmd_disconnect(path: Path) -> int:
    state = load_state(path)
    for key in ("access_token", "refresh_token", "expires_at", "athlete_name", "bikes"):
        state.pop(key, None)
    save_state(path, state)
    emit({"ok": True})
    return 0


def cmd_upload(
    path: Path,
    fit_path: Path,
    title: str | None,
    description: str | None,
    sport_type: str | None,
    gear_id: str | None,
    commute: bool,
    trainer: bool,
) -> int:
    if not fit_path.is_file():
        emit({"ok": False, "error": f"File not found: {fit_path}"})
        return 1

    state = load_state(path)
    try:
        token = ensure_fresh_token(path, state)
        if not token:
            emit({"ok": False, "error": "Not connected to Strava"})
            return 1

        headers = {"Authorization": f"Bearer {token}"}
        form: dict[str, str] = {
            "data_type": "fit",
            "commute": "1" if commute else "0",
            "trainer": "1" if trainer else "0",
        }
        if title and title.strip():
            form["name"] = title.strip()
        if description and description.strip():
            form["description"] = description.strip()

        payload, content_type = encode_multipart_formdata(
            form,
            "file",
            fit_path.name,
            fit_path.read_bytes(),
        )
        status, text = http_request(
            "POST",
            f"{STRAVA_API}/uploads",
            headers=headers,
            body=payload,
            content_type=content_type,
            timeout=60.0,
        )

        if not (200 <= status < 300):
            if status == 409 or "duplicate" in text.lower():
                emit({"ok": True, "duplicate": True, "activity_id": None})
                return 0
            emit({"ok": False, "error": f"Strava upload failed ({status}): {text}"})
            return 1

        upload_data = json.loads(text)
        upload_id = upload_data.get("id")
        activity_id = upload_data.get("activity_id")
        err_text = str(upload_data.get("error") or "")

        # Poll Strava upload processing until activity_id is ready
        if upload_id and not activity_id and not err_text:
            for _ in range(15):
                time.sleep(1.5)
                poll_status, poll_text = http_request(
                    "GET",
                    f"{STRAVA_API}/uploads/{upload_id}",
                    headers=headers,
                    timeout=20.0,
                )
                if not (200 <= poll_status < 300):
                    break
                pdata = json.loads(poll_text)
                err_text = str(pdata.get("error") or "")
                activity_id = pdata.get("activity_id")
                if activity_id or err_text:
                    break

        if err_text:
            if "duplicate" in err_text.lower():
                emit({"ok": True, "duplicate": True, "activity_id": None})
                return 0
            emit({"ok": False, "error": f"Strava processing error: {err_text}"})
            return 1

        # Apply gear_id and sport_type via PUT /activities/{id}
        warning = None
        if activity_id:
            update_body: dict[str, Any] = {}
            if title and title.strip():
                update_body["name"] = title.strip()
            if description and description.strip():
                update_body["description"] = description.strip()
            if sport_type and sport_type.strip():
                update_body["sport_type"] = sport_type.strip()
            if gear_id and gear_id.strip():
                update_body["gear_id"] = gear_id.strip()
            update_body["commute"] = commute
            update_body["trainer"] = trainer

            if update_body:
                put_status, _ = http_request(
                    "PUT",
                    f"{STRAVA_API}/activities/{activity_id}",
                    headers=headers,
                    body=json.dumps(update_body).encode("utf-8"),
                    content_type="application/json",
                    timeout=20.0,
                )
                if not (200 <= put_status < 300):
                    warning = f"Uploaded, but failed to set metadata/bike ({put_status})"

        emit(
            {
                "ok": True,
                "duplicate": False,
                "activity_id": str(activity_id) if activity_id else None,
                "warning": warning,
            }
        )
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def main() -> int:
    parser = argparse.ArgumentParser(description="EdgeSync Strava API v3 helper")
    parser.add_argument("--state-file", required=True, type=Path)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("status")
    sub.add_parser("save-config")
    conn = sub.add_parser("connect")
    conn.add_argument("--port", type=int, default=DEFAULT_PORT)
    sub.add_parser("refresh-gear")
    sub.add_parser("disconnect")
    up = sub.add_parser("upload")
    up.add_argument("file", type=Path)
    up.add_argument("--title", default=None)
    up.add_argument("--description", default=None)
    up.add_argument("--sport-type", default=None)
    up.add_argument("--gear-id", default=None)
    up.add_argument("--commute", action="store_true")
    up.add_argument("--trainer", action="store_true")

    args = parser.parse_args()
    if args.command == "status":
        return cmd_status(args.state_file)
    if args.command == "save-config":
        return cmd_save_config(args.state_file)
    if args.command == "connect":
        return cmd_connect(args.state_file, args.port)
    if args.command == "refresh-gear":
        return cmd_refresh_gear(args.state_file)
    if args.command == "disconnect":
        return cmd_disconnect(args.state_file)
    if args.command == "upload":
        return cmd_upload(
            args.state_file,
            args.file,
            title=args.title,
            description=args.description,
            sport_type=args.sport_type,
            gear_id=args.gear_id,
            commute=args.commute,
            trainer=args.trainer,
        )
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
