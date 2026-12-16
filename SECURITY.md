# Security

## What runs with which rights

Nothing of KOneDrive runs as root. `konedrived`, `konedrivectl`, the `konedrive` window and both
Dolphin plugins run as your own user, with no elevated privileges. The package installs no system
service.

Each account's folder is a FUSE mount that `konedrived` serves. It is mounted and unmounted with
`fusermount3`, the setuid program of the `fuse3` package, as every FUSE filesystem of an ordinary
user is. The mount is made `nosuid` and `nodev`, and without `allow_other`, so only your own user
reaches the folder.

## Credentials

- **The refresh token** of each account, and for a Google Drive account the client secret of
  its app registration, are kept in the desktop's secret store, each as an item of its own.
  KOneDrive reaches it through the Secret Service D-Bus API: KWallet on Plasma, GNOME Keyring on
  GNOME. On a machine without a desktop, `konedrivectl settings secret-store files` keeps them in
  files only your user can read (mode `0600`) instead.
- `konedrived` reads the refresh token to get a short-lived access token, and uses that to talk
  to Microsoft Graph or the Google Drive API. It never writes the refresh token or the client
  secret anywhere but the secret store: not to its settings file, a log, or D-Bus.
- Removing an account deletes its refresh token and its client secret.
- **An upload session's URL** lets anyone holding it write that one file until it expires. It is
  kept only in the account's store (mode `0600`). It is never logged or published over D-Bus, and
  the account's token is never sent to it.
- **No token and no URL reaches a log or an error message.** Every request error that
  `konedrived` turns into text leaves its URL out. So a pre-authenticated download or thumbnail
  link never reaches the journal, and neither does a redirect's `Location`.
- **Released packages hand out no access token.** Development builds can, for test runs:
  see [Exporting an access token](docs/developing.md#exporting-an-access-token).

## Reporting a vulnerability

Please report security issues privately, not in a public issue:

- GitHub's private vulnerability reporting: open the repository's **Security** tab and use
  **Report a vulnerability**;
- or email the maintainer at kartas39@gmail.com.

Please include what you found, how to reproduce it, and, if you can, what you think the impact
is.

There is no formal disclosure timeline or bug bounty; this is a small, beta-stage project. You
will get a reply, and credit in the fix if you would like it.
