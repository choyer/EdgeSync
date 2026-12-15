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
import urllib.parse
import urllib.request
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


def _is_safe_https_url(url: str) -> bool:
    if not isinstance(url, str):
        return False
    parsed = urllib.parse.urlparse(url)
    host = (parsed.hostname or "").lower()
    if parsed.scheme != "https" or not host:
        return False
    if host in ("localhost", "127.0.0.1", "::1") or host.endswith(".local"):
        return False
    return True


def _write_private_atomic(target: Path, data: bytes) -> None:
    tmp = target.with_name(f".{target.name}.{os.getpid()}.tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
        tmp.replace(target)
    except Exception:
        tmp.unlink(missing_ok=True)
        raise


def _download_avatar(url: str, token_dir: Path) -> str | None:
    if not _is_safe_https_url(url):
        return None
    avatar_file = token_dir / "avatar.img"
    url_marker = token_dir / "avatar_url.txt"
    try:
        if avatar_file.is_file() and url_marker.is_file():
            cached_url = url_marker.read_text(encoding="utf-8").strip()
            if cached_url == url and avatar_file.stat().st_size > 0:
                return str(avatar_file)
    except OSError:
        pass

    try:
        ensure_private_dir(token_dir)
        req = urllib.request.Request(url, headers={"User-Agent": "EdgeSync"})
        with urllib.request.urlopen(req, timeout=6) as resp:
            if not _is_safe_https_url(resp.geturl()):
                return None
            data = resp.read(5 * 1024 * 1024 + 1)
        if not data or len(data) > 5 * 1024 * 1024:
            return None
        _write_private_atomic(avatar_file, data)
        _write_private_atomic(url_marker, (url + "\n").encode("utf-8"))
        return str(avatar_file)
    except Exception:
        return str(avatar_file) if avatar_file.is_file() else None


def fetch_user_profile(client: Any, token_dir: Path) -> dict[str, Any]:
    social: dict[str, Any] = {}
    try:
        inner = getattr(client, "client", None)
        if inner is not None and hasattr(inner, "connectapi"):
            res = inner.connectapi("/userprofile-service/socialProfile")
            if isinstance(res, dict):
                social = res
    except Exception:
        pass

    def _clean(val: Any) -> str | None:
        if isinstance(val, str) and val.strip():
            return val.strip()
        return None

    full_name = _clean(social.get("fullName"))
    social_display = _clean(social.get("displayName"))
    username = _clean(social.get("userName"))

    display_name = full_name or social_display or username
    if not display_name:
        for attr in ("full_name", "display_name"):
            display_name = _clean(getattr(client, attr, None))
            if display_name:
                break
    if not display_name:
        try:
            display_name = _clean(client.get_full_name())
        except Exception:
            pass
    if not display_name:
        display_name = "Garmin Connect User"

    # Prefer showing username separately only when distinct from the primary display name.
    shown_username = username
    if shown_username and shown_username.lower() == display_name.lower():
        shown_username = None

    location = _clean(social.get("location"))
    raw_level = social.get("userLevel")
    user_level = int(raw_level) if isinstance(raw_level, (int, float)) and raw_level > 0 else None

    avatar_url = (
        _clean(social.get("profileImageUrlLarge"))
        or _clean(social.get("profileImageUrlMedium"))
        or _clean(social.get("profileImageUrlSmall"))
    )
    avatar_path = _download_avatar(avatar_url, token_dir) if avatar_url else None

    return {
        "display_name": display_name,
        "username": shown_username,
        "location": location,
        "user_level": user_level,
        "avatar_path": avatar_path,
    }


def cmd_status(token_dir: Path) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": True, "authenticated": False})
            return 0
        profile = fetch_user_profile(client, token_dir)
        emit(
            {
                "ok": True,
                "authenticated": True,
                "display_name": profile["display_name"],
                "profile": profile,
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

        profile = fetch_user_profile(client, token_dir)
        emit(
            {
                "ok": True,
                "authenticated": True,
                "display_name": profile["display_name"],
                "profile": profile,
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
                gid = gear_uuid.strip()
                try:
                    client.add_gear_to_activity(gid, activity_id)
                except Exception as exc:
                    if "-" in gid:
                        try:
                            client.add_gear_to_activity(gid.replace("-", ""), activity_id)
                        except Exception as exc2:
                            metadata_warnings.append(f"gear: {exc2}")
                    else:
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


def _normalize_gear_item(item: dict[str, Any]) -> dict[str, Any] | None:
    uuid = item.get("uuid")
    if not uuid:
        return None

    def _pick(*keys: str) -> str:
        for key in keys:
            val = item.get(key)
            if isinstance(val, str) and val.strip():
                return val.strip()
        return ""

    def _pick_num_from(src: dict[str, Any], *keys: str) -> float | None:
        for key in keys:
            val = src.get(key)
            if isinstance(val, (int, float)) and not isinstance(val, bool):
                return float(val)
        return None

    def _pick_num(*keys: str) -> float | None:
        found = _pick_num_from(item, *keys)
        if found is not None:
            return found
        for nested_key in ("usage", "stats", "gearStats"):
            nested = item.get(nested_key)
            if isinstance(nested, dict):
                found = _pick_num_from(nested, *keys)
                if found is not None:
                    return found
        return None

    name = (
        _pick("name", "displayName")
        or _pick("model", "gearModelName", "customMakeModel")
        or _pick("brand", "gearMakeName")
        or str(uuid)
    )
    brand = _pick("brand", "gearMakeName")
    model = _pick("model", "gearModelName", "customMakeModel")
    gear_type = _pick("gearType", "gearTypeName") or "OTHER"
    raw_status = _pick("status", "gearStatus", "gearStatusName").upper()
    if raw_status not in {"ACTIVE", "RETIRED"}:
        raw_status = "RETIRED" if item.get("retired") else "ACTIVE"
    first_use_date = _pick("firstUseDate", "dateBegin")
    if len(first_use_date) >= 10:
        first_use_date = first_use_date[:10]
    distance_m = _pick_num(
        "totalDistanceMeters",
        "currentUsageDistanceMeters",
        "usageDistanceMeters",
        "usedDistanceMeters",
        "distanceMeters",
        "totalDistance",
        "distance",
    )
    max_distance_m = _pick_num("maxUsageDistanceMeters", "maximumMeters")
    if max_distance_m is not None and max_distance_m <= 0:
        max_distance_m = None
    notes = _pick("notes")

    return {
        "id": str(uuid),
        "name": name,
        "gear_type": gear_type,
        "brand": brand,
        "model": model,
        "status": raw_status,
        "first_use_date": first_use_date,
        "distance_m": distance_m,
        "max_distance_m": max_distance_m,
        "notes": notes,
    }


def _fetch_gear_distance_m(client: Any, gear_uuid: str) -> float | None:
    candidates = [gear_uuid]
    if "-" in gear_uuid:
        candidates.append(gear_uuid.replace("-", ""))

    for gid in candidates:
        try:
            stats = client.get_gear_stats(gid)
        except Exception:
            stats = None
        if not isinstance(stats, dict) or not stats:
            continue
        for key in (
            "totalDistance",
            "totalDistanceMeters",
            "usageDistanceMeters",
            "distanceMeters",
            "distance",
        ):
            val = stats.get(key)
            if isinstance(val, (int, float)) and not isinstance(val, bool):
                return float(val)
    return None


def _format_api_error(exc: Exception) -> str:
    """Include Garmin's safe HTTP 4xx/5xx validation detail when available."""
    base = str(exc).strip() or exc.__class__.__name__
    resp = getattr(exc, "response", None)
    if resp is None:
        return base

    detail = ""
    try:
        data = resp.json()
        detail = _extract_error_detail(data)
    except Exception:
        text = getattr(resp, "text", None)
        if isinstance(text, str):
            stripped = " ".join(text.split())
            if stripped and not stripped.startswith("<"):
                detail = stripped[:240]

    if detail:
        # Strip any accidental bearer/cookie token strings before surfacing to UI.
        lower = detail.lower()
        if any(tok in lower for tok in ("bearer ", "jwt_web", "cookie:", "authorization")):
            return base
        if detail.lower() not in base.lower():
            return f"{base} — {detail}"
    return base


def _extract_error_detail(data: Any) -> str:
    if isinstance(data, str):
        return " ".join(data.split())[:240]
    if isinstance(data, list):
        parts = [_extract_error_detail(item) for item in data[:4]]
        return "; ".join(p for p in parts if p)[:240]
    if not isinstance(data, dict):
        return ""

    parts: list[str] = []
    for key in ("message", "errorMessage", "detail", "error", "title", "content"):
        val = data.get(key)
        if isinstance(val, str) and val.strip():
            parts.append(val.strip())
        elif isinstance(val, dict):
            nested = _extract_error_detail(val)
            if nested:
                parts.append(nested)

    for list_key in ("fieldErrors", "validationErrors", "violations", "errors", "messages"):
        entries = data.get(list_key)
        if isinstance(entries, list):
            for entry in entries[:4]:
                if isinstance(entry, str) and entry.strip():
                    parts.append(entry.strip())
                elif isinstance(entry, dict):
                    field = (
                        entry.get("field")
                        or entry.get("property")
                        or entry.get("path")
                        or entry.get("parameter")
                        or ""
                    )
                    msg = (
                        entry.get("message")
                        or entry.get("defaultMessage")
                        or entry.get("errorMessage")
                        or entry.get("reason")
                        or entry.get("error")
                        or ""
                    )
                    if field and msg:
                        parts.append(f"{field}: {msg}")
                    elif msg:
                        parts.append(str(msg))

    if parts:
        deduped: list[str] = []
        for part in parts:
            if part not in deduped:
                deduped.append(part)
        return "; ".join(deduped)[:240]

    # Small unknown JSON error dict (e.g. {"code": "...", "reason": "..."}): keep safe scalar fields.
    safe_pairs: list[str] = []
    for k, v in data.items():
        lk = str(k).lower()
        if any(s in lk for s in ("token", "secret", "cookie", "password", "auth", "session")):
            continue
        if isinstance(v, (str, int, float, bool)) and str(v).strip():
            safe_pairs.append(f"{k}={v}")
    return ", ".join(safe_pairs[:6])[:240]


_GEAR_TYPE_ALIAS_GROUPS: dict[str, tuple[str, ...]] = {
    "BIKE": ("BIKE", "BIKES", "CYCLING", "BICYCLE"),
    "BIKES": ("BIKES", "BIKE", "CYCLING", "BICYCLE"),
    "BICYCLE": ("BIKE", "BIKES", "BICYCLE", "CYCLING"),
    "CYCLING": ("CYCLING", "BIKE", "BIKES", "BICYCLE"),
    "SHOES": ("SHOES", "SHOE", "RUNNING_SHOES"),
    "SHOE": ("SHOES", "SHOE", "RUNNING_SHOES"),
    "SWIM": ("SWIM", "SWIMMING"),
    "SWIMMING": ("SWIMMING", "SWIM"),
    "SNOW": ("SNOW", "SKIS", "SKI", "SNOWBOARD"),
    "OTHER": ("OTHER",),
}


def _normalize_gear_type_key(value: str) -> str:
    cleaned = "".join(ch if ch.isalnum() else "_" for ch in value.strip().upper())
    while "__" in cleaned:
        cleaned = cleaned.replace("__", "_")
    return cleaned.strip("_")


def _gear_type_candidates(client: Any, requested: str) -> list[str]:
    """Resolve Garmin's wire gearType string using live gear metadata plus safe aliases."""
    req = _normalize_gear_type_key(requested) or "OTHER"
    aliases = _GEAR_TYPE_ALIAS_GROUPS.get(req, (req,))
    alias_set = set(aliases)
    candidates: list[str] = []

    def _add(val: str) -> None:
        norm = _normalize_gear_type_key(val)
        if norm and norm not in candidates:
            candidates.append(norm)

    # 1. Ask Garmin's gear-types catalogue first so we prefer its exact wire enum key.
    try:
        raw_types = client.get_gear_types()
        if isinstance(raw_types, list):
            for entry in raw_types:
                if not isinstance(entry, dict):
                    continue
                for key in ("gearType", "gearTypeKey", "typeKey", "key", "gearTypeName", "name"):
                    val = entry.get(key)
                    if isinstance(val, str):
                        norm = _normalize_gear_type_key(val)
                        if norm in alias_set:
                            _add(norm)
    except Exception:
        pass

    # 2. Check existing user gear on /gear/v2/list if catalogue didn't identify a match.
    if not candidates:
        try:
            existing = client.get_gear_list(limit=25, gear_statuses=["ACTIVE", "RETIRED"])
            if isinstance(existing, list):
                for item in existing:
                    if not isinstance(item, dict):
                        continue
                    val = item.get("gearType")
                    if isinstance(val, str):
                        norm = _normalize_gear_type_key(val)
                        if norm in alias_set:
                            _add(norm)
        except Exception:
            pass

    for alias in aliases:
        _add(alias)
    return candidates


def _is_http_400(exc: Exception) -> bool:
    resp = getattr(exc, "response", None)
    if getattr(resp, "status_code", None) == 400:
        return True
    return "400" in str(exc)


def _error_blames_non_type_field(err_text: str) -> bool:
    low = err_text.lower()
    if "geartype" in low or "gear_type" in low or "enum" in low:
        return False
    return any(
        tok in low
        for tok in (
            "brand",
            "model",
            "name",
            "firstusedate",
            "first_use_date",
            "date",
            "notes",
            "length",
            "size",
            "character",
            "maxusage",
            "distance",
        )
    )


def _save_refreshed_tokens(client: Any, token_dir: Path) -> None:
    inner = getattr(client, "client", None)
    if inner is not None and hasattr(inner, "dump"):
        try:
            inner.dump(str(token_dir))
        except Exception:
            pass


def cmd_list_gear(token_dir: Path) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        raw_gear: list[Any] = []
        # Request both ACTIVE and RETIRED so the Gear table's "Show retired" toggle works cleanly.
        try:
            res = client.get_gear_list(limit=100, gear_statuses=["ACTIVE", "RETIRED"])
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

        _save_refreshed_tokens(client, token_dir)

        gear = []
        for item in raw_gear:
            if not isinstance(item, dict):
                continue
            normalized = _normalize_gear_item(item)
            if normalized is None:
                continue
            # Garmin's /gear/v2/list often omits usage totals; query /gear/stats/{uuid}
            # (retrying undashed UUID for legacy stats endpoint compatibility).
            if normalized["distance_m"] is None:
                stats_dist = _fetch_gear_distance_m(client, normalized["id"])
                if stats_dist is not None:
                    normalized["distance_m"] = stats_dist
            gear.append(normalized)

        emit({"ok": True, "gear": gear})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": _format_api_error(exc)})
        return 1


def cmd_create_gear(token_dir: Path) -> int:
    raw = sys.stdin.readline()
    if not raw:
        emit({"ok": False, "error": "Missing gear JSON payload on stdin"})
        return 1
    try:
        payload = json.loads(raw)
        gear_type = str(payload.get("gear_type") or "BIKE").strip().upper()
        name = str(payload.get("name") or "").strip()
        brand = str(payload.get("brand") or "Other").strip() or "Other"
        model = str(payload.get("model") or name).strip() or name
        first_use_date = str(payload.get("first_use_date") or "").strip()
        if not first_use_date:
            first_use_date = datetime.now(timezone.utc).strftime("%Y-%m-%d")
        notes_clean = str(payload.get("notes") or "").strip()
        # Garmin's Bean Validation enforces `@Size(min=1, max=2000)` on `notes`,
        # so an empty string fails HTTP 400 while JSON `null` (Python `None`) is accepted.
        notes_arg: Any = notes_clean[:2000] if notes_clean else None
        max_km = payload.get("max_distance_km")
        max_usage_distance_km = (
            float(max_km) if isinstance(max_km, (int, float)) and max_km > 0 else None
        )

        if not name:
            emit({"ok": False, "error": "Nickname is required."})
            return 1

        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        candidates = _gear_type_candidates(client, gear_type)
        last_exc: Exception | None = None
        for idx, candidate_type in enumerate(candidates):
            try:
                client.create_gear(
                    gear_type=candidate_type,
                    brand=brand,
                    model=model,
                    name=name,
                    first_use_date=first_use_date,
                    usage_type="DISTANCE",
                    max_usage_distance_km=max_usage_distance_km,
                    notes=notes_arg,
                )
                last_exc = None
                break
            except Exception as exc:
                last_exc = exc
                formatted = _format_api_error(exc)
                if idx + 1 < len(candidates) and _is_http_400(exc) and not _error_blames_non_type_field(formatted):
                    continue
                raise

        if last_exc is not None:
            raise last_exc

        _save_refreshed_tokens(client, token_dir)
        emit({"ok": True})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": _format_api_error(exc)})
        return 1


def cmd_update_gear(token_dir: Path, gear_uuid: str) -> int:
    raw = sys.stdin.readline()
    if not raw:
        emit({"ok": False, "error": "Missing gear JSON payload on stdin"})
        return 1
    try:
        payload = json.loads(raw)
        gear_type = str(payload.get("gear_type") or "").strip().upper() or None
        name = str(payload.get("name") or "").strip() or None
        brand = str(payload.get("brand") or "").strip() or None
        model = str(payload.get("model") or "").strip() or None
        first_use_date = str(payload.get("first_use_date") or "").strip() or None
        notes_clean = str(payload.get("notes") or "").strip()
        notes_arg: str | None = notes_clean[:2000] if notes_clean else None
        max_km = payload.get("max_distance_km")
        max_usage_distance_km = (
            float(max_km) if isinstance(max_km, (int, float)) and max_km > 0 else 0.0
        )

        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        # If the user cleared a previously populated note, Garmin rejects `notes=""`
        # (`@Size(min=1, max=2000)`), so send JSON `null` on the full PUT body.
        clear_existing_notes = False
        current_gear: dict[str, Any] | None = None
        if notes_arg is None:
            try:
                details = client.get_gear_details(gear_uuid)
                if isinstance(details, dict):
                    current_gear = details
                    if isinstance(details.get("notes"), str) and details.get("notes", "").strip():
                        clear_existing_notes = True
            except Exception:
                pass

        candidates = _gear_type_candidates(client, gear_type) if gear_type else [None]
        last_exc: Exception | None = None
        for idx, candidate_type in enumerate(candidates):
            try:
                if clear_existing_notes and current_gear is not None:
                    body = dict(current_gear)
                    if name is not None:
                        body["name"] = name
                    if brand is not None:
                        body["brand"] = brand
                    if model is not None:
                        body["model"] = model
                    if candidate_type is not None:
                        body["gearType"] = candidate_type
                    if first_use_date is not None:
                        body["firstUseDate"] = first_use_date
                    body["maxUsageDistanceMeters"] = (
                        0
                        if max_usage_distance_km == 0
                        else round(max_usage_distance_km * 1000)
                    )
                    body["notes"] = None
                    url = f"{client.garmin_connect_gear_service_url}/gear/v2/{gear_uuid}"
                    client.client.put("connectapi", url, json=body)
                else:
                    client.update_gear(
                        gear_uuid,
                        name=name,
                        brand=brand,
                        model=model,
                        gear_type=candidate_type,
                        first_use_date=first_use_date,
                        max_usage_distance_km=max_usage_distance_km,
                        notes=notes_arg,
                    )
                last_exc = None
                break
            except Exception as exc:
                last_exc = exc
                formatted = _format_api_error(exc)
                if idx + 1 < len(candidates) and _is_http_400(exc) and not _error_blames_non_type_field(formatted):
                    continue
                raise

        if last_exc is not None:
            raise last_exc

        _save_refreshed_tokens(client, token_dir)
        emit({"ok": True})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": _format_api_error(exc)})
        return 1


def cmd_set_gear_status(token_dir: Path, gear_uuid: str, status: str) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        client.set_gear_status(gear_uuid, status.strip().upper())
        _save_refreshed_tokens(client, token_dir)
        emit({"ok": True})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": _format_api_error(exc)})
        return 1


def cmd_delete_gear(token_dir: Path, gear_uuid: str) -> int:
    try:
        client = load_saved_client(token_dir)
        if client is None:
            emit({"ok": False, "error": "Not signed in to Garmin Connect"})
            return 1

        client.delete_gear(gear_uuid)
        _save_refreshed_tokens(client, token_dir)
        emit({"ok": True})
        return 0
    except Exception as exc:
        emit({"ok": False, "error": _format_api_error(exc)})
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
    sub.add_parser("create-gear")
    ug = sub.add_parser("update-gear")
    ug.add_argument("--uuid", required=True)
    sg = sub.add_parser("set-gear-status")
    sg.add_argument("--uuid", required=True)
    sg.add_argument("--status", required=True)
    dg = sub.add_parser("delete-gear")
    dg.add_argument("--uuid", required=True)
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
    if args.command == "create-gear":
        return cmd_create_gear(args.token_dir)
    if args.command == "update-gear":
        return cmd_update_gear(args.token_dir, args.uuid)
    if args.command == "set-gear-status":
        return cmd_set_gear_status(args.token_dir, args.uuid, args.status)
    if args.command == "delete-gear":
        return cmd_delete_gear(args.token_dir, args.uuid)
    if args.command == "list-activities":
        return cmd_list_activities(args.token_dir, args.start_date, args.end_date)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
