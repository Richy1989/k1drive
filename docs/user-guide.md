# Using K1Drive

K1Drive shows your OneDrive or Google Drive as a folder. Every file is there at its real size,
and downloads when you open it. To do the same tasks in a terminal, see [command-line.md](command-line.md).

## Quick start

1. [Install](#install) the packages, or run the AppImage.
2. Open **K1Drive** from the launcher, and choose **Add OneDrive…**. For a Google Drive, see
   [Google Drive](#google-drive) first.
3. Choose **Read-only** or **Two-way sync**. Read-only never changes your OneDrive. Two-way sync
   uploads what you change in the folder. You can switch later.
4. Choose **Sign In…**, and sign in to Microsoft in your browser. The window waits until you do.
   If the browser closed or showed nothing, choose **Open Browser Again**, or **Copy Sign-In
   Link** and open it yourself; **Cancel** adds no account.
5. Choose an empty folder, such as a new `~/OneDrive`.

Your files appear in the folder, and take no space until you open them. If your organization
blocks K1Drive, see [Your own app registration](app-registration.md).

## Install

K1Drive comes as three packages:

- `k1drived`: the service and `k1drivectl`. It needs no desktop.
- `k1drive`: the window and the tray icon, for any desktop. It brings `k1drived` along.
- `k1drive-kde`: the Dolphin plugins, which need KDE Frameworks 6.13 or later. Debian 12 has no
  `k1drive-kde`.

Install them once, from the [latest release](https://github.com/kartas39/k1drive/releases/latest).
`k1drived` adds K1Drive's package repository to the system, and after that the system's updates
bring every new release. The repository serves Fedora 44 and 45, openSUSE Tumbleweed, Leap 16.0
and 16.1, Debian 12 and 13, and Ubuntu 26.04 LTS and 26.10, on x86_64 and arm64.

Download the packages for your system. `uname -m` prints your machine's type.

| `uname -m` | Debian, Ubuntu | openSUSE, Fedora |
|---|---|---|
| `x86_64` (Intel, AMD) | `_amd64.deb` | `.x86_64.rpm` |
| `aarch64` (ARM) | `_arm64.deb` | `.aarch64.rpm` |

`SHA256SUMS` on the release page lists the files' checksums: download it too, and run
`sha256sum -c --ignore-missing SHA256SUMS`. Then, in the folder with the files, run:

```
sudo dnf install ./k1drive*.rpm                                               # Fedora
sudo apt install ./k1drived_*.deb ./k1drive_*.deb ./k1drive-kde_*.deb    # Debian, Ubuntu
```

openSUSE installs them only with K1Drive's key. Download it first, and look at its fingerprint:

```
curl -fsSo ~/k1drive.asc https://packages.k1drive.app/k1drive.asc
gpg --show-keys ~/k1drive.asc
```

The fingerprint it prints must be `145E4B528FDC2ED98ADF58EEC37920A892138E88`. If it is not, delete
`~/k1drive.asc` and stop. Then give rpm the key and install:

```
sudo rpm --import ~/k1drive.asc
rm ~/k1drive.asc
sudo zypper install ./k1drive*.rpm
```

Without Dolphin, and on Debian 12, leave out `./k1drive-kde_*.deb`, or name
`./k1drived-*.rpm ./k1drive-[0-9]*.rpm`. On a machine without a desktop, install
`./k1drived_*.deb` or `./k1drived-*.rpm` alone: see [Without a desktop](#without-a-desktop).

**K1Drive's key.** The packages and the repository are signed with it, and the package manager
checks them with it. Its fingerprint is `145E 4B52 8FDC 2ED9 8ADF 58EE C379 20A8 9213 8E88`. At
the first update from the repository, dnf shows the key and asks whether to trust it: answer yes
only if it has this fingerprint. apt and zypper ask nothing: apt has the key from the package,
and zypper from your `rpm --import`.

**The repository** is the file `/etc/yum.repos.d/k1drive.repo` for dnf,
`/etc/zypp/repos.d/k1drive.repo` for zypper, or `/etc/apt/sources.list.d/k1drive.sources` for
apt, which `k1drived` brings. When K1Drive's site cannot be reached, dnf and apt warn and go on
with the other updates; zypper asks whether to retry or ignore it, and `zypper -n` goes on. To take
no more updates from it, set `enabled=0` in the `.repo` file
(`sudo zypper modifyrepo --disable k1drive` does it on openSUSE), or add the line `Enabled: no`
above `Signed-By:` in the `.sources` file. A change you make there stays across upgrades.

### The AppImage

Where the packages are not built, K1Drive installs for your user from an AppImage, with no root:
on Arch Linux and the distributions built on it, on Fedora Silverblue and Kinoite, Bazzite and
SteamOS, and on others with glibc 2.36 or newer. Download `K1Drive-x86_64.AppImage`, or
`K1Drive-aarch64.AppImage` on ARM, from the
[latest release](https://github.com/kartas39/k1drive/releases/latest). Make it executable and
run it, or open it from the file manager:

```
chmod +x K1Drive-x86_64.AppImage
./K1Drive-x86_64.AppImage
```

It installs K1Drive under `~/.local`, with the Dolphin plugins where Dolphin is, and opens the
window. From then on, open K1Drive from the launcher: the AppImage is needed again only to
upgrade or remove it. Dolphin shows K1Drive's emblems and menu after your next login. If
something goes wrong, a notification says what.

The system needs:

- `fuse3`, for the folder and to run the AppImage: `sudo pacman -S fuse3` on Arch Linux;
- `libxkbcommon-x11`, for the window on X11: `sudo pacman -S libxkbcommon-x11` on Arch Linux;
- a systemd user session, and KWallet or GNOME Keyring for the sign-in, or the sign-in kept in
  files, as [without a desktop](#without-a-desktop);
- for the Dolphin plugins, Plasma with Qt 6.8 and KDE Frameworks 6.13 or newer.

The AppImage does not install over the packages. To move from the packages to the AppImage, remove
them without disconnecting, as step 2 of [Remove](#remove) does: `k1drived` too, which holds the
service. Then run the AppImage. To move to the packages, install them, run the AppImage with
`--uninstall`, and open K1Drive from the launcher. Either way, the accounts and folders carry over
as they are. `k1drivectl` is in `~/.local/bin`, which Arch Linux's `PATH` does not include: run it
as `~/.local/bin/k1drivectl`, or add that folder to your `PATH`. Not served: glibc older than 2.36
(Ubuntu 22.04, Linux Mint 21, RHEL 9), systems without systemd, and NixOS.

## Upgrade

The system's updates bring each release from the repository, as they bring the system's own
packages: Discover or GNOME Software, or `sudo dnf upgrade`, `sudo zypper update`
(`sudo zypper dup` on Tumbleweed), `sudo apt update && sudo apt upgrade`. With the AppImage,
download the newer one and run it, as [above](#the-appimage): it replaces the installed K1Drive
and restarts it. The window says when a new version is out.

Close programs that have files of the folder open first. While the service restarts, the folder
shows only downloaded files, and an open file gives an error.

### Upgrade from KOneDrive

K1Drive was called KOneDrive up to 0.3.1. KOneDrive's repository has moved with it: the system
still has its old file, which no longer answers, and every update reports it as an error until it
is removed. Remove it:

```
sudo rm /etc/yum.repos.d/konedrive.repo                                              # Fedora
sudo zypper removerepo konedrive                                                     # openSUSE
sudo rm /etc/apt/sources.list.d/konedrive.sources /etc/apt/keyrings/konedrive.asc   # Debian, Ubuntu
```

Then install K1Drive's packages from the release page, as in [Install](#install). The key is
KOneDrive's, so openSUSE needs no `rpm --import`. They replace KOneDrive's packages, and add
K1Drive's repository. Your accounts, folders, sign-ins and settings move over to K1Drive's names
before its service starts, and nothing asks you to sign in again; start at login stays as you had
it. If the wallet is locked, it asks for its password once. Then restart Dolphin, or log in again:
a running Dolphin keeps KOneDrive's plugins.

If the service does not start after the upgrade, this says why:

```
journalctl --user -u k1drive-move-from-konedrive -p err
```

## Remove

1. On **Account Settings**, choose **Disconnect This Account…**, for every account.
2. Remove the packages: `sudo apt purge k1drived`, `sudo dnf remove k1drived` or
   `sudo zypper remove k1drived`. It takes `k1drive` and `k1drive-kde` with it, and the
   repository too. `apt remove` keeps the repository, and a repository file you changed stays as
   `.rpmsave`, which no package manager reads.
3. Remove K1Drive's key from rpm: `sudo rpmkeys --delete 145e4b528fdc2ed98adf58eec37920a892138e88`
   on Fedora, `sudo rpmkeys --delete 92138e88` on openSUSE. apt keeps no copy of it.

With the AppImage, after step 1, run it with `--uninstall`. It removes K1Drive and the Dolphin
plugins, and refuses while an account is still connected, or when the service does not answer.
Then quit the window from its tray icon.

```
./K1Drive-x86_64.AppImage --uninstall
```

Your folders stay, with the downloaded files and your own. Previews stay in the desktop's
thumbnail cache, `~/.cache/thumbnails/`. The settings, the service's state and the start-at-login
entry stay too. To delete them:

```
rm -r ~/.config/k1drive ~/.config/k1driverc ~/.local/state/k1drive
rm -f ~/.config/autostart/io.github.kartas39.K1Drive.desktop
```

**If you removed the packages first**, the folder stays read-only, and the sign-in stays in your
keyring. Install the packages again, disconnect, and remove them again. Or, to unlock the folder
only, run `chmod -R u+w <folder>`, with the folder you chose. [R3](limitations/R3.md)

## Without a desktop

On a server, or a machine you reach over SSH, install `k1drived` alone, from the release page as
[above](#install): `sudo apt install ./k1drived_*.deb`, or the same with `dnf` or `zypper` and
`./k1drived-*.rpm`. It brings nothing of a desktop. [`k1drivectl`](command-line.md) does what the
window does.

1. Keep the service running while you are not logged in, and start it when the machine starts:

   ```
   sudo loginctl enable-linger $USER
   ```

   Without it, the service stops when your last session ends. With it, the service starts when the
   machine starts, once you have added an account; before that, `k1drivectl` starts it.
2. There is no wallet here: keep the sign-in in files instead, before you sign in:

   ```
   k1drivectl settings secret-store files
   ```
3. Add the account with a code, which you enter on any device, such as a phone, then make an
   empty folder for it and choose it:

   ```
   k1drivectl account add --mode read-only --device-code
   mkdir ~/OneDrive
   k1drivectl sync register ~/OneDrive
   ```

   For two-way sync, use `--mode read-write`. A Google Drive has no code: its sign-in ends at
   this machine's `127.0.0.1`, at the port the printed address names
   (`redirect_uri=http%3A%2F%2F127.0.0.1%3A<port>`). Over SSH, forward that port with
   `ssh -L <port>:127.0.0.1:<port>`, then open the address in your browser
   ([Google Drive](#google-drive)).
4. See what the service does: `k1drivectl status`, `k1drivectl sync activity`,
   `k1drivectl sync upload-queue`, `k1drivectl sync conflicts`, and its log,
   `journalctl --user -u k1drived`; its warnings and errors alone,
   `journalctl --user -u k1drived -p warning`.

**Where the sign-in is kept.** On a desktop, in its wallet, such as KWallet or GNOME Keyring.
After `k1drivectl settings secret-store files`, the service keeps each account's sign-in, and the
manual proxy's password, in files only you can read, under `~/.local/state/k1drive/`. Root, and
anyone who can read your files, can use them to reach your OneDrive or Google Drive: on a machine
you share, keep that in mind. A Nextcloud account's app password is never kept in such files: the
switch is refused while you have such an account, and adding one is refused after it. A switch moves nothing: each account signs in again, a Google Drive
with its client secret, and the manual proxy's password is given again ([the command line](command-line.md#where-the-sign-in-is-kept)). If you edit
`secret_store` in `~/.config/k1drive/config.toml` by hand and the service does not know the
value, it reads and deletes no sign-in until you choose the store your sign-ins are in:
`k1drivectl settings secret-store files` on a machine without a desktop, or `secret-service` on
a desktop.

## Everyday use

Open a file in the folder, and it downloads. It then stays on this computer until you free up its
space. Closing the window does not stop syncing: the service syncs without it.

### The window

![The Status page](screenshots/status.png)

The sidebar lists your accounts, each named by its service and its name, such as "OneDrive —
Personal". Each shows its state, the number of issues, and how full its drive is: the bar turns
amber at 90% and red when it is full. Click an account to show it. **Add Account** under the list
adds one more: **Add OneDrive…**, **Add OneDrive with Own Application…**, or **Add Google
Drive…**.
Each account needs its own empty folder, and one folder cannot be inside another.

Above the page are the account's **Sync Now**, **Pause** and **Open Folder**, and its tabs:

- **Status**: what the account does now: the space used, the transfers and the history.
- **Issues**: what needs you, such as changes that **Can't Upload**, with what to do.
- **Space**: what takes the space of your drive, in the cloud and on this computer.
- **Account Settings**: the account's name, **Two-way sync**, its folder, previews, and the free
  space to keep.

**Settings**, at the foot of the sidebar, is for the whole app: start at login, the tray, the
folder in the file manager's places, pausing on a metered connection or on battery, and the proxy.
**Start at login** starts the window in the tray when you log in; the service syncs without it.
Notifications come from the window, so they stop when you choose **Quit K1Drive**. The foot of
the sidebar also shows the version, and says **New version available** when one is out: K1Drive
checks once a day whether a new version is out, and downloads and installs nothing.

### At login

When you log in, the service starts, if you have an account, and syncs; the window starts in the
tray. **Settings → Start at login** turns off the window's start. To keep the service from starting
at login too, run:

```
systemctl --user mask k1drived-login.service
```

`systemctl --user unmask k1drived-login.service` undoes it. Either way, opening K1Drive or
running `k1drivectl` starts the service. A service you stopped stays stopped until then, your next
login, or K1Drive's next upgrade.

### The tray

The tray icon shows the account's state: synced, syncing, paused, signed out, or needing you.
Click it to show or hide the window. Its menu opens the folder, syncs now, pauses and quits. Each
account has its own icon, unless you turn off **Show a tray icon for each account**.

### Free up space

Choose **Free Up Space** in Dolphin's menu, or in the menu on **Space**, for one item, or **Free Up
Space…** on Status for everything not in use. The file stays in the folder, and only its copy on
this computer goes. A file with changes not uploaded, or open for writing, is never freed. **Free Up
Space…** also skips files always kept on this device. To free those too, choose **Unpin All…**
first.

### See what takes space

![The Space page](screenshots/space.png)

**Space** shows the folder as rings, like Filelight: its folders and files on the first ring, theirs
on the next. Click a folder to open it, and the centre to go back up. **In the Cloud** and **On This
Device** switch the size the rings show; **Table** lists the folder with both sizes and their
numbers of files, and a click on a column's head sorts by it. Pick an item to see its figures, open
it in the file manager or free up its space. Right-click one for the same menu as in Dolphin:
**Always Keep on This Device** and **Free Up Space**. The figures follow the folder while the page
is open. At the top of your drive are also the recycle bin, Gmail and Google Photos for a Google
account, and the earlier versions of files: they take quota but are not in the folder.

A folder someone shared with you takes its owner's storage, not yours, so the rings show it only
**On This Device**, with what you have downloaded of it. **Table** lists it with a dash for its size
in the cloud.

### Pause syncing

Choose **Pause** on Status, or **Pause Syncing** in the tray: for 2, 8 or 24 hours, or until you
resume. Nothing uploads, and OneDrive is not asked for changes. Opening a file still downloads it.
By default, syncing also pauses by itself on a metered connection, and on battery in power-saver
mode. **Sync Anyway** syncs until the connection or the power changes.

### Folders shared with you

A folder someone shared with you shows in the folder once you add it to your files: on OneDrive on
the web, open **Shared**, then the folder's **Add shortcut to My files** (**Add to My files** with
a personal account). It appears where you put its shortcut, and syncs as your own files do: what
you open downloads, and what you change goes to the owner's OneDrive, for everyone it is shared
with. A work or school account needs **Allow Access…** first (see
[Uploading and deleting](#uploading-and-deleting)).

- **Status** lists them under **Shared With You**: whose each is, and whether you can edit or only
  view it. Dolphin shows them with the shared emblem, and the read-only one beside it when you can
  only view.
- **A folder you can only view** takes no change: the files say "Read-only file system". Ask the
  owner for Edit; what you could not save comes as it is once they give it.
- **Rename it, or move it** within your files: only your shortcut changes. **Delete it** to take it
  out of your files: only the shortcut goes, and the owner and the others keep everything. A
  folder you can only view is taken out on the web, with **Remove shortcut**, since its files
  cannot be deleted. Moving it out of the K1Drive folder copies it, and does the same.
- **A folder of yours with the same name**, made here and not uploaded yet when the shared one
  comes, stays yours: it is renamed, with this computer's name added, and uploads to your OneDrive.
- **What you delete inside it** is the owner's, so K1Drive asks first. A notification and Issues,
  under **Removed From Shared Folders**, say what is gone here and still in the owner's OneDrive.
  **Delete for Everyone** deletes it there too, into the owner's recycle bin. **Restore** brings it
  back here. It waits for as long as you like. [F315](limitations/F315.md)
- **Changes made by others** come within five minutes. **Sync Now** on Status brings them at once.
  [F313](limitations/F313.md)
- **Moving a file into or out of a shared folder** copies it to the other OneDrive and deletes the
  original, as between two accounts. A file moved out stays with the owner until you answer, as one
  you delete. [F312](limitations/F312.md)
- **A folder that cannot sync** is listed on Issues under **Shared Folders That Can't Sync**, with
  what to do: the owner stopped sharing it or deleted it, or your organization has not allowed
  K1Drive to reach it. `k1drivectl sync state <path>` says it of any file in it.

### Connect through a proxy

**Settings → Network → Proxy** sets how every account connects, the check for new versions too:

- **System settings**, at first: K1Drive asks the desktop portal which proxy each server is
  reached through, as Flatpak apps do. On GNOME, the answer is what **Settings → Network → Proxy**
  says. On KDE Plasma and other desktops, the portal answers through libproxy, which follows
  Plasma's **System Settings → Network → Proxy** only where the system has libproxy's KDE module.
  Where the answer is not what your desktop says, choose **Manual**. With no portal, the variables
  `https_proxy`, `http_proxy`, `all_proxy` and `no_proxy` count as the system's settings, each read
  in small letters first, then in capitals, as curl reads them; one set to nothing counts as not
  set. A user name and password the system gives with its proxy, such as GNOME's **Use
  authentication** or `http://user:password@proxy.example:3128` in a variable, are sent to it.
- **No proxy**: every connection goes direct.
- **Manual**: every connection goes through one proxy: `http://`, `https://` or `socks5://`, with
  a host and a port, such as `http://proxy.example:3128`. Choose **Manual**, type the address, and
  the user name and password if the proxy asks for them, then **Save**. **Edit** changes it later;
  a password left empty keeps the one saved. The password is kept in the system's wallet (KWallet,
  GNOME Keyring), or in a file only you can read on a machine
  [without a desktop](#without-a-desktop), not in K1Drive's settings file. The manual proxy is kept when you choose
  **System settings**, and comes back with **Manual**. **No proxy** keeps its address and
  forgets its user name and password. If the wallet cannot delete the password then, the journal
  says so: in KWallet Manager or Seahorse, remove the item "K1Drive: the proxy's password"
  whose `proxy` and `user` are that proxy's address and user name (every proxy password has
  that label).

A user name and password go to an `http://` or `socks5://` proxy unencrypted, as from every other
program; an `https://` proxy encrypts them. A change applies at once, with no restart. NTLM and
Kerberos are not supported.

### Use another folder, or disconnect

![The Account Settings page](screenshots/account-settings.png)

On Account Settings, **Use Another Folder…** moves the account to a new empty folder.
**Disconnect This Account…** also signs the account out and forgets it here. Either way, the old
folder keeps the downloaded files and your own, as local files. Nothing in the cloud is deleted.
The window asks first, and says how many items are still waiting to be sent to the cloud: new or
changed files and folders, renames, deletions. Those are not sent. The old folder can be chosen
again only once it is empty.

## Dolphin

Every file and folder in an account's folder has an emblem. A folder's emblem covers everything
in it, at any depth.

| Emblem | A file | A folder |
|---|---|---|
| <img src="../dolphin/icons/online-only.svg" width="20" alt="Cloud"> | Only in the cloud | Something in it is only in the cloud, or it is empty |
| <img src="../dolphin/icons/locally-available.svg" width="20" alt="Check"> | Downloaded | Everything in it is downloaded |
| <img src="../dolphin/icons/kept-on-device.svg" width="20" alt="Filled check"> | Always kept here | Always kept here, with everything in it |
| <img src="../dolphin/icons/partly-kept.svg" width="20" alt="Half-filled check"> | — | Kept, except some items, and all downloaded |
| <img src="../dolphin/icons/partly-kept-online-only.svg" width="20" alt="Cloud half filled green"> | — | Kept, except some items, and something is only in the cloud |
| <img src="../dolphin/icons/syncing.svg" width="20" alt="Arrows"> | Downloading or uploading, or waiting to | Something in it is downloading or uploading |
| <img src="../dolphin/icons/upload-blocked.svg" width="20" alt="Red cross"> | Cannot be uploaded | Something in it cannot be uploaded |

Right-click a file or folder. Under **OneDrive**, or **Google Drive**:

- **Always Keep on This Device** downloads it and keeps it, with what comes into a folder later.
  Untick it to stop keeping the item. What is downloaded stays.
- **Free Up Space** makes it online-only again, and stops keeping it.
- **Open in OneDrive**, or **Open in Google Drive**, opens its page on the web, to share it or see
  its versions.
- **Version History…** lists the earlier versions OneDrive keeps of one file, and restores one.
  It is not offered for a Google Drive file: see its versions on the web.

A folder shared with you also carries the shared emblem, and the read-only one beside it when you
can only view it ([Folders shared with you](#folders-shared-with-you)).

Previews of images, videos, PDFs, office documents and EPUB books come from the cloud, and download
nothing. This needs **Previews without downloading** on Account Settings, which is on at first.
Other previews, and any at the largest zoom, download the file. To avoid that, turn previews off
in the folder: **View → Show Previews**.

## GNOME and other desktops

- **The folder** is in the sidebar of Nautilus, Nemo, Thunar and GTK file dialogs, while **Show in
  Places** is on.
- **The tray icon** needs a tray: on GNOME, the AppIndicator extension. Without one, open K1Drive
  from the launcher. Closing the window then quits it, and notifications stop.
- **Emblems and the menu** are Dolphin's alone. Elsewhere, use
  [`k1drivectl`](command-line.md#files): `sync state`, `sync pin`, `sync free`, `sync open`.
- **The progress of long transfers** shows only in Plasma.

## Uploading and deleting

A read-only account refuses changes. To upload them, turn on **Two-way sync** on Account
Settings, and allow it in your browser. If your organization does not allow it, the account stays
read-only, and Status says why. With two-way sync, what you add, change, rename, move or delete in
the folder happens in OneDrive too.

- **A changed file** goes up a few seconds after the last change, once no program has it open for
  writing.
- **A file changed on both sides** is kept twice. If `Report.docx` changed on both sides, yours
  goes up beside it as `Report-<computer name>.docx`. Issues lists it under **Kept Both Versions**.
- **Some changes stay here**: a name OneDrive refuses, a file too large for OneDrive, anything new
  while OneDrive is full, and files whose names match **Never uploaded** on Account Settings.
  Issues lists them under **Can't Upload**.
- **Moving a file out of the folder** deletes it in OneDrive. A file not downloaded yet downloads
  on the way.

![The Issues page](screenshots/issues.png)

**Deleting.** What you delete here is deleted in OneDrive too, and goes to its recycle bin. There
is no trash on this computer for the folder, and no question before a large delete. **Move to
Trash** in Dolphin asks whether to delete instead. For older KDE versions, see
[Known problems](#known-problems). [F302](limitations/F302.md) In a folder shared with you, K1Drive
asks first ([Folders shared with you](#folders-shared-with-you)).

**Turning two-way sync off.** Turn off **Two-way sync** on Account Settings. Changes still
waiting go up first, then the account switches by itself. **Switch Now** there switches at once.
The waiting changes then stay here, and go up when you turn two-way sync on again.

**Files shared with you.** A work or school account reaches only its own OneDrive until Microsoft
allows K1Drive more. **Files shared with you** on Account Settings says which it is, and **Allow
Access…** asks, in your browser, for every file you can open: folders shared with you and your
organization's libraries. Many organizations let only their administrator allow it: Microsoft then
says "Need admin approval", and nothing changes until the administrator approves K1Drive. Your
account syncs as before meanwhile. Turning two-way sync on or off may ask you to allow it again.
A personal account and a Google Drive need none of it. From a
terminal: `k1drivectl account consent`. Once it is allowed, the folders shared with you that you
added to your files sync ([Folders shared with you](#folders-shared-with-you)); your
organization's libraries are not synced yet.

## How do I…

**Restore a deleted file?** Open OneDrive on the web, go to the **Recycle bin**, and restore the
file. It appears in the folder again, and **Sync Now** on Status brings it at once. A file that was
never uploaded cannot be restored.

**Get back an earlier version of a file?** In Dolphin, right-click the file and choose **Version
History…**. Select a version and choose **Restore**. It becomes the file's content in OneDrive, and
the content it replaces stays among the versions. The file here follows at the next sync. This
needs two-way sync, and the file closed and uploaded. From a terminal:
`k1drivectl sync versions <file>`, then `k1drivectl sync restore-version <file> <version>`.

**Keep a folder on this computer?** In Dolphin, choose **Always Keep on This Device**, or run
`k1drivectl sync pin <folder>`. Status shows how much is left to download. Kept files are not
downloaded past the free space to keep, set on Account Settings: 10 GiB at first.

**See why something is downloading?** Run `k1drivectl sync transfers` to see the files; with
several accounts, `k1drivectl --account <email> sync transfers`. In Plasma, the long ones also
show in the progress in the tray. A file in a kept folder downloads for that. Any other file
downloads because a program reads it: Dolphin (see [Known problems](#known-problems)), a search
tool, an indexer or a backup tool.

**See why something does not upload?** Open **Issues**: **Can't Upload** says why, and what to do.
Also check that two-way sync is on, and that syncing is not paused. A file a program still has
open for writing goes up once the program closes it.

## Known problems

- **Move to Trash downloads the file into your home's trash.** This happens with KDE Frameworks
  before 6.21, as on Debian 13 and openSUSE Leap 16.0. Use Shift+Delete instead.
  [K34](limitations/K34.md)
- **Dolphin downloads files you did not open.** It reads a file to find its type when the name has
  no known extension. Give such files a known extension where you can. [K1](limitations/K1.md)
- **KRunner and Dolphin's search find nothing in the folder**, because indexing it would download
  every file. Search by name with `find ~/OneDrive -iname '*report*'`. [W14](limitations/W14.md)
- **"Open in OneDrive" says you have no access**, with two personal accounts. Sign in to that
  account in your browser first. [F295](limitations/F295.md)
- **The folder shows only downloaded files, and refuses changes.** The service is not running.
  Choose **Start Service** in the window, or **Start K1Drive Service** in Dolphin's menu.
  [F296](limitations/F296.md)
- **`sudo`, a backup tool or another user gets "Permission denied".** Only you can open the
  folder. Run backups as yourself. [F301](limitations/F301.md)
- **Moving a file to another account's folder is slow.** It downloads, goes to the first
  account's recycle bin, and uploads to the other as a new file. [F124](limitations/F124.md)
- **Something in OneDrive is not in the folder**: the Personal Vault, shortcuts to a shared file or
  to a SharePoint library, very long names, a file OneDrive gives no valid size for. Issues lists
  them. Use OneDrive on the web.
  [P7](limitations/P7.md)
- **A OneNote notebook is a file, `Notes.onenote.html`, that opens in the browser, and refuses
  changes.** It is a link to the notebook in OneNote for the web: its sections stay in OneDrive.
  Edit it there; rename, move or delete it here as any file, and the notebook follows.
  [P7](limitations/P7.md)
- **A change made in a folder shared with you takes up to five minutes to come here.** **Sync Now**
  on Status brings it at once. [F313](limitations/F313.md)
- **Moving a file into or out of a folder shared with you is slow.** It is copied to the other
  OneDrive and deleted from the first. [F312](limitations/F312.md)
- **A file you deleted in a folder shared with you is still in the owner's OneDrive.** It waits for
  your answer on Issues: **Delete for Everyone** or **Restore**. [F315](limitations/F315.md)
- **`rm -r` of a folder shared with you to view only fails with "Read-only file system".** Take it
  out of your files on the web, with **Remove shortcut**. [F315](limitations/F315.md)
- **A folder shared with you stays empty, and Issues says its changes are not listed.** Its
  owner's OneDrive does not list a folder's changes. Open it on the web.
  [F314](limitations/F314.md)
- **A folder that looks empty will not delete: "Directory not empty".** It holds items that can't
  be shown in the folder; Issues lists them. Remove it in OneDrive. Don't in a folder shared with
  you: there it holds the owner's items, or a folder that is shown at its own shortcut, and deleting
  it in OneDrive deletes them for everyone. [F299](limitations/F299.md)
- **"File exists" for a name you do not see.** OneDrive holds the name, in any letter case, with
  an item the folder cannot show, or with a OneNote notebook: `Notes.onenote.html` is `Notes`
  there. Use another name, or rename that item in OneDrive. Don't rename it in a folder shared with
  you: there it is the owner's, and renaming it renames it for everyone.
  [F304](limitations/F304.md)
- **A Git checkout or a build fails in the folder.** It takes no links, device files, pipes,
  sockets or extended attributes. Work outside it. [F300](limitations/F300.md)
- **`chmod` does nothing.** OneDrive keeps no permissions. Only the executable bit is kept, on
  this computer alone. [F303](limitations/F303.md)
- **A file you moved or deleted while the service was stopped comes back.** Move and delete files
  while the service runs. [F298](limitations/F298.md)
- **An edit made on another device, or saved here, just as you restore a version is not the file's
  content.** When OneDrive keeps a version of each save, the edit is among the file's versions:
  restore it from there. [F305](limitations/F305.md)
- **A Google Docs, Sheets or Slides file opens in the browser, and refuses changes.** It is a link
  to its page: the content stays in Google Drive. Edit it there; rename, move or delete it here as
  any file. [F307](limitations/F307.md)
- **A file shows as `Report (2).docx` though Google Drive names it `Report.docx`.** Google Drive
  holds two items of that name in that folder. Rename one, here or in Google Drive.
  [F308](limitations/F308.md)
- **A change made in Google Drive takes up to a minute to come here.** Google tells changes at once
  only to a server on the internet or to a Google Cloud project of your own with billing turned on.
  **Sync Now** on Status brings it at once. [F309](limitations/F309.md)
- **An edit made in Google Drive just as you save the file here is overwritten.** Find it among
  the file's versions in Google Drive on the web. [F306](limitations/F306.md)
- **Something in Google Drive is not in the folder**: shared drives, "Shared with me", names with a
  `/`, very long names. Issues lists what it found. Use Google Drive on the web.
  [F310](limitations/F310.md)

## Troubleshooting

**See the service's log** with `journalctl --user -u k1drived -f`. Each line names its level, and
`journalctl --user -u k1drived -p warning` lists the warnings and errors alone. A line of an
account's work names the account by its label, as `k1drivectl account list` shows it:
`journalctl --user -u k1drived --grep '\[Personal\]'` lists the lines of the account labelled
`Personal`. The label goes between `\[` and `\]`, with a `\` before any of
`. + * ? ( ) [ ] { } | ^ $ \` in it (`check@example\.com`). The service's own lines, such as its
start and stop, a metered connection, the battery and the network, name no account: they are in
the whole log. For more detail, run `systemctl --user edit k1drived`, add these lines where the
editor says, and save:

```
[Service]
Environment=RUST_LOG=warn,k1drive=debug,fuser=info
```

Then run `systemctl --user restart k1drived`. To undo it, run `systemctl --user edit k1drived`
again, delete the two lines, save, and restart the service. (`systemctl --user revert k1drived`
also undoes it, but removes every other override of the service too.)

**Every file fails with "Transport endpoint is not connected".** The service ended without taking
its folder off. Run `systemctl --user start k1drived`. [F296](limitations/F296.md)

**Status says "Syncing stopped".** The line below says why. If you moved or deleted the folder
while the service was stopped, move it back and choose **Try Again**, or **Use Another Folder…**.
After other faults, the service tries again by itself.

**A file does not open: "Resource temporarily unavailable".** OneDrive asked K1Drive to wait,
for seconds or minutes. The window and a notification say how long. Downloaded files still open.
Open the file again after the wait.

## Report a bug

Look in [Known problems](#known-problems) first. Then open an
[issue on GitHub](https://github.com/kartas39/k1drive/issues) with:

- the output of `k1drivectl --version`;
- your system, its release and your desktop;
- what you did, what you saw, and what you expected;
- the service's log from that time: `journalctl --user -u k1drived --since "15min ago"`. Turn
  on more detail first if you can (see [Troubleshooting](#troubleshooting)).

For a problem with the window, add its log from that time:
`journalctl --user -u 'app-io.github.kartas39.K1Drive@*' --since "15min ago"`. A window you
started in a terminal writes its log there instead. Logs name your files: check what you paste. Report a security
problem privately, as [SECURITY.md](../SECURITY.md) says.

## Google Drive

K1Drive signs in to Google Drive only with an app registration you make yourself, once, in
Google Cloud: [google-app-registration.md](google-app-registration.md) says how, in four steps.
Then choose **Add Google Drive…** under **Add Account**, or on the first page, and fill in its
**Client ID** and **Client secret**. From a terminal:
`k1drivectl account add --service google-drive --client-id <id> --mode <mode>`.

The folder is your **My Drive**. Everything this guide says of OneDrive holds for it, but:

- **Google Docs, Sheets and Slides** are links: opening one opens it in the browser.
  [F307](limitations/F307.md)
- **Deleting** sends the item to Google Drive's trash. Restore it from there.
- **Version History…** is not offered: see a file's versions on the web.
- **The space shown** is your Google account's, Gmail and Google Photos included.
- **A change made in Google Drive** comes within a minute. [F309](limitations/F309.md)
- **Shared drives and "Shared with me"** are not in the folder. [F310](limitations/F310.md)

If Google shows an error instead of its sign-in, or Status says the Google Drive API is not
enabled, see [If the sign-in fails](google-app-registration.md#if-the-sign-in-fails). After a
change of the secret store, a Google Drive account asks for its client secret again: choose
**Change…** beside **App registration** on Account Settings, and give the same client ID and
secret.

## Nextcloud

### Deleting or moving a folder

A folder you delete here is deleted on the server with everything in it. K1Drive first looks through
the folder on the server, and deletes it only if it knows everything in it. But Nextcloud cannot be
told to delete a folder only if nothing changed. **A file that someone else adds between your deletion
and the deletion on the server is deleted too.** That is usually a few seconds, longer for a large folder
or a slow server.

Look in **Deleted files** on the Nextcloud website to get it back, if that is turned on there. In a
folder where others are working, delete the files one by one instead: a file that changed on the server
is not deleted. Only a change made in the very moment of the deletion can still slip through.

Moving or renaming a folder has such a moment too. If someone else puts another folder in its place
just then, that one is moved. Nothing is deleted or replaced: move it back.

### After the server was restored from a backup

A restored server has an older state: files added since the backup are missing there, and others are
older. K1Drive then takes nothing over from it, keeps your files, and says "the Nextcloud server was
restored from a backup". Free Up Space leaves every file where it is for that time.

K1Drive knows of the restore only when whoever runs the server ran Nextcloud's own command after it,
`occ maintenance:data-fingerprint`. Without it, K1Drive takes the missing files for deleted, and
removes them here too.

K1Drive needs a fingerprint from before the restore to detect a change. When you first use
an existing folder after upgrading from a version that saved no fingerprint, the first one
K1Drive reads becomes its reference. If the server was already restored, even a new fingerprint
cannot warn you. Keep a separate copy of the old folder and verify the server state before
resuming sync. If uncertain, start with a new empty folder.

To go on:

1. Ask whoever runs the server whether the restore is finished.
2. Make a new empty folder, and choose it with **Use Another Folder…** on Account Settings. The old
   folder keeps what was downloaded and what was not uploaded yet, as ordinary files.
3. Wait until the new folder shows the files of the server.
4. Copy what is missing there. This replaces no file that is there already:

   ```sh
   cp -r --preserve=timestamps --update=none ~/old-folder/. ~/new-folder/
   ```

5. List the files that differ, and decide for each which version you want. This downloads every
   file that is in both folders:

   ```sh
   diff -rq ~/old-folder ~/new-folder
   ```

6. Delete the old folder only when nothing in it is needed any more.

A file that was never downloaded and is missing on the server cannot be brought back this way. One
you deleted after the backup was made is there again. Mark the folders to be kept on this device
again: the new folder does not know them.

## Your own app registration

Some organizations allow only apps their administrator approved. For such an organization, sign in
with an app registration made there: [app-registration.md](app-registration.md) says how to make
one, what to turn on in it and how to sign in with it.
