//! The accounts of one daemon (`docs/design/accounts.md` §3, §8): the manager at `/io/github/kartas39/K1Drive/Accounts` —
//! `io.github.kartas39.K1Drive.Accounts`, `io.github.kartas39.K1Drive.Files` and the `ObjectManager` — and, for each
//! account, its `Account`, its folder's interfaces (`Folder`, `Transfers`, `UploadQueue`,
//! `Conflicts`, `LocalScan`, `ActivityLog`) and `TokenExport` at `/io/github/kartas39/K1Drive/Accounts/<id>`.
//!
//! [`startup::start`] is the daemon's startup, in the order of §3.2: `config.toml` loaded, keys
//! of an older layout moved, every account brought up, every object exported, and only then the
//! bus name claimed.

pub mod allocator;
pub mod build_version;
pub mod manager;
pub mod release_check;
pub mod startup;
pub mod stop;

