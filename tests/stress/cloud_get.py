"""The one place this tool sends a request with an account's token: ``send``, a GET to Microsoft
Graph or to the Google Drive API, and nothing else. It checks the method and the address itself
and refuses every other request before anything leaves, so that no token this tool holds can
write, whatever token the daemon handed out (a read-write one too, where the service gives no
narrower: ``cloud_check.get_token``).

The token goes only in the request's ``Authorization`` header: never into a message, a log or the
report.
"""

from __future__ import annotations

import json
import time
import urllib.error
import urllib.parse
import urllib.request

# The only addresses a token is sent to: Graph's drive (a next page's link names the drive by its
# id), and Drive v3's files.
ALLOWED_PREFIXES = (
    "https://graph.microsoft.com/v1.0/me/drive/",
    "https://graph.microsoft.com/v1.0/drives/",
    "https://www.googleapis.com/drive/v3/files?",
)


class CloudGetError(Exception):
    """A GET that failed, or a request refused before it left; the message names the address
    without its query and never the token."""


def _shown(url: str) -> str:
    """The address as a message names it: without its query."""
    return url.split("?", 1)[0]


def send(method: str, url: str, token: str, attempts: int = 5):
    """``method`` to ``url`` with ``token``, answered as parsed JSON, or ``None`` for a ``404``.

    Refuses, before anything is sent, every method but ``GET`` and every address that does not
    begin with one of ``ALLOWED_PREFIXES``. Waits and tries again on ``429``, ``5xx`` and a
    dropped connection, up to ``attempts`` times."""
    if method != "GET":
        raise CloudGetError(f"refused: this tool sends only GET with a token, not {method}")
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "https" or not url.startswith(ALLOWED_PREFIXES) or parsed.username or parsed.password:
        raise CloudGetError(f"refused: a token is sent only to Graph's drives or Drive v3's files, not to {_shown(url)}")
    last_error = None
    for attempt in range(attempts):
        request = urllib.request.Request(url, method="GET", headers={"Authorization": f"Bearer {token}", "Accept": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                return json.loads(response.read())
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return None
            body = e.read().decode("utf-8", "replace") if e.fp else ""
            retry = e.code == 429 or e.code >= 500 or (e.code == 403 and "rateLimitExceeded" in body)
            if retry and attempt < attempts - 1:
                wait = 2.0
                try:
                    wait = float(e.headers.get("Retry-After", "2"))
                except (TypeError, ValueError):
                    pass
                time.sleep(min(wait, 30.0))
                continue
            raise CloudGetError(f"GET {_shown(url)} -> {e.code}: {body[:500]}") from None
        except urllib.error.URLError as e:
            last_error = e.reason
            if attempt < attempts - 1:
                time.sleep(2.0)
                continue
    raise CloudGetError(f"GET {_shown(url)} failed: {last_error}")
