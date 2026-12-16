"""A thin wrapper around the ``konedrivectl`` binary: run a subcommand for one account, and
parse the plain-text tables it prints (there is no ``--json``; this tool speaks the same text a
person reading ``konedrivectl --help`` would see, per ``docs/design/desktop.md`` §3). The exact
strings parsed here are read out of ``crates/konedrivectl/src/text/`` and
``crates/konedrived/src/upload_queue/mod.rs`` (the ``QueueState`` enum: ``ready``, ``running``,
``retry``, ``waiting``, ``blocked``, ``paused``), so a wording change there should update this
file too.
"""

from __future__ import annotations

import dataclasses
import re
import subprocess


@dataclasses.dataclass
class Run:
    args: list
    returncode: int
    stdout: str
    stderr: str

    @property
    def ok(self) -> bool:
        return self.returncode == 0

    def combined(self) -> str:
        parts = []
        if self.stdout.strip():
            parts.append(self.stdout.rstrip())
        if self.stderr.strip():
            parts.append("(stderr) " + self.stderr.rstrip())
        return "\n".join(parts) if parts else "(no output)"


@dataclasses.dataclass
class QueueRow:
    state: str
    kind: str
    path: str
    reason: str = ""
    raw: str = ""


@dataclasses.dataclass
class ActivityEvent:
    at: str
    kind: str
    path: str
    detail: str = ""


class Ctl:
    """Every call is `<binary> --account <account> <args...>`, so this tool never picks an
    account implicitly, per the requirement that a stress run always names one explicitly.
    The one exception is a command on a path (`sync pin`, `sync free`), which refuses
    `--account` because the path decides the account: every path this tool passes is inside
    the run folder, which is inside the checked account's folder."""

    def __init__(self, binary: str, account: str, timeout: float = 120.0):
        self.binary = binary
        self.account = account
        self.timeout = timeout
        self.calls = 0

    def run(self, *args: str) -> Run:
        return self._run(["--account", self.account, *args])

    def _run_on_path(self, *args: str) -> Run:
        return self._run(list(args))

    def _run(self, args: list) -> Run:
        self.calls += 1
        cmd = [self.binary, *args]
        try:
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=self.timeout)
        except subprocess.TimeoutExpired as e:
            return Run(list(cmd), 124, e.stdout or "", (e.stderr or "") + f"\n(timed out after {self.timeout}s)")
        return Run(list(cmd), proc.returncode, proc.stdout, proc.stderr)

    # -- account -----------------------------------------------------------------------------

    def account_mode(self) -> Run:
        return self.run("account", "mode")

    def status(self) -> Run:
        return self.run("status")

    # -- sync ----------------------------------------------------------------------------------

    def sync_status(self) -> Run:
        return self.run("sync", "status")

    def upload_queue_all(self) -> Run:
        return self.run("sync", "upload-queue", "--all")

    def not_uploaded(self) -> Run:
        return self.run("sync", "not-uploaded", "--all")

    def activity(self, limit: int = 200) -> Run:
        return self.run("sync", "activity", "--limit", str(limit))

    def refresh(self) -> Run:
        return self.run("sync", "refresh")

    def transfers(self) -> Run:
        return self.run("sync", "transfers")

    def pin(self, path: str) -> Run:
        return self._run_on_path("sync", "pin", path)

    def unpin(self, path: str) -> Run:
        return self._run_on_path("sync", "unpin", path)

    def free(self, path: str) -> Run:
        return self._run_on_path("sync", "free", path)

    def export_access_token(self, out_path: str, read_write: bool = False) -> Run:
        args = ["dev", "export-access-token", "--out", out_path]
        if read_write:
            args.append("--read-write")
        return self.run(*args)


# -- parsers -----------------------------------------------------------------------------------


def parse_pool(text: str):
    """`sync transfers`'s `Pool: 15 of 64 · large files: 3 (3 of 4 streams)` line — ending `—
    OneDrive asked to wait 30 s` during a `Retry-After` — as (size, ceiling), or None."""
    for line in text.splitlines():
        m = re.match(r"^Pool: (\d+) of (\d+)\b", line.strip())
        if m:
            return int(m.group(1)), int(m.group(2))
    return None


def parse_fields(text: str) -> dict:
    """A `Label:   value` block, as `status` and `sync status` print it."""
    fields: dict = {}
    for line in text.splitlines():
        if ":" not in line:
            continue
        key, _, value = line.partition(":")
        fields[key.strip()] = value.strip()
    return fields


