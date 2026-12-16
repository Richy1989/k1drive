# Upload and download stress tool

`stress_uploads.py` drives a running daemon through `konedrivectl` and the filesystem, on a
OneDrive or a Google Drive account (`konedrivectl status` says which). It creates, edits, moves and
deletes real files in a read-write account's folder; it pins files, unpins, frees up and deletes
them while they download; then a random mix of changes for `--soak-minutes` (15 by default). After
every scenario it checks that the upload queue drained and the downloads ended, that nothing is
stuck, that every file kept on this device is on disk whole, and that every file in the cloud
matches the disk: the same paths, sizes and hashes — OneDrive's
[QuickXorHash](../../crates/konedrive-onedrive/src/quickxor.rs), Google Drive's MD5 — read from
the cloud itself with GET requests only. A Google Doc, Sheet or Slide is compared as the web link
the folder shows for it (`docs/design/google-drive.md` §5). A file that is not on disk is never
opened by the check, which would download it: its size alone is compared. Each scenario's function
says what it does.

**Run it only against a separate test account, never your own.** It deletes real files and
folders, and every deletion reaches the cloud at once. It refuses to start unless the account's
drive is listed in `write_test_drive_ids` of the daemon's `config.toml`
([developing.md](../../docs/developing.md#exporting-an-access-token)) and the account is
read-write.

## Running it

It needs Python 3.11 or newer and a development install (`scripts/dev-install.sh`).

```
konedrivectl --account <test-account> account mode read-write   # once, before the first run
python3 tests/stress/stress_uploads.py --account <test-account> --read-write-token
```

`--help` lists every flag. The exit status is 0 if everything passed, 1 if anything failed, 2 for
a wrong command line.

**The access token.** The cloud is read with an access token of the account,
`konedrivectl dev export-access-token`. Neither service narrows a token at a refresh — Google
never ([F311](../../docs/limitations/F311.md)), Microsoft not for a test account signed in to write
— so the daemon hands out no read-only one; `--read-write-token` asks for one with `--read-write`,
which the daemon gives only for a drive in `write_test_drive_ids`. Either way the tool sends it in
GET requests alone, to Graph's drives or Drive v3's files (`cloud_get.py` refuses anything else),
writes it 0600 into a directory of its own under `$TMPDIR`, and deletes the file as soon as it is
read.

## What a run leaves

The run works only inside `<folder>/konedrive-stress-<time>-<pid>/`, and one temporary directory
outside the folder. By default it leaves both in place, locally and in the cloud, so that you can
inspect them.

`--cleanup` removes the outside directory at the end and deletes the run folder into the cloud's
recycle bin or trash. The soak phase then makes `<run folder>/Soak/` again, and nothing deletes
it: delete it by hand, or run with `--soak-minutes 0`.

The report always stays, in two copies: `tests/stress/reports/` (or `--report`), and
`<folder>/konedrive-stress-reports/`, which syncs to the cloud. It holds each scenario's result,
the queue and status output at each failure, the soak phase's seed for a replay (`--seed`), and
the daemon's warnings from the journal. The run prints both paths at the end.
