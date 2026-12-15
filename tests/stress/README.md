# Upload stress tool

`stress_uploads.py` drives a running daemon through `konedrivectl` and the filesystem. It creates,
edits, moves and deletes real files in a read-write account's folder, then a random mix of them for
`--soak-minutes` (15 by default). After every scenario it checks that the upload queue drained,
that nothing is stuck, and that every file in OneDrive matches the disk: the same paths, sizes and
[QuickXorHash](../../crates/konedrive-onedrive/src/quickxor.rs), read from Microsoft Graph with GET
requests only. Each scenario's function says what it does.

**Run it only against a separate test account, never your own.** It deletes real files and
folders, and every deletion reaches OneDrive at once. It refuses to start unless the account's
drive is listed in `write_test_drive_ids` of the daemon's `config.toml`
([developing.md](../../docs/developing.md#exporting-an-access-token)) and the account is
read-write.

## Running it

It needs Python 3.11 or newer and a development install (`scripts/dev-install.sh`).

```
konedrivectl --account <test-account> account mode read-write   # once, before the first run
python3 tests/stress/stress_uploads.py --account <test-account>
```

`--help` lists every flag. The exit status is 0 if everything passed, 1 if anything failed, 2 for
a wrong command line.

## What a run leaves

The run works only inside `<folder>/konedrive-stress-<time>-<pid>/`, and one temporary directory
outside the folder. By default it leaves both in place, locally and in OneDrive, so that you can
inspect them.

`--cleanup` removes the outside directory at the end and deletes the run folder into OneDrive's
recycle bin. The soak phase then makes `<run folder>/Soak/` again, and nothing deletes it: delete
it by hand, or run with `--soak-minutes 0`.

The report always stays, in two copies: `tests/stress/reports/` (or `--report`), and
`<folder>/konedrive-stress-reports/`, which syncs to OneDrive. It holds each scenario's result, the
queue and status output at each failure, the soak phase's seed for a replay (`--seed`), and the
daemon's warnings from the journal. The run prints both paths at the end.
