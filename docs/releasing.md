# Releasing

A release is a pushed tag `vX.Y.Z` on `main`. The release workflow (`.github/workflows/release.yml`)
checks the tag, builds the three packages as `.deb` and RPM on x86_64 and aarch64, and builds the
package repository with them, signed. It makes an AppImage of each architecture of the same
programs, and checks it in clean containers. It installs the packages from the repository in a clean
container of every supported release, and upgrades to them from the release before for apt, dnf and
zypper. It publishes them and the AppImages on GitHub Releases, and then deploys the repository to
GitHub Pages. It runs no tests: the pull requests ran them
([developing.md](developing.md#tests)). How the packages are built:
[design/packaging.md](design/packaging.md) §2; the package repository: §6 there.

## Checklist

1. **The release's pull request is merged.** It moves `version` in the root `Cargo.toml` from
   `main`'s `X.Y.99` to the release's, the next minor (`0.3.99` to `0.4.0`), and updates
   `Cargo.lock` and `tests/fuse-probe/Cargo.lock` with it (`cargo update -w`, in both places).
   The notes are on `main` already, under the release's name ([below](#writing-release-notes)).
2. **A dry run, if you want one.** Nothing requires it: the tagged run makes the same builds and
   checks, and publishes nothing when one fails. A dry run finds a failure before there is a tag
   to delete. Start it with `gh workflow run release.yml --ref main`, or on GitHub under
   **Actions → Release → Run workflow**. It builds and checks the package repository too, signed
   with a key made for the run, and deploys nothing. Its packages, its AppImages, and the
   repository as `github-pages`, are the run's artifacts for 90 days.
3. **Tag the commit and push the tag:**

   ```
   git fetch origin
   git tag vX.Y.Z origin/main
   git push origin vX.Y.Z
   ```

4. **Watch the run** with `gh run watch`, or on its page under **Actions**.
5. **Check that the release is published**, not a draft. It is a draft while its files upload.
   This prints `false` once it is published:

   ```
   gh release view vX.Y.Z --json isDraft --jq .isDraft
   ```

   Then check that the repository has it: `X.Y.Z-1` is among the versions this prints, within
   10 minutes of the `deploy` job. The address is the one in `packaging/repository/address`:

   ```
   curl -s https://packages.k1drive.app/deb/dists/stable/main/binary-amd64/Packages | grep '^Version'
   ```

6. **Move `main` to `X.Y.99`** right after the release: `version` in the root `Cargo.toml` from
   the release's `X.Y.Z` to `X.Y.99` (`0.4.0` to `0.4.99`), with both lock files as in step 1.
   Merge nothing into `main` before it: a build of it in between would show the release's
   version.

Runs go one at a time, and a running release is never cancelled. GitHub keeps only one run
waiting: a tag pushed while another run waits replaces that run, and the replaced tag gets no
release until its run is run again. A dry run never takes a waiting release's place.

## When a run fails

The tag stays as it was pushed, and nothing is published unless every check passed. To delete a
tag:

```
git push origin :refs/tags/vX.Y.Z
git tag -d vX.Y.Z
```

- **The package site's address is not where Pages serves the site, or GitHub gave no answer.**
  `packaging/repository/address`, which the packages' repository configuration names, must be
  where GitHub Pages serves this repository's site, which
  `gh api repos/{owner}/{repo}/pages --jq .html_url` prints with a slash at its end. The site's
  custom domain in **Settings → Pages** sets it, so a rename of the repository does not move the
  site. What moves it: the domain removed, which puts the site at
  `https://<owner>.github.io/<repository>`, or changed, and **Enforce HTTPS** turned off, which
  makes it `http://`. Nothing was built. Set the domain back and rerun the failed jobs; for a new
  address, delete the tag, change the address by a pull request, and tag again. When GitHub gave
  no answer, the step's log has gh's error: rerun the failed jobs. A dry run says either as a
  warning and goes on.
- **The tag is not `v` and the version in `Cargo.toml`, the version is `X.Y.99`, or the tag's
  commit is not on `main`.** Nothing was built. Delete the tag, then tag the right commit and push
  it. `X.Y.99` is `main` between releases: the release's pull request (step 1) is not merged, or
  the tag is on a commit before it. If the version in `Cargo.toml` is wrong, fix it by a pull
  request first.
- **A build or an install check failed outside the code** (a mirror, the network). Rerun the
  failed jobs: `gh run rerun <run id> --failed`, or **Re-run failed jobs** on the run's page.
- **The code must change.** Delete the tag, merge the fix into `main` by a pull request, and tag
  the new commit with the same version.
- **`main` was moved to `X.Y.99` before the release was published.** A fix on `main` cannot be
  tagged `vX.Y.Z` now, and builds of `X.Y.99` are above it. Delete the tag, and release the fix as
  the next release, by its own pull request (step 1), which renames the notes to its version.
- **The `repository` job found no signing key**, or one that is not the key the packages bring.
  The `package-signing` environment has no `PACKAGE_SIGNING_KEY`, or its key's fingerprint is not
  that of `packaging/repository/k1drive.asc` ([below](#the-signing-key)). Set the secret, then
  rerun the failed jobs; or fix the committed key by a pull request, and tag again.
- **Publishing failed.** Rerun it. A rerun replaces the files of a release that exists already,
  and publishes one left as a draft. The repository is deployed after it.
- **Deploying the repository failed.** The release is published already. Rerun the failed jobs:
  `deploy` alone runs again, with the same site.
- **`deploy` refused: a newer release is published.** A deploy replaces the whole site, so the
  run of an older tag, rerun after a newer release, deploys nothing: its site would take the newer
  release out of the repository. The repository stays as the newer release left it. Rerun a failed
  run before the next tag to avoid this.

A published version keeps its tag and its release. A fix to it is released as the next version.

## The signing key

The packages and the repository are signed with a key made for K1Drive's packages alone
([design/packaging.md](design/packaging.md) §6): RSA 4096, for signing only, with no expiry, named
`KOneDrive packages` as it was made before the rename, with the fingerprint
`145E 4B52 8FDC 2ED9 8ADF 58EE C379 20A8 9213 8E88`. The user guide and the README show that
fingerprint.

- **In the packages:** the public key is `packaging/repository/k1drive.asc`, which `k1drived`
  brings with the repository's configuration. A release checks that it signs with this key.
- **In GitHub:** the private key, armored and with no passphrase, is the secret
  `PACKAGE_SIGNING_KEY` of the environment `package-signing`. That environment admits only tags
  `v*`, so only a release's run reads the key; a branch's run cannot, even with its workflow
  changed. The repository's owner keeps the private key and its revocation certificate outside
  GitHub.
- **What the release needs set in GitHub:** Pages built by **GitHub Actions**, with the custom
  domain `packages.k1drive.app` and **Enforce HTTPS**; the `github-pages` environment admits
  `main` and tags `v*`; `package-signing` admits tags `v*` only.
- **A new key**, when the old one is lost, or leaked and revoked. Make it in a directory of its
  own, keep a copy of the private key and of `openpgp-revocs.d/` in it outside GitHub, and set
  the secret; then remove the directory. Commit the public key as
  `packaging/repository/k1drive.asc`, and write the new fingerprint into the user guide, the README
  and this section, by a pull request before the next release.

  ```
  export GNUPGHOME=$(mktemp -d)
  gpg --batch --pinentry-mode loopback --passphrase '' --quick-gen-key 'K1Drive packages' rsa4096 sign never
  gpg --armor --export-secret-keys | gh secret set PACKAGE_SIGNING_KEY --env package-signing
  gpg --armor --export >packaging/repository/k1drive.asc
  ```

  The next release is signed with it, and its deploy puts a site signed with it on Pages. A
  release whose deploy failed before the key change is not rerun: its site is signed with the old
  key, and a whole rerun cannot deploy again, as its run holds a Pages artifact already.

  The repository's configuration names the key its package brought, so every system refuses the
  site signed with the new one: each user installs the next release's packages from the release
  page, which bring the new key. dnf and zypper then ask to trust it, and keep the old one too:
  each user removes it, on Fedora with `sudo rpmkeys --delete` and the old fingerprint
  (lowercase, no spaces), on openSUSE with `sudo rpmkeys --delete` and its last 8 digits
  (lowercase). The earlier releases' RPMs, signed with it, then no longer install. apt takes the
  new key from the package's source file, and keeps no other.

## Writing release notes

The notes are `docs/release-notes/X.Y.Z.md` of the tagged commit; without that file, GitHub lists
the pull requests merged since the previous tag. Between releases the file is named by the next
release, the next minor: `docs/release-notes/0.4.0.md` while `main` is `0.3.99`. The first pull
request with a line for it makes the file; none is made empty ahead. Write them for users, in this
order. [0.3.0](release-notes/0.3.0.md) is the example.

1. One line: what the release brings.
2. The beta line: K1Drive is a beta, so keep a copy of anything you cannot afford to lose.
3. `## New`: one line for each new feature, ending with its issue number: `(#330)`.
4. `## Fixed`: one line for each bug fixed, ending with its issue number.
5. `Install:` with a link to the user guide's "Install". Use the full GitHub address: the release
   page is not in the repository, so a relative link does not work there.
6. A line that thanks the contributors by their GitHub handle: `Thanks to @handle for … (#334).`

## The version

**One place holds it:** `version` in `[workspace.package]` of the root `Cargo.toml`, `X.Y.Z`.
Every build carries it as it is, with no suffix: in the packages, in Cargo and on screen. A
package build takes it from `HEAD`, which is what it packages. The spec's `Version:` is a
placeholder that `scripts/build-rpm.sh` fills in. Only the release's pull request and the move to
`X.Y.99` after the release change it, so feature pull requests never touch it and can merge in any
order.

**The packages' release** tells a release from any other build of its version: `X.Y.Z-1` for a
release, `X.Y.Z-0` for any other build, a local package or a dry run (`X.Y.Z-0.fc45` for a local
RPM on Fedora 45). The release's packages so always replace a build of their version: a local
package of the release's commit, `--dev-tools` included, never stays installed in their place.

**Between releases** `main` is `X.Y.99`, the development version: after `0.3.1` it is `0.3.99`.
**A release** is the next minor, `X.(Y+1).0`, set by its pull request (checklist step 1) and
tagged `vX.(Y+1).0`; after it `main` goes to `X.(Y+1).99` (step 6). The package managers order
them as they were made: `0.3.1 < 0.3.99 < 0.4.0 < 0.4.99`. Two builds of `main` between releases
have the same version and are told apart by their commit; the second is put over the first with
`dnf reinstall` ([developing.md](developing.md#building-the-rpm-packages)).

**The release check.** The tag does not choose the version: it must be `v` and the file's
version. `X.Y.99` is never released, so a tag on `main` between releases fails before anything is
built. `--version X.Y.Z` of `scripts/build-rpm.sh` and `scripts/build-deb.sh` refuses the same.

```
scripts/version.sh build            # X.Y.Z: the file's version, any build's
scripts/version.sh release          # the same, refused when it is X.Y.99
scripts/version.sh commit           # HEAD's full hash
scripts/version.sh previous 0.4.0   # the tag before v0.4.0, for the release notes
```

**What is shown:** `k1drived --version`, `k1drivectl --version` and `k1drive --version`
print the program, the version and the commit, `k1drived 0.3.99 (commit 5254595)`; the
window's sidebar shows `Version 0.3.99 · commit 5254595`; the daemon's `Version` and `Commit`
properties hold the version and the full hash. The version is `Cargo.toml`'s
(`k1drive_dbus::version`). The commit is `K1DRIVE_COMMIT` when a package build sets it, as its
tree has no `.git`, else `git rev-parse HEAD`, else `unknown` (`crates/k1drive-dbus/build.rs`).
