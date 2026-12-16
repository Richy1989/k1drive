"""What Google Drive holds under a folder of My Drive, read from the Drive API itself with GET
requests only (``cloud_get.send``): each file's size and ``md5Checksum``, and each folder, under
the names the account's folder shows them. ``cloud_check`` compares it with the disk.

A web link — an item that is no folder and has no ``md5Checksum``: a Doc, a Sheet, a Slide, a
shortcut — is shown as a small HTML file (``docs/design/google-drive.md`` §5): its name gets the
extension of its kind (``web_link::extension_of``), and its bytes are a redirect to its
``webViewLink`` (``web_link::bytes_of``), so its size and MD5 are those of the bytes made here.
Two items of one name in one folder are said as a problem: the daemon shows the second under
another name (§6), and in a run folder they are an upload made twice.
"""

from __future__ import annotations

import hashlib
import urllib.parse

import cloud_get

FILES_URL = "https://www.googleapis.com/drive/v3/files"
FOLDER_MIME_TYPE = "application/vnd.google-apps.folder"
GOOGLE_KIND_PREFIX = "application/vnd.google-apps."
FIELDS = "nextPageToken,files(id,name,mimeType,size,md5Checksum,webViewLink)"

# The hash Google gives every file with bytes, as the comparison names it.
HASH_NAME = "md5Checksum"

# `crates/konedrive-google-drive/src/cloud_drive/web_link.rs`, `extension_of`.
WEB_LINK_EXTENSIONS = {
    "document": ".gdoc.html",
    "spreadsheet": ".gsheet.html",
    "presentation": ".gslides.html",
    "form": ".gform.html",
    "drawing": ".gdraw.html",
    "map": ".gmap.html",
    "site": ".gsite.html",
    "script": ".gscript.html",
    "jam": ".gjam.html",
    "vid": ".gvid.html",
}


def web_link_extension(mime_type: str) -> str:
    """The extension a web link of ``mime_type`` is shown under; ``.glink.html`` for a shortcut
    and every other type."""
    kind = mime_type[len(GOOGLE_KIND_PREFIX) :] if mime_type.startswith(GOOGLE_KIND_PREFIX) else ""
    return WEB_LINK_EXTENSIONS.get(kind, ".glink.html")


def web_link_bytes(page: str) -> bytes:
    """The bytes of a web link to ``page`` (``web_link::bytes_of``)."""
    page = page.replace("&", "&amp;").replace('"', "&quot;").replace("<", "&lt;").replace(">", "&gt;")
    return f'<!DOCTYPE html>\n<meta charset="utf-8">\n<meta http-equiv="refresh" content="0; url={page}">\n<a href="{page}">{page}</a>\n'.encode()


def _quoted(text: str) -> str:
    """``text`` as a string of a Drive query."""
    return "'" + text.replace("\\", "\\\\").replace("'", "\\'") + "'"


def _list(query: str, token: str) -> list:
    """Every item of My Drive ``query`` finds, not in the trash, page after page."""
    items = []
    page_token = None
    while True:
        params = {"q": f"({query}) and trashed = false", "fields": FIELDS, "pageSize": "1000", "spaces": "drive"}
        if page_token:
            params["pageToken"] = page_token
        data = cloud_get.send("GET", f"{FILES_URL}?{urllib.parse.urlencode(params)}", token)
        if data is None:
            return items
        items.extend(data.get("files", []))
        page_token = data.get("nextPageToken")
        if not page_token:
            return items


def _shown(item: dict):
    """``item`` as the account's folder shows it: ``(name, kind, size, md5)``."""
    name = item.get("name", "")
    mime_type = item.get("mimeType", "")
    if mime_type == FOLDER_MIME_TYPE:
        return name, "folder", None, None
    if item.get("md5Checksum"):
        return name, "file", int(item.get("size", 0)), item["md5Checksum"]
    page = item.get("webViewLink")
    if not page:
        return name + web_link_extension(mime_type), "file", None, None
    data = web_link_bytes(page)
    return name + web_link_extension(mime_type), "file", len(data), hashlib.md5(data).hexdigest()


def walk_subtree(rel_path: str, token: str):
    """Every file and folder under the folder ``rel_path`` of My Drive, as
    ``({path under rel_path: ("file"|"folder", size_or_None, md5_or_None)}, [problem, ...])``,
    or ``(None, problems)`` when the folder is not there."""
    problems: list = []
    parent_id = "root"
    for segment in [s for s in rel_path.split("/") if s]:
        found = [i for i in _list(f"{_quoted(parent_id)} in parents and name = {_quoted(segment)}", token) if i.get("mimeType") == FOLDER_MIME_TYPE]
        if not found:
            return None, problems
        if len(found) > 1:
            problems.append(f"{rel_path}: {len(found)} folders named {segment!r} in Google Drive")
        parent_id = found[0]["id"]
    result: dict = {}

    def recurse(folder_id: str, prefix: str) -> None:
        seen: dict = {}
        for item in _list(f"{_quoted(folder_id)} in parents", token):
            name, kind, size, md5 = _shown(item)
            path = f"{prefix}/{name}" if prefix else name
            seen[name] = seen.get(name, 0) + 1
            if seen[name] > 1:
                problems.append(f"{path}: {seen[name]} items of this name in one folder in Google Drive")
                continue
            result[path] = (kind, size, md5)
            if kind == "folder":
                recurse(item["id"], path)

    recurse(parent_id, "")
    return result, problems
