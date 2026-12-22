//! One process table for every liveness probe of a poll.
//!
//! Each provider asks which agent processes run. With a table of its own per
//! provider, one poll read every process on the machine five or six times,
//! and on macOS each read of a process copies its arguments and environment.
//! Here the probes of one poll share one read, and while the set of process
//! ids has not changed, a poll only lists the ids.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Probes that ask within this time of the last read share it. Shorter than
/// the pause between two polls (`file_events`), so each poll reads anew.
const SHARED_FOR: Duration = Duration::from_millis(250);

/// How often the table starts over although no id came or went: an id may
/// have been given to another process between two polls, and a process that
/// ran `exec` keeps its first name in a table that already knows it.
const FULL_READ_EVERY: Duration = Duration::from_secs(30);

struct Table {
    system: System,
    read_at: Option<Instant>,
    /// When every process was first read into this `system`.
    started_at: Option<Instant>,
}

static TABLE: Mutex<Option<Table>> = Mutex::new(None);

/// What a read of the table has to do.
#[derive(Debug, PartialEq)]
enum Read {
    /// The last read is recent enough.
    Nothing,
    All,
    /// Only these ids: new ones, and ended ones to take out.
    Changed(Vec<u32>),
}

fn plan(
    now: Instant,
    read_at: Option<Instant>,
    known: &HashSet<u32>,
    list: impl FnOnce() -> Option<HashSet<u32>>,
) -> Read {
    let Some(read_at) = read_at else {
        return Read::All;
    };
    if now.saturating_duration_since(read_at) < SHARED_FOR {
        return Read::Nothing;
    }
    match list() {
        Some(running) if !running.is_empty() => {
            Read::Changed(running.symmetric_difference(known).copied().collect())
        }
        _ => Read::All,
    }
}

/// Calls `read` with the table of running processes: names, start times and
/// arguments (as of when each process was first seen). `read` may refresh
/// single processes for more. `None` where the process table cannot be read.
///
/// The table is locked while `read` runs, so `read` must not call this again.
pub(crate) fn with_processes<R>(read: impl FnOnce(&mut System) -> R) -> Option<R> {
    if !sysinfo::IS_SUPPORTED_SYSTEM {
        return None;
    }
    let mut table = TABLE.lock().unwrap_or_else(|e| e.into_inner());
    let table = table.get_or_insert_with(|| Table {
        system: System::new(),
        read_at: None,
        started_at: None,
    });
    let now = Instant::now();
    if table
        .started_at
        .is_none_or(|at| now.saturating_duration_since(at) >= FULL_READ_EVERY)
    {
        *table = Table {
            system: System::new(),
            read_at: None,
            started_at: Some(now),
        };
    }
    let kind = ProcessRefreshKind::new().with_cmd(UpdateKind::OnlyIfNotSet);
    let known: HashSet<u32> = table
        .system
        .processes()
        .keys()
        .map(|p| p.as_u32())
        .collect();
    match plan(now, table.read_at, &known, list_pids) {
        Read::Nothing => {}
        Read::All => {
            table
                .system
                .refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            table.read_at = Some(now);
        }
        Read::Changed(pids) => {
            if !pids.is_empty() {
                let pids: Vec<Pid> = pids.into_iter().map(Pid::from_u32).collect();
                table.system.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&pids),
                    true,
                    kind,
                );
            }
            table.read_at = Some(now);
        }
    }
    // The table always contains c9watch itself; empty means it failed.
    if table.system.processes().is_empty() {
        table.started_at = None;
        return None;
    }
    Some(read(&mut table.system))
}

/// The ids of all running processes, without reading the processes.
#[cfg(target_os = "macos")]
fn list_pids() -> Option<HashSet<u32>> {
    // SAFETY: with no buffer the call only returns the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Room for processes that start between the two calls.
    let mut pids = vec![0 as libc::pid_t; usize::try_from(count).ok()? + 64];
    let bytes = libc::c_int::try_from(std::mem::size_of_val(pids.as_slice())).ok()?;
    // SAFETY: the buffer is writable for `bytes` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let count = usize::try_from(count).ok().filter(|count| *count > 0)?;
    // A full buffer may have cut the list.
    if count >= pids.len() {
        return None;
    }
    pids.truncate(count);
    Some(
        pids.into_iter()
            .filter_map(|p| u32::try_from(p).ok())
            .collect(),
    )
}

/// Elsewhere every read is a full one: sysinfo's Linux table also holds
/// threads, which a list of processes does not name.
#[cfg(not(target_os = "macos"))]
fn list_pids() -> Option<HashSet<u32>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[u32]) -> HashSet<u32> {
        ids.iter().copied().collect()
    }

    #[test]
    fn a_read_does_only_what_changed_since_the_last_one() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let known = ids(&[1, 2, 3]);
        let plan_at = |ms, list: Option<HashSet<u32>>| plan(at(ms), Some(start), &known, || list);
        assert_eq!(plan(start, None, &ids(&[]), || None), Read::All);
        assert_eq!(plan_at(100, None), Read::Nothing);
        assert_eq!(plan_at(500, Some(known.clone())), Read::Changed(vec![]));
        let Read::Changed(mut changed) = plan_at(500, Some(ids(&[1, 3, 4]))) else {
            panic!("only the new and the ended process are read");
        };
        changed.sort_unstable();
        assert_eq!(changed, [2, 4]);
        // No list of ids, or a failed one: everything is read.
        assert_eq!(plan_at(500, None), Read::All);
        assert_eq!(plan_at(500, Some(ids(&[]))), Read::All);
    }

    /// A process that starts and ends shows up and goes away, with its
    /// arguments, whatever read the table does.
    #[cfg(unix)]
    #[test]
    fn a_started_process_appears_and_an_ended_one_goes() {
        let seen = |pid: u32| {
            std::thread::sleep(SHARED_FOR + Duration::from_millis(20));
            with_processes(|system| {
                system.process(Pid::from_u32(pid)).map(|process| {
                    let args = process.cmd().iter();
                    args.map(|a| a.to_string_lossy().into_owned()).collect()
                })
            })
            .unwrap()
        };
        assert!(seen(std::process::id()).is_some());
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let args: Vec<String> = seen(child.id()).expect("the new process is in the table");
        assert_eq!(args.last().map(String::as_str), Some("60"));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(seen(child.id()), None);
    }
}
