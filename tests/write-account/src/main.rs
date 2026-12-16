//! The guarded harness for the write phase's test account (`docs/design/writes.md` §8.1). It checks,
//! against OneDrive itself, what the uploads assume of the service and the wiremock suites can
//! only take as given. It writes to the drive it is pointed at, so it refuses to start unless
//! every guard holds, and never sends a request its guard has not admitted:
//!
//! 1. `--graph-test-drive` is the drive both tokens reach (`GET /me/drive`) and is listed in
//!    `write_test_drive_ids` in the daemon's `config.toml` ([`harness`]);
//! 2. the drive looks like a test account: less than 1 GiB in use, fewer than 1000 items
//!    ([`harness`]);
//! 3. every write stays in `/konedrive-write-test/<run id>/`, which the run makes and puts into
//!    the recycle bin at the end; the [`guard`] asserts it before each request, at the
//!    [`proxy`] every request goes through;
//! 4. at most 64 MiB per file, 200 MiB and 500 requests per run ([`guard::Caps`]);
//! 5. the write token comes from `konedrivectl dev export-access-token --read-write`, which the
//!    daemon hands out only for a drive on the same list ([`args`]).
//!
//! With `--service google-drive` it checks Google Drive's test account by the same guards, in
//! Google's terms ([`google`]): the drive is My Drive of `--google-test-drive`, every write stays
//! in its own run folder, which the run deletes at the end, and the run signs in by itself.
//!
//! How to run it: `docs/developing.md`, "The guarded upload harness".

mod args;
mod checks;
mod google;
mod guard;
mod harness;
mod proxy;
#[cfg(test)]
mod tests;

use std::process::ExitCode;

use clap::Parser;

use crate::harness::Ended;

fn main() -> ExitCode {
    let args = args::Args::parse();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime");
    let (ended, caps, run_id) = match args.service {
        args::Service::Onedrive => {
            let options = match args::options(&args) {
                Ok(options) => options,
                Err(why) => return refused(&why),
            };
            println!("konedrive write test {} against drive {}", options.run_id, options.test_drive.as_str());
            let (caps, run_id) = (options.caps, options.run_id.clone());
            (runtime.block_on(harness::run(options)), caps, run_id)
        }
        args::Service::GoogleDrive => {
            let options = match runtime.block_on(google::options(&args, args::run_id())) {
                Ok(options) => options,
                Err(why) => return refused(&why),
            };
            println!("konedrive write test {} against Google Drive {}", options.run_id, options.test_drive.as_str());
            let (caps, run_id) = (options.caps, options.run_id.clone());
            (runtime.block_on(google::run(options)), caps, run_id)
        }
    };
    match ended {
        Ended::Refused(why) => {
            println!("REFUSED: {why}");
            println!("Nothing was written.");
            ExitCode::from(2)
        }
        Ended::Ran(report) => {
            println!(
                "{} requests of {}; {:.1} MiB of content sent, of {} MiB",
                report.requests,
                caps.requests,
                report.bytes as f64 / guard::MIB as f64,
                caps.per_run / guard::MIB
            );
            if let Some(why) = &report.refused {
                println!("STOPPED: the guard refused a request of run {run_id}: {why}");
                ExitCode::from(2)
            } else if report.failed() {
                println!("FAILED: see the FAIL lines above");
                ExitCode::from(1)
            } else {
                println!("Done. Look at any LOOK line by hand.");
                ExitCode::SUCCESS
            }
        }
    }
}

/// A run refused before it began: nothing was written.
fn refused(why: &str) -> ExitCode {
    println!("REFUSED: {why}");
    ExitCode::from(2)
}
