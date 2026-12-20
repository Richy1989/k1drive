# <img src="packaging/icons/k1drive.svg" width="40" height="40" alt=""> K1Drive

A OneDrive and Google Drive client for Linux with Files On-Demand, as on Windows.

Website: [k1drive.app](https://k1drive.app)

Your OneDrive or Google Drive shows up as an ordinary folder. Every file is there with its real size, but it
takes no space until you open it: then it downloads by itself. You can keep any file or folder on
this computer, or free up its space again. It works on KDE Plasma, GNOME and other desktops. In
Dolphin, KDE's file manager, every file shows whether it is downloaded, and its menu keeps it on
this computer or frees its space.

| Status | Issues | Space | Account Settings |
| --- | --- | --- | --- |
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/status-dark.png"><img src="docs/screenshots/status.png" width="1024" alt="Status page"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/issues-dark.png"><img src="docs/screenshots/issues.png" width="1024" alt="Issues page"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/space-dark.png"><img src="docs/screenshots/space.png" width="1024" alt="Space page"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/account-settings-dark.png"><img src="docs/screenshots/account-settings.png" width="1024" alt="Account Settings page"></picture> |

## Features

- **Files on demand.** A file downloads when a program opens it.
- **Keep on this device** or **Free up space**, for any file or folder.
- **Two-way sync or read-only**, chosen for each account.
- **Several accounts**, OneDrive personal or work and school, and Google Drive, each with its own
  folder.
- **Folders shared with you**, once added to your OneDrive files, sync as your own.
- **No lost changes.** A file changed in two places is kept twice.
- **A window and a tray icon**: what is moving, what needs your attention, and why.
- **Dolphin emblems and menu**:
  <img src="dolphin/icons/online-only.svg" width="18" alt="online only">
  <img src="dolphin/icons/locally-available.svg" width="18" alt="downloaded">
  <img src="dolphin/icons/kept-on-device.svg" width="18" alt="always kept">
  <img src="dolphin/icons/syncing.svg" width="18" alt="syncing">
  <img src="dolphin/icons/upload-blocked.svg" width="18" alt="cannot upload">
  ([what they mean](docs/user-guide.md#dolphin)).
- **Earlier versions of a file** in OneDrive: see them and restore one, in Dolphin or from the
  command line.
- **Previews without downloading**: thumbnails of photos, videos and documents come from the
  cloud.
- **Pause** for a few hours, or by itself on a metered connection or on battery.
- **The command line**: `k1drivectl` does everything the window does.
- **Nothing runs as root.**

## Not supported

- The Personal Vault. It is not shown. A OneNote notebook is a file that opens it in OneNote for
  the web.
- Google Drive's shared drives. Google Docs, Sheets and Slides are links that open them in the
  browser.
- Choosing which folders to sync. Everything is in the folder, and only what you open downloads.

## Install

K1Drive is in beta. Packages are built for Debian 12 and 13, Ubuntu 26.04 and 26.10, openSUSE
Tumbleweed and Leap 16, and Fedora 44 and 45, on x86_64 and arm64.

Download the packages for your system from the
[latest release](https://github.com/kartas39/k1drive/releases/latest), and install them. They add
K1Drive's package repository, and the system's updates then bring every release.

```
sudo dnf install ./k1drive*.rpm                                          # Fedora
sudo apt install ./k1drived_*.deb ./k1drive_*.deb ./k1drive-kde_*.deb    # Debian, Ubuntu
```

openSUSE takes K1Drive's key first: see the [user guide](docs/user-guide.md#install). At the
first update, dnf shows K1Drive's key and asks whether to trust it: answer yes only if its
fingerprint is `145E 4B52 8FDC 2ED9 8ADF 58EE C379 20A8 9213 8E88`.

K1Drive was called KOneDrive up to 0.3.1. To upgrade from it, see
[Upgrade from KOneDrive](docs/user-guide.md#upgrade-from-konedrive).

Without Dolphin, and on Debian 12, leave out `k1drive-kde`. On a server, or another machine
without a desktop, install `k1drived` alone, the service and `k1drivectl`: see
[Without a desktop](docs/user-guide.md#without-a-desktop).

On Arch Linux, Fedora Silverblue and Kinoite, Bazzite, SteamOS and other distributions with glibc
2.36 or newer, K1Drive installs for your user from an AppImage, with no root: download
`K1Drive-x86_64.AppImage` (or `-aarch64`) from the
[release page](https://github.com/kartas39/k1drive/releases/latest), make it executable and run
it. It needs `fuse3`, and a systemd user session.

Open **K1Drive** from the launcher, choose read-only or two-way sync, sign in, and choose an
empty folder. Upgrading and removing: see the [user guide](docs/user-guide.md#upgrade).

## Documentation

- [User guide](docs/user-guide.md): install, everyday use, Dolphin, known problems.
- [Command line](docs/command-line.md): `k1drivectl`.
- [Your own app registration](docs/app-registration.md): when your organization allows only apps
  it approved, or you want an app registration of your own.
- [Your app registration for Google Drive](docs/google-app-registration.md): made once, before
  adding a Google Drive.
- [SECURITY.md](SECURITY.md): what runs with which rights, your credentials, reporting a
  vulnerability.
- For contributors: [CONTRIBUTING.md](CONTRIBUTING.md), [Developing](docs/developing.md),
  [Design](docs/design/README.md).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
