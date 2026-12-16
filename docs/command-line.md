# KOneDrive from the command line

`konedrivectl` does everything the window does. This page lists its commands by task.
`konedrivectl --help` and `konedrivectl <command> --help` give the details. For the window, see
[user-guide.md](user-guide.md).

## Choosing the account

With one account, no command needs to be told which. With several, add
`--account <id, label or email>`, or set `KONEDRIVE_ACCOUNT`. Without either, the command lists
the accounts and stops. `status` and `sync status` show every account when none is named.

Commands that take a path in the folder find the account from the path. They refuse `--account`,
and ignore `KONEDRIVE_ACCOUNT`. So do `account list`, `account add`, `account rename`,
`account remove`, `settings` and `sync anyway --all`. `sync register` is the exception: its path is
the new folder, so it takes the account like any other command.

## Accounts

```
konedrivectl account add --mode read-only       # sign in, in the browser; named by its email
konedrivectl account add --mode read-write      # the same, for two-way sync
konedrivectl account list                       # each account's service, state, mode, registration, folder
konedrivectl account rename bob@outlook.com Family
konedrivectl account remove Family [--yes]      # says what it deleted and what it kept
konedrivectl status                             # the sign-in state
konedrivectl logout                             # sign out and delete the stored token
konedrivectl login                              # sign in again
konedrivectl login --device-code                # sign in with a code, on any device
```

- `account add` needs `--mode`: `read-only`, or `read-write` for two-way sync. The sign-in asks
  Microsoft or Google for that permission alone. `account mode` changes it later.
- `account remove` forgets the folder, signs the account out, and deletes its token, a Google
  Drive's client secret, and its data on this computer. The folder keeps the downloaded files and your own. If changes were not
  uploaded, it says how many and asks first. `--yes` skips the question.
- Over SSH or without a browser here, add `--device-code` to `account add`, `login`,
  `account mode read-write` or `account app-registration`. The command prints a code and an
  address: open the address on any device, such as a phone, enter the code and sign in. The command
  waits until you have. `KONEDRIVE_NO_BROWSER=1` keeps the sign-in page from opening in the browser
  here: the address is printed only.

**Your own app registration** ([app-registration.md](app-registration.md)):

```
konedrivectl account add --mode <mode> --client-id <id> [--tenant <tenant>]
konedrivectl account app-registration --client-id <id> [--tenant <tenant>]   # change it
konedrivectl account app-registration --konedrive          # back to KOneDrive's own
```

**Google Drive** signs in with your own app registration alone
([google-app-registration.md](google-app-registration.md)):

```
konedrivectl account add --service google-drive --client-id <id> --mode <mode>
konedrivectl account app-registration --client-id <id>     # another client, or a new secret
```

