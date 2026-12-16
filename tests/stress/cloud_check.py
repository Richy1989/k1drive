"""The run folder in the cloud compared with the disk, for the account's service: after a scenario
drains, the queue and the item counts (``stress_uploads.py``'s ``check_scenario``) show that
nothing was lost, not that what arrived is right — the same byte count with other bytes would
pass. So the cloud is read itself, with GET requests only (``cloud_get``): from Graph for OneDrive
(``graph_check``), from the Drive API for Google Drive (``drive_check``), and every path, size and
hash is compared with the disk.

A file of the folder that is not on disk (``user.konedrive.state`` other than ``hydrated``) is
never opened here, which would download it: its size alone is compared, as the folder shows it.
"""

from __future__ import annotations

import hashlib
import os
import stat
import tempfile
import time

import drive_check
import graph_check
import quickxor

XATTR_STATE = "user.konedrive.state"
XATTR_PIN = "user.konedrive.pin"


class TokenError(Exception):
    pass


class CloudReader:
    """How one service's cloud is read and hashed: its name as ``konedrivectl status`` says it
    (``Service:``), its walk, the hash it gives, and that hash of a file on disk."""

    def __init__(self, service: str):
        self.service = service
        if service == "OneDrive":
            self.walk_subtree = graph_check.walk_subtree
            self.hash_name = graph_check.HASH_NAME
            self.hash_file = quickxor.hash_file
        elif service == "Google Drive":
            self.walk_subtree = drive_check.walk_subtree
            self.hash_name = drive_check.HASH_NAME
            self.hash_file = md5_of_file
        else:
            raise ValueError(f"this tool reads no cloud of the service {service!r}")


def md5_of_file(path: str) -> str:
    digest = hashlib.md5()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def xattr(path: str, name: str):
    """The folder's extended attribute ``name`` of ``path``, or ``None``: read with ``lgetxattr``,
    which the folder's mount answers without opening the file."""
    try:
        return os.getxattr(path, name, follow_symlinks=False).decode("utf-8", "replace")
    except OSError:
        return None


def local_subtree(local_root, hash_file) -> dict:
    """The disk under ``local_root``, as ``{path: (kind, size, hash_or_None)}``: a file's hash only
    when it is on disk."""
    result: dict = {}
    for dirpath, dirnames, filenames in os.walk(local_root):
        rel_dir = os.path.relpath(dirpath, local_root)
        rel_dir = "" if rel_dir == "." else rel_dir.replace(os.sep, "/")
        for d in dirnames:
            result[f"{rel_dir}/{d}" if rel_dir else d] = ("folder", None, None)
        for f in filenames:
            full = os.path.join(dirpath, f)
            rel = f"{rel_dir}/{f}" if rel_dir else f
            try:
                size = os.lstat(full).st_size
                content_hash = hash_file(full) if xattr(full, XATTR_STATE) in ("hydrated", None) else None
            except OSError as e:
                result[rel] = ("file", None, f"(could not read: {e})")
                continue
            result[rel] = ("file", size, content_hash)
    return result


def compare_subtree(local_root, reader: CloudReader, token: str, account_relative_path: str) -> list:
    """One problem per difference — missing in the cloud, extra there, another kind, another size,
    another hash — each naming the path and both sides; ``[]`` when the two trees agree."""
    service = reader.service
    cloud_tree, problems = reader.walk_subtree(account_relative_path, token)
    if not os.path.isdir(local_root):
        if cloud_tree is not None:
            problems.append(f"{account_relative_path or '(run folder)'}: deleted locally but {service} still has it ({len(cloud_tree)} item(s) under it)")
        return problems
    if cloud_tree is None:
        problems.append(f"{account_relative_path}: present locally but missing in {service}")
        return problems

    local_tree = local_subtree(local_root, reader.hash_file)
    for path in sorted(set(local_tree) | set(cloud_tree)):
        lo = local_tree.get(path)
        cl = cloud_tree.get(path)
        if lo is None:
            problems.append(f"{path}: extra in {service} (not present locally)")
            continue
        if cl is None:
            problems.append(f"{path}: missing in {service}")
            continue
        lkind, lsize, lhash = lo
        ckind, csize, chash = cl
        if lkind != ckind:
            problems.append(f"{path}: local is a {lkind}, {service} has a {ckind}")
            continue
        if lkind != "file":
            continue
        if lsize != csize:
            problems.append(f"{path}: size differs (local {lsize} bytes, {service} {csize} bytes)")
        if lhash is None:
            continue
        if not chash:
            problems.append(f"{path}: {service} reported no {reader.hash_name} (local {lhash})")
        elif lhash != chash:
            problems.append(f"{path}: {reader.hash_name} differs (local {lhash}, {service} {chash})")
    return problems


def compare_subtree_with_retry(local_root, reader: CloudReader, token_getter, account_relative_path: str, retries: int = 2, delay: float = 5.0) -> list:
    """``compare_subtree``, but a hash the cloud has not finished computing yet for a file just
    uploaded is given ``retries`` more chances, ``delay`` seconds apart, before it is a problem;
    everything else is said at the first pass."""
    problems = []
    for attempt in range(retries + 1):
        problems = compare_subtree(local_root, reader, token_getter(), account_relative_path)
        if not any(reader.hash_name in p for p in problems) or attempt == retries:
            return problems
        time.sleep(delay)
    return problems


def get_token(ctl, base_tmp_dir: str, allow_read_write: bool) -> str:
    """A short-lived access token to read the cloud with: ``konedrivectl dev export-access-token``,
    read-only. Neither service narrows a token at a refresh (Google: F311; Microsoft answers the
    test account with ``Files.ReadWrite``), and the daemon then hands out none; with
    ``allow_read_write`` it is asked with ``--read-write``, which it hands out only for a drive in
    ``write_test_drive_ids``. Either is used for GET requests alone (``cloud_get.send``). The file
    is made 0600 in a directory of its own under ``base_tmp_dir`` and deleted as soon as it is
    read, whatever happens."""
    tmp_dir = tempfile.mkdtemp(prefix="konedrive-stress-token-", dir=base_tmp_dir)
    os.chmod(tmp_dir, 0o700)
    token_path = os.path.join(tmp_dir, "token")
    try:
        run = ctl.export_access_token(token_path, read_write=False)
        if not run.ok and allow_read_write:
            run = ctl.export_access_token(token_path, read_write=True)
        if not run.ok:
            hint = "" if allow_read_write else " (pass --read-write-token to ask for one with --read-write, used for GET requests only)"
            raise TokenError(f"konedrivectl dev export-access-token gave no token: {run.combined()}{hint}")
        if not os.path.isfile(token_path) or os.path.islink(token_path):
            raise TokenError("konedrivectl dev export-access-token reported success but wrote no regular file")
        mode = stat.S_IMODE(os.stat(token_path).st_mode)
        if mode != 0o600:
            raise TokenError(f"the exported token file is mode {mode:03o}, not 0600: it is not read")
        with open(token_path, "r", encoding="utf-8") as f:
            token = f.read().strip()
        if not token:
            raise TokenError("the exported token file was empty")
        return token
    finally:
        try:
            if os.path.exists(token_path):
                os.remove(token_path)
            os.rmdir(tmp_dir)
        except OSError:
            pass