def parse_service(text: str) -> str:
    """`status`'s `Service:` of one account: `OneDrive` or `Google Drive`
    (`CloudService::name`), or "" when it says none."""
    return parse_fields(text).get("Service", "")


def parse_status(text: str) -> dict:
    """`sync status`'s `Label:   value` block (`konedrivectl::sync_status_text`): its `Items: N in
    <service>, M in the folder` line, whichever the service, and `Waiting to download:`."""
    fields = parse_fields(text)
    cloud_items = folder_items = None
    m = re.match(r"(\d+) in .+, (\d+) in the folder", fields.get("Items", ""))
    if m:
        cloud_items, folder_items = int(m.group(1)), int(m.group(2))
    return {
        "folder": fields.get("Folder", ""),
        "cloud_items": cloud_items,
        "folder_items": folder_items,
        "waiting_to_download": fields.get("Waiting to download", ""),
        "fields": fields,
    }


def parse_downloads(text: str) -> list:
    """The paths of `sync transfers`' `down <path>  N%  SIZE` lines (`konedrivectl::transfers_text`)."""
    downloads = []
    for line in text.splitlines():
        if line.startswith("down "):
            downloads.append(re.sub(r"  \d+%  .+$", "", line[5:]))
    return downloads


_NEXT_TRY_RE = re.compile(r"  next try .+$")
_REASON_RE = re.compile(r"  \(([^)]*)\)$")
_PROGRESS_RE = re.compile(r"  \d+% of .+$")


def parse_upload_queue(text: str) -> list:
    """`sync upload-queue --all`'s rows: `{state:<8} {kind:<8} {path}[  N% of SIZE][  (reason)][  next
    try TIME]` (`konedrivectl::upload_queue_text`), after its `Uploading:` summary line
    (`konedrivectl::uploading_line`), which is skipped."""
    lines = [line for line in text.splitlines() if not line.startswith("Uploading:")]
    stripped = "\n".join(lines).strip()
    if stripped == "Nothing is waiting to upload." or not stripped:
        return []
    rows = []
    for line in lines:
        if not line.strip() or line.startswith("…") or "sync upload-queue --all" in line:
            continue
        if len(line) < 18:
            continue
        state = line[0:8].strip()
        kind = line[9:17].strip()
        rest = line[18:]
        m = _NEXT_TRY_RE.search(rest)
        if m:
            rest = rest[: m.start()]
        reason = ""
        m = _REASON_RE.search(rest)
        if m:
            reason = m.group(1)
            rest = rest[: m.start()]
        m = _PROGRESS_RE.search(rest)
        if m:
            rest = rest[: m.start()]
        rows.append(QueueRow(state=state, kind=kind, path=rest, reason=reason, raw=line))
    return rows


def parse_not_uploaded(text: str) -> list:
    """`sync not-uploaded --all`'s files as `(path, reason)` (`konedrivectl::not_uploaded_text`):
    after the summary of every reason with its count, each reason whose files are listed is a
    heading, and its files follow it as `  path[  (why)]`; a file with no `why` of its own has
    the heading's."""
    if text.strip() == "Everything here is uploaded or waits to be.":
        return []
    items = []
    heading = None
    for line in text.splitlines():
        if not line.strip():
            heading = ""
        elif heading is None:
            continue
        elif not line.startswith("  "):
            heading = line.strip()
        elif line.startswith("  /"):
            path, why = line[2:], ""
            m = _REASON_RE.search(path)
            if m:
                why, path = m.group(1), path[: m.start()]
            items.append((path, why or heading))
    return items


_ACTIVITY_RE = re.compile(r"^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\s+(\S+)\s+(.*)$")
_DETAIL_RE = re.compile(r"\s+\(([^)]*)\)$")


def parse_activity(text: str) -> list:
    """`sync activity`'s `TIME  kind  path  (detail)` lines (`konedrivectl::activity_text`)."""
    if text.strip() == "Nothing has happened yet.":
        return []
    events = []
    for line in text.splitlines():
        if not line.strip():
            continue
        m = _ACTIVITY_RE.match(line)
        if not m:
            continue
        at, kind, rest = m.groups()
        detail = ""
        dm = _DETAIL_RE.search(rest)
        if dm:
            detail = dm.group(1)
            rest = rest[: dm.start()]
        events.append(ActivityEvent(at=at, kind=kind, path=rest, detail=detail))
    return events
