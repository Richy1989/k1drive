# K1Drive from the command line

`k1drivectl` does everything the window does. This page lists its commands by task.
`k1drivectl --help` and `k1drivectl <command> --help` give the details. For the window, see
[user-guide.md](user-guide.md).

## Choosing the account

With one account, no command needs to be told which. With several, add
`--account <id, label or email>`, or set `K1DRIVE_ACCOUNT`. Without either, the command lists
the accounts and stops. `status` and `sync status` show every account when none is named.

Commands that take a path in the folder find the account from the path. They refuse `--account`,
and ignore `K1DRIVE_ACCOUNT`. So do `account list`, `account add`, `account rename`,
`account remove`, `settings` and `sync anyway --all`. `sync register` is the exception: its path is
the new folder, so it takes the account like any other command.

## Accounts

```
k1drivectl account add --mode read-only       # sign in, in the browser; named by its email
k1drivectl account add --mode read-write      # the same, for two-way sync
k1drivectl account list                       # each account's service, state, mode, registration, folder
k1drivectl account rename bob@outlook.com Family
k1drivectl account remove Family [--yes]      # says what it deleted and what it kept
k1drivectl status                             # the sign-in state
k1drivectl logout                             # sign out and delete the stored token
k1drivectl login                              # sign in again
k1drivectl login --device-code                # sign in with a code, on any device
k1drivectl account consent                    # a work or school account: reach files shared with it
```

- `account add` needs `--mode`: `read-only`, or `read-write` for two-way sync. The sign-in asks
  Microsoft or Google for that permission alone. `account mode` changes it later.
- `account remove` forgets the folder, signs the account out, and deletes its token, a Google
  Drive's client secret, and its data on this computer. The folder keeps the downloaded files and your own. It asks first,
  and says how many items are waiting to be sent to the cloud, if any. `--yes` skips the question.
- `account consent` opens the browser for Microsoft's permission to reach every file a work or
  school account can open: folders shared with it and its organization's libraries. Once it is
  allowed, the folders shared with the account and added to its files sync. It waits, and
  nothing changes until you allow it. If Microsoft says "Need admin approval", your organization's
  administrator must approve K1Drive first; the account then syncs as before. A personal account
  and a Google Drive need none of it, and the command says so.
- Over SSH or without a browser here, add `--device-code` to `account add`, `login`,
  `account mode read-write`, `account consent` or `account app-registration`. The command prints a code and an
  address: open the address on any device, such as a phone, enter the code and sign in. The command
  waits until you have. `K1DRIVE_NO_BROWSER=1` keeps the sign-in page from opening in the browser
  here: the address is printed only.

**Your own app registration** ([app-registration.md](app-registration.md)):

```
k1drivectl account add --mode <mode> --client-id <id> [--tenant <tenant>]
k1drivectl account app-registration --client-id <id> [--tenant <tenant>]   # change it
k1drivectl account app-registration --k1drive          # back to K1Drive's own
```

**Google Drive** signs in with your own app registration alone
([google-app-registration.md](google-app-registration.md)):

```
k1drivectl account add --service google-drive --client-id <id> --mode <mode>
k1drivectl account app-registration --client-id <id>     # another client, or a new secret
```

