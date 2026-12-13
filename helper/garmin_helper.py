#!/usr/bin/env -S uv run --locked --script
# /// script
# requires-python = ">=3.12"
# dependencies = [
#   "garminconnect==0.3.22",
#   "curl-cffi==0.17.1",
# ]
# ///
"""EdgeSync Garmin Connect helper.

Communicates with the Rust GUI over newline-delimited JSON on stdin/stdout.
Never writes plaintext passwords to disk; only stores Garmin session tokens in
the user-private token directory supplied via --token-dir.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
import sys
from pathlib import Path
from typing import Any


def emit(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload) + "\n")
    sys.stdout.flush()


def ensure_private_dir(path: Path) -> None:
    path.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(path, 0o700)
    except OSError:
        pass


def load_saved_client(token_dir: Path):
    from garminconnect import Garmin

    if not token_dir.exists() or not any(token_dir.iterdir()):
        return None

    client = Garmin()
    client.login(str(token_dir))
    return client


def fetch_profile_name(client) -> str:
    for attr in ("display_name", "full_name"):
        val = getattr(client, attr, None)
        if isinstance(val, str) and val.strip():
            return val.strip()
    try:
        name = client.get_full_name()
        if isinstance(name, str) and name.strip():
            return name.strip()
    except Exception:
        pass
    return "Garmin Connect User"


def cmd_status(token_dir: Path) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": True, "authenticated": False})
            return 0
        emit(
            {
                "ok": True,
                "authenticated": True,
                "display_name": fetch_profile_name(client),
            }
        )
        return 0
    except Exception as exc:
        emit({"ok": True, "authenticated": False, "error": str(exc)})
        return 0


def cmd_login(token_dir: Path) -> int:
    from garminconnect import Garmin

    raw = sys.stdin.readline()
    if not raw:
        emit({"ok": False, "error": "Missing credentials on stdin"})
        return 1

    try:
        creds = json.loads(raw)
        email = str(creds.get("email", "")).strip()
        password = str(creds.get("password", ""))
    except Exception as exc:
        emit({"ok": False, "error": f"Invalid credential payload: {exc}"})
        return 1

    if not email or not password:
        emit({"ok": False, "error": "Email and password are required"})
        return 1

    ensure_private_dir(token_dir)

    def prompt_mfa() -> str:
        emit({"event": "mfa_required"})
        line = sys.stdin.readline()
        if not line:
            raise RuntimeError("MFA cancelled")
        data = json.loads(line)
        if data.get("cancel"):
            raise RuntimeError("MFA cancelled")
        code = str(data.get("mfa_code", "")).strip()
        if not code:
            raise RuntimeError("Empty MFA code")
        return code

    try:
        client = Garmin(email=email, password=password, prompt_mfa=prompt_mfa)
        client.login()

        # Save session tokens into token_dir using whichever API the installed
        # python-garminconnect version exposes (v0.3.x client.client.dump or
        # legacy garth.dump).
        saved = False
        inner = getattr(client, "client", None)
        if inner is not None and hasattr(inner, "dump"):
            inner.dump(str(token_dir))
            saved = True
        elif hasattr(client, "garth") and hasattr(client.garth, "dump"):
            client.garth.dump(str(token_dir))
            saved = True

        if not saved:
            # Some 0.3.x versions persist directly when login(tokenstore) is called
            # or expose save_tokens.
            if hasattr(client, "save_tokens"):
                client.save_tokens(str(token_dir))
                saved = True

        emit(
            {
                "ok": True,
                "authenticated": True,
                "display_name": fetch_profile_name(client),
                "tokens_saved": saved,
            }
        )
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def cmd_upload(
    token_dir: Path,
    fit_path: Path,
    title: str | None = None,
    description: str | None = None,
    gear_uuid: str | None = None,
) -> int:
    if not fit_path.is_file():
        emit({"ok": False, "error": f"File not found: {fit_path}"})
        return 1

    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        result = client.upload_activity(str(fit_path))

        # Re-save refreshed tokens if possible
        inner = getattr(client, "client", None)
        if inner is not None and hasattr(inner, "dump"):
            try:
                inner.dump(str(token_dir))
            except Exception:
                pass

        duplicate = False
        activity_id: str | None = None
        failure_messages: list[str] = []
        if isinstance(result, dict):
            detailed = result.get("detailedImportResult", result)
            if isinstance(detailed, dict):
                failures = detailed.get("failures") or []
                for failure in failures:
                    messages = failure.get("messages") or []
                    for msg in messages:
                        content = str(msg.get("content", "")).strip()
                        if str(msg.get("code")) == "202" or "duplicate" in content.lower():
                            duplicate = True
                        elif content:
                            failure_messages.append(content)
                successes = detailed.get("successes") or []
                if successes and isinstance(successes[0], dict):
                    raw_id = successes[0].get("internalId")
                    if raw_id is not None:
                        activity_id = str(raw_id)
                if failures and not duplicate and not successes:
                    err_detail = "; ".join(failure_messages) or "Garmin Connect reported an import failure"
                    emit({"ok": False, "error": err_detail})
                    return 1

        metadata_warnings: list[str] = []
        if activity_id and not duplicate:
            if title and title.strip():
                try:
                    client.set_activity_name(activity_id, title.strip())
                except Exception as exc:
                    metadata_warnings.append(f"title: {exc}")
            if description and description.strip():
                try:
                    client.set_activity_description(activity_id, description.strip())
                except Exception as exc:
                    metadata_warnings.append(f"description: {exc}")
            if gear_uuid and gear_uuid.strip():
                try:
                    client.add_gear_to_activity(gear_uuid.strip(), activity_id)
                except Exception as exc:
                    metadata_warnings.append(f"gear: {exc}")

        emit(
            {
                "ok": True,
                "duplicate": duplicate,
                "activity_id": activity_id,
                "warning": "; ".join(metadata_warnings) if metadata_warnings else None,
            }
        )
        return 0
    except Exception as exc:
        msg = str(exc)
        if "409" in msg or "duplicate" in msg.lower():
            emit({"ok": True, "duplicate": True, "activity_id": None})
            return 0
        emit({"ok": False, "error": msg})
        return 1


def cmd_list_gear(token_dir: Path) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        raw_gear: list[Any] = []
        try:
            res = client.get_gear_list(limit=100, gear_statuses=["active"])
            if isinstance(res, list):
                raw_gear = res
        except Exception:
            pass

        if not raw_gear:
            try:
                res = client.get_gear_list(limit=100)
                if isinstance(res, list):
                    raw_gear = res
            except Exception:
                pass

        gear = []
        for item in raw_gear:
            if not isinstance(item, dict):
                continue
            uuid = item.get("uuid")
            if not uuid:
                continue
            name = (
                item.get("displayName")
                or item.get("customMakeModel")
                or f"{item.get('gearMakeName', '')} {item.get('gearModelName', '')}".strip()
                or str(uuid)
            )
            gear_type = str(item.get("gearTypeName") or "")
            gear.append({"id": str(uuid), "name": str(name), "gear_type": gear_type})

        emit({"ok": True, "gear": gear})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def parse_garmin_start_utc(activity: dict[str, Any]) -> int | None:
    begin_ms = activity.get("beginTimestamp")
    if isinstance(begin_ms, (int, float)) and begin_ms > 0:
        return int(begin_ms // 1000)

    raw_gmt = activity.get("startTimeGMT")
    if isinstance(raw_gmt, str) and raw_gmt.strip():
        text = raw_gmt.strip().replace("T", " ").rstrip("Z")
        for fmt in ("%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M:%S.%f"):
            try:
                dt = datetime.strptime(text, fmt).replace(tzinfo=timezone.utc)
                return int(dt.timestamp())
            except ValueError:
                continue
    return None


def cmd_list_activities(token_dir: Path, start_date: str, end_date: str) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        raw_list = client.get_activities_by_date(start_date, end_date) or []

        inner = getattr(client, "client", None)
        if inner is not None and hasattr(inner, "dump"):
            try:
                inner.dump(str(token_dir))
            except Exception:
                pass

        activities = []
        for item in raw_list:
            if not isinstance(item, dict):
                continue
            start_utc = parse_garmin_start_utc(item)
            if start_utc is None:
                continue
            raw_id = item.get("activityId")
            activities.append(
                {
                    "activity_id": str(raw_id) if raw_id is not None else None,
                    "name": item.get("activityName") or "",
                    "start_utc_secs": start_utc,
                    "duration_secs": item.get("duration"),
                    "distance_m": item.get("distance"),
                }
            )

        emit({"ok": True, "activities": activities})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def cmd_logout(token_dir: Path) -> int:
    try:
        if token_dir.exists():
            for child in token_dir.iterdir():
                if child.is_file() or child.is_symlink():
                    child.unlink(missing_ok=True)
        emit({"ok": True})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": str(exc)})
        return 1


def main() -> int:
    parser = argparse.ArgumentParser(description="EdgeSync Garmin Connect helper")
    parser.add_argument("--token-dir", required=True, type=Path)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("status")
    sub.add_parser("login")
    sub.add_parser("logout")
    up = sub.add_parser("upload")
    up.add_argument("file", type=Path)
    up.add_argument("--title", default=None)
    up.add_argument("--description", default=None)
    up.add_argument("--gear-uuid", default=None)
    sub.add_parser("list-gear")
    ls = sub.add_parser("list-activities")
    ls.add_argument("--start-date", required=True)
    ls.add_argument("--end-date", required=True)

    args = parser.parse_args()
    if args.command == "status":
        return cmd_status(args.token_dir)
    if args.command == "login":
        return cmd_login(args.token_dir)
    if args.command == "logout":
        return cmd_logout(args.token_dir)
    if args.command == "upload":
        return cmd_upload(
            args.token_dir,
            args.file,
            title=args.title,
            description=args.description,
            gear_uuid=args.gear_uuid,
        )
    if args.command == "list-gear":
        return cmd_list_gear(args.token_dir)
    if args.command == "list-activities":
        return cmd_list_activities(args.token_dir, args.start_date, args.end_date)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