Each asks for the client secret without showing it, or reads it as the first line of standard
input when that is no terminal. `--tenant`, `--device-code` and `--konedrive` are OneDrive's.
Its sign-in ends at this computer's `127.0.0.1`: over SSH, see
[Without a desktop](user-guide.md#without-a-desktop). `account list` names each account's
service, and `status` has a `Service:` line.

## The folder

```
konedrivectl sync register ~/OneDrive           # bind an empty folder to the account
konedrivectl sync status                        # the folder and its state
konedrivectl sync refresh                       # ask the cloud for changes now
konedrivectl sync forget [--yes]                # unbind it; the files stay as they are
```

`sync status` shows the folder, its state, and what waits to download or upload. A line with
nothing to say is left out.

When OneDrive asks KOneDrive to wait, `status` and `sync status` say so, with the time left.
Until then, a file that is not downloaded cannot be read, and `sync hydrate` is refused.

`sync forget` leaves the folder a plain folder. Changes not uploaded stay in it as plain files.
If there are any, it says how many and asks first. `--yes` skips the question.

## Files

```
konedrivectl sync hydrate <path>                # download one file now
konedrivectl sync dehydrate <path>              # free up space for one file
konedrivectl sync pin <paths…>                  # always keep on this device
konedrivectl sync unpin <paths…>                # what is downloaded stays downloaded
konedrivectl sync free <paths…>                 # free up space for files or folders; unpins them
konedrivectl sync free-up-space                 # ...for every downloaded file that is not in use
konedrivectl sync state <path>                  # one file's state
konedrivectl sync open <path> [--print]         # its page in OneDrive's web interface
konedrivectl sync menu <paths…>                 # what the file manager's menu would offer
konedrivectl sync versions <path>               # the earlier versions OneDrive keeps of a file
konedrivectl sync restore-version <path> <version> [--yes]   # make one its content
```

`sync restore-version` asks first; `--yes` skips the question. The content it replaces stays
among the file's versions, and the file here follows at the next sync. It needs two-way sync, and
the file closed and uploaded.

## What is going on

```
konedrivectl sync activity [--limit N]          # what happened lately, newest first
konedrivectl sync transfers                     # downloads and uploads under way
konedrivectl sync conflicts                     # your versions that were kept
konedrivectl sync dismiss <path>                # take one off that list; the file stays
konedrivectl sync skipped                       # in OneDrive but not in the folder, and why
```

`sync activity` shows the last 20 events, unless `--limit` says otherwise. The service keeps the
last 200.

## Uploading

```
konedrivectl account mode                       # read-only or read-write
konedrivectl account mode read-write            # turn uploading on (signs in again)
konedrivectl account mode read-only [--force]   # turn it off
konedrivectl sync upload-queue [--all]          # what waits to be uploaded, and why
konedrivectl sync not-uploaded [--all]          # what stays on this computer, and why
konedrivectl sync ignore [list | add <pattern> | remove <pattern>]
```

- `account mode read-write` opens the browser for Microsoft's permission to change the files, and
  waits. Nothing changes until you allow it. It also cancels a switch to read-only that waits.
- `account mode read-only` uploads the waiting changes first, then switches by itself. `--force`
  switches now. The waiting changes then stay here, and go up when the account is read-write
  again.
- `sync upload-queue` shows the first 50 changes, and `sync not-uploaded` the first 20 files of
  each reason. `--all` shows every one.
- `sync ignore` patterns are shell globs matched against a name, such as `*.bak`.

No command confirms or takes back a large delete. What was deleted is in OneDrive's recycle bin.

## Pausing

```
konedrivectl sync pause [--for 2h]              # 30m, 2h, 1d, 1h30m; until resumed without it
konedrivectl sync resume
konedrivectl sync anyway [--all]                # sync though the account paused by itself
konedrivectl settings on-metered [pause | sync]
konedrivectl settings on-battery [sync | power-saver | pause]
```

Without a choice, `settings on-metered` and `settings on-battery` show the setting. Both hold for
every account.

## Proxy

```
konedrivectl settings proxy [system | none | manual | <address>] [--user <name>]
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
item "KOneDrive: the proxy's password" whose `proxy` and `user` are that proxy's address and user
name (every proxy password has that label). A change applies at once.

## Where the sign-in is kept

```
konedrivectl settings secret-store [secret-service | files]
```

Without a choice, it shows where the service keeps each account's sign-in and the manual proxy's
password. `secret-service`, the default, is the desktop's wallet, such as KWallet or GNOME Keyring.
`files` keeps them in files only you can read, under `~/.local/state/konedrive/`: for a machine
without a desktop, which has no wallet ([user-guide.md](user-guide.md#without-a-desktop)). A
switch moves nothing: it deletes the secrets from where they were, every account is signed out and
signs in again with `login`, and the manual proxy's password is given again with
`settings proxy manual --user <name>`. A Google Drive account gives its client secret again with
`account app-registration --client-id <its client ID>`, which signs it in. What it could not delete, it says, and the service tries
again at its next start. A switch to a Secret Service that does not answer is refused, and nothing
changes.

## New versions

The service asks GitHub once a day whether a new version of KOneDrive is out. Nothing is
downloaded or installed. When one is out, `status` says so on a `Release:` line, with its page.

## Other

```
konedrivectl sync thumbnails [on | off]         # whether OneDrive's thumbnails are downloaded
konedrivectl sync free-space [GiB]              # the free space kept files leave (10 at first)
konedrivectl --version                          # this program's version and the service's
```

`--version` says so when the running service is another version and should be restarted.

**The window's own settings** are in `~/.config/konedriverc`, under `[General]`. The window reads
them when it starts. To change one by hand, quit KOneDrive, edit the file, and start KOneDrive
again. For example, to hide the folder from the file manager's places:

```
[General]
ShowInPlaces=false
```

The other keys are `ShowDownloadProgress` and `TrayIconPerAccount`. Start at login
is the file `~/.config/autostart/org.konedrive.KOneDrive.desktop`: delete it to turn it off.

## For scripts

When the service refuses a command, `konedrivectl` says why and what to do, and exits non-zero.
`sync forget` and `account remove` ask a question when changes were not uploaded. Without a
terminal to ask on, they fail unless given `--yes`. Answered "no", they change nothing and exit
with status 1.