Each asks for the client secret without showing it, or reads it as the first line of standard
input when that is no terminal. `--tenant`, `--device-code` and `--k1drive` are OneDrive's.
Its sign-in ends at this computer's `127.0.0.1`: over SSH, see
[Without a desktop](user-guide.md#without-a-desktop). `account list` names each account's
service, and `status` has a `Service:` line.

## The folder

```
k1drivectl sync register ~/OneDrive           # bind an empty folder to the account
k1drivectl sync status                        # the folder and its state
k1drivectl sync refresh                       # ask the cloud for changes now
k1drivectl sync forget [--yes]                # unbind it; the files stay as they are
```

`sync status` shows the folder, its state, and what waits to download or upload. A line with
nothing to say is left out.

When OneDrive asks K1Drive to wait, `status` and `sync status` say so, with the time left.
Until then, a file that is not downloaded cannot be read, and `sync hydrate` is refused.

`sync register` takes an empty folder, and the service decides whether it can be the account's: one
with files in it is refused, an account's forgotten folder too, and a path where nothing is says
so.

`sync forget` leaves the folder a plain folder, its files local files. It asks first when the folder
is on this computer, and says how many items are waiting to be sent to the cloud, if any; they are
not sent. A folder that is no longer there is forgotten unasked. `--yes` skips the question. The
folder is registered again only once it is empty.

## Files

```
k1drivectl sync hydrate <path>                # download one file now
k1drivectl sync dehydrate <path>              # free up space for one file
k1drivectl sync pin <paths…>                  # always keep on this device
k1drivectl sync unpin <paths…>                # what is downloaded stays downloaded
k1drivectl sync free <paths…>                 # free up space for files or folders; unpins them
k1drivectl sync free-up-space                 # ...for every downloaded file that is not in use
k1drivectl sync state <path>                  # one file's state; in a folder shared with you, whose and the access
k1drivectl sync open <path> [--print]         # its page in OneDrive's web interface
k1drivectl sync menu <paths…>                 # what the file manager's menu would offer
k1drivectl sync versions <path>               # the earlier versions OneDrive keeps of a file
k1drivectl sync restore-version <path> <version> [--yes]   # make one its content
```

`sync state` of a file in a folder shared with you says whose folder it is, whether you can edit
it or only view it, and what keeps it from syncing.

`sync restore-version` asks first; `--yes` skips the question. The content it replaces stays
among the file's versions, and the file here follows at the next sync. It needs two-way sync, and
the file closed and uploaded.

## What is going on

```
k1drivectl sync activity [--limit N]          # what happened lately, newest first
k1drivectl sync transfers                     # downloads and uploads under way
k1drivectl sync conflicts                     # your versions that were kept
k1drivectl sync dismiss <path>                # take one off that list; the file stays
k1drivectl sync skipped                       # in OneDrive but not in the folder, and why
```

`sync activity` shows the last 20 events, unless `--limit` says otherwise. The service keeps the
last 200.

## Uploading

```
k1drivectl account mode                       # read-only or read-write
k1drivectl account mode read-write            # turn uploading on (signs in again)
k1drivectl account mode read-only [--force]   # turn it off
k1drivectl sync upload-queue [--all]          # what waits to be uploaded, and why
k1drivectl sync not-uploaded [--all]          # what stays on this computer, and why
k1drivectl sync delete-removed <shared folder>    # delete what you removed in it for everyone
k1drivectl sync restore-removed <shared folder>   # bring it back here
k1drivectl sync ignore [list | add <pattern> | remove <pattern>]
```

- `account mode read-write` opens the browser for Microsoft's permission to change the files, and
  waits. Nothing changes until you allow it. It also cancels a switch to read-only that waits.
- `account mode read-only` uploads the waiting changes first, then switches by itself. `--force`
  switches now. The waiting changes then stay here, and go up when the account is read-write
  again.
- `sync upload-queue` shows the first 50 changes, and `sync not-uploaded` the first 20 files of
  each reason. `--all` shows every one.
- `sync ignore` patterns are shell globs matched against a name, such as `*.bak`.

- What you remove in a folder shared with you stays in the owner's OneDrive until you answer.
  `sync status` names each such folder and how many items wait, and `sync upload-queue --all` lists
  them. `sync delete-removed` and `sync restore-removed` answer for all that waits in one folder.

No other command confirms or takes back a delete. What was deleted is in OneDrive's recycle bin,
the owner's for a folder shared with you.

## Pausing

```
k1drivectl sync pause [--for 2h]              # 30m, 2h, 1d, 1h30m; until resumed without it
k1drivectl sync resume
k1drivectl sync anyway [--all]                # sync though the account paused by itself
k1drivectl settings on-metered [pause | sync]
k1drivectl settings on-battery [sync | power-saver | pause]
```

Without a choice, `settings on-metered` and `settings on-battery` show the setting. Both hold for
every account.

## Proxy

```
k1drivectl settings proxy [system | none | manual | <address>] [--user <name>]
```

Without a choice, it shows the proxy every account connects through, and a manual proxy kept for
later. `system` follows the system's settings, `none` goes direct, and `manual` goes through the
manual proxy kept. An address, `http://`, `https://` or `socks5://` with a host and a port, such
as `http://proxy.example:3128`, is gone through and kept, with no login. `--user <name>`, with an
address or with `manual` for the one kept, gives the login the proxy asks for. The password is
asked for in the terminal and not shown as you type it, or read from the first line of the input
when that is not a terminal; an empty one keeps the password saved for the same address and user.
It is never given on the command line, and it is kept where `settings secret-store` says. `system`
keeps the manual proxy's login; `none` forgets it, and keeps the address. A password the wallet cannot
delete then stays there, with a warning in the journal: in KWallet Manager or Seahorse, remove the
item "K1Drive: the proxy's password" whose `proxy` and `user` are that proxy's address and user
name (every proxy password has that label). A change applies at once.

## Where the sign-in is kept

```
k1drivectl settings secret-store [secret-service | files]
```

Without a choice, it shows where the service keeps each account's sign-in and the manual proxy's
password. `secret-service`, the default, is the desktop's wallet, such as KWallet or GNOME Keyring.
`files` keeps them in files only you can read, under `~/.local/state/k1drive/`: for a machine
without a desktop, which has no wallet ([user-guide.md](user-guide.md#without-a-desktop)). A
switch moves nothing: it deletes the secrets from where they were, every account is signed out and
signs in again with `login`, and the manual proxy's password is given again with
`settings proxy manual --user <name>`. A Google Drive account gives its client secret again with
`account app-registration --client-id <its client ID>`, which signs it in. What it could not delete, it says, and the service tries
again at its next start. A switch to a Secret Service that does not answer is refused, and nothing
changes.

## New versions

The service checks once a day whether a new version of K1Drive is out. Nothing is
downloaded or installed. When one is out, `status` says so on a `Release:` line, with its page.

## Other

```
k1drivectl sync thumbnails [on | off]         # whether OneDrive's thumbnails are downloaded
k1drivectl sync free-space [GiB]              # the free space kept files leave (10 at first)
k1drivectl --version                          # this program's version and the service's
```

`--version` says so when the running service is another version and should be restarted.

**The window's own settings** are in `~/.config/k1driverc`, under `[General]`. The window reads
them when it starts. To change one by hand, quit K1Drive, edit the file, and start K1Drive
again. For example, to hide the folder from the file manager's places:

```
[General]
ShowInPlaces=false
```

The other keys are `ShowDownloadProgress` and `TrayIconPerAccount`. The window's start at login
is the system's `/etc/xdg/autostart/io.github.kartas39.K1Drive.desktop`, turned off by a file of
the same name in `~/.config/autostart/` with the line `Hidden=true`; the AppImage's is that file
alone. The service's start at login is `k1drived-login.service`: `systemctl --user mask
k1drived-login.service` turns it off ([the user guide](user-guide.md#at-login)).

## For scripts

When the service refuses a command, `k1drivectl` says why and what to do, and exits non-zero.
`account remove` always asks first, and `sync forget` asks when the account's folder is on this
computer. Without a terminal to ask on, they fail unless given `--yes`. Answered "no", they change nothing and exit
with status 1.
