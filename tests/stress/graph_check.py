"""What OneDrive holds under a folder, read from Microsoft Graph itself with GET requests only
(``cloud_get.send``): each file's size and QuickXorHash, and each folder. ``cloud_check`` compares
it with the disk.
"""

from __future__ import annotations

import urllib.parse

import cloud_get

GRAPH_BASE = "https://graph.microsoft.com/v1.0"

# The hash OneDrive gives every file, as the comparison names it.
HASH_NAME = "quickXorHash"


def _encode_path(rel_path: str) -> str:
    segments = [s for s in rel_path.split("/") if s]
    return "/".join(urllib.parse.quote(s, safe="") for s in segments)


def _item_url(rel_path: str) -> str:
    if not rel_path:
        return f"{GRAPH_BASE}/me/drive/root"
    return f"{GRAPH_BASE}/me/drive/root:/{_encode_path(rel_path)}"


def _children_url(rel_path: str) -> str:
    if not rel_path:
        return f"{GRAPH_BASE}/me/drive/root/children?$top=999"
    return f"{GRAPH_BASE}/me/drive/root:/{_encode_path(rel_path)}:/children?$top=999"


def list_children(rel_path: str, token: str):
    """Every child of ``rel_path``, following ``@odata.nextLink``, or ``None`` if ``rel_path``
    itself does not exist."""
    items = []
    url = _children_url(rel_path)
    while url:
        data = cloud_get.send("GET", url, token)
        if data is None:
            return None
        items.extend(data.get("value", []))
        url = data.get("@odata.nextLink")
    return items


def walk_subtree(rel_path: str, token: str):
    """Every file and folder under ``rel_path`` in OneDrive, as
    ``({path under rel_path: ("file"|"folder", size_or_None, quickxor_or_None)}, [])`` — the list
    is of what the listing itself shows wrong, which OneDrive's unique names leave empty — or
    ``(None, [])`` if ``rel_path`` itself is not there (a 404 for the folder, not an empty
    listing)."""
    if cloud_get.send("GET", _item_url(rel_path), token) is None:
        return None, []
    result: dict = {}

    def recurse(path: str) -> None:
        children = list_children(path, token)
        if children is None:
            return
        for child in children:
            name = child.get("name", "")
            child_rel = f"{path}/{name}" if path else name
            display = child_rel[len(rel_path) + 1 :] if rel_path else child_rel
            if "folder" in child:
                result[display] = ("folder", None, None)
                recurse(child_rel)
            else:
                hashes = (child.get("file") or {}).get("hashes") or {}
                result[display] = ("file", child.get("size", 0), hashes.get("quickXorHash"))

    recurse(rel_path)
    return result, []
