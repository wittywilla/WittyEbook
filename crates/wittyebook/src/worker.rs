// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Books that must be converted are converted in a child of this program, which can be ended: it has a time
//! limit, and a limit on the memory it holds, and does nothing when a limit can't be put on it. It is handed a
//! file and a folder, and writes the converted book there.

use crate::model::Fail;
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::time::Duration;
use witty_ebook::{Book, Error, Format};

/// The argument that makes the program a worker.
pub const ARG: &str = "--witty-ebook-worker";
/// The longest converting a book may take.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// The most memory it may hold.
const MEMORY: u64 = 512 << 20;
/// How the worker ends when it holds more.
const OVER_MEMORY: i32 = 86;

/// The worker's whole life: `args` is `[program, ARG, format, file, folder]`.
pub fn run(args: &[String]) -> ExitCode {
    let [_, _, format, file, folder] = args else { return ExitCode::from(2) };
    if confine(MEMORY).is_err() {
        println!("unavailable");
        return ExitCode::from(1);
    }
    let done = Format::from_id(format).ok_or(Error::Unsupported).and_then(|format| {
        let data = std::fs::read(file)?;
        Book::convert_into(&data, format, Path::new(folder))
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("{}", e.code());
            ExitCode::from(1)
        }
    }
}

/// Puts the limits on this process. An error: one couldn't be set.
fn confine(most: u64) -> Result<(), ()> {
    let held = || memory_stats::memory_stats().map(|m| m.physical_mem as u64);
    if held().is_none_or(|h| h >= most) {
        return Err(());
    }
    std::thread::Builder::new()
        .stack_size(64 << 10)
        .spawn(move || {
            loop {
                if held().is_none_or(|h| h > most) {
                    std::process::exit(OVER_MEMORY);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        })
        .map_err(|_| ())?;
    // The system refuses it memory well past its own limit, for what would ask for it all at once.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let bytes = most * 2;
        rustix::process::setrlimit(rustix::process::Resource::Data, rustix::process::Rlimit { current: Some(bytes), maximum: Some(bytes) })
            .map_err(|_| ())?;
    }
    Ok(())
}

/// What a worker's way of ending means.
fn outcome(code: Option<i32>, said: &[u8]) -> Result<(), Error> {
    match code {
        Some(0) => Ok(()),
        Some(OVER_MEMORY) => Err(Error::TooBig),
        _ => Err(match String::from_utf8_lossy(said).trim() {
            "protected" => Error::Protected,
            "encrypted" => Error::Encrypted,
            "too_big" => Error::TooBig,
            "not_a_book" => Error::NotABook,
            "unsupported" => Error::Unsupported,
            "no_text" => Error::NoText,
            _ => Error::Damaged,
        }),
    }
}

/// Runs a program to its end, or ends it when the time is up.
async fn bounded(mut program: tokio::process::Command, timeout: Duration) -> Result<(), Fail> {
    program.env_clear().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    program.creation_flags(0x0800_0000); // no window
    let child = program.spawn().map_err(Fail::failed)?;
    let Ok(done) = tokio::time::timeout(timeout, child.wait_with_output()).await else {
        return Err(Fail::limit("reading this book took too long and was stopped"));
    };
    let done = done.map_err(Fail::failed)?;
    outcome(done.status.code(), &done.stdout).map_err(|e| Fail::of_book(&e))
}

/// Converts the book in `file` into `folder`, in a child of `program`.
pub async fn convert(program: &Path, format: &str, file: &Path, folder: &Path) -> Result<(), Fail> {
    let mut command = tokio::process::Command::new(program);
    command.arg(ARG).arg(format).arg(file).arg(folder);
    bounded(command, TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_that_cannot_hold_means_nothing_starts() {
        assert!(confine(1).is_err());
    }

    #[test]
    fn what_the_worker_says_is_what_is_wrong() {
        assert_eq!(outcome(Some(OVER_MEMORY), b""), Err(Error::TooBig));
        assert_eq!(outcome(Some(1), b"protected\n"), Err(Error::Protected));
        assert_eq!(outcome(None, b""), Err(Error::Damaged));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_that_takes_too_long_is_ended() {
        let mut slow = tokio::process::Command::new("/bin/sleep");
        slow.arg("20");
        let began = std::time::Instant::now();
        assert!(bounded(slow, Duration::from_millis(100)).await.is_err());
        assert!(began.elapsed() < Duration::from_secs(10));
    }
}
