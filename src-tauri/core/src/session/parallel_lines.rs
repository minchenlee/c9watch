//! Reads the lines of one large JSONL file on several threads, in order.
//!
//! Parsing JSON takes most of the time a transcript of tens or hundreds of
//! megabytes needs, and each line parses on its own. [`map_lines`] cuts the
//! file into chunks, maps the lines of each chunk on a worker thread and
//! hands the results to the caller in file order, a few chunks at a time, so
//! memory stays bounded whatever the file's size.

use std::fs::File;
use std::io;
use std::sync::mpsc::sync_channel;

/// Bytes one worker reads and maps at a time.
const CHUNK_BYTES: u64 = 1024 * 1024;

/// More threads than this gain little: the caller folds on one thread.
const MAX_WORKERS: usize = 6;

/// How much is read at a time to find the end of a chunk's last line.
const EXTEND_BYTES: u64 = 64 * 1024;

/// What [`map_lines`] read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadLines {
    /// The offset after the last complete line.
    pub(crate) consumed: u64,
    /// The bytes after it: a line that has no newline yet.
    pub(crate) partial: Vec<u8>,
}

struct Chunk<T> {
    mapped: Vec<T>,
    /// Set when this chunk holds the end of a complete line.
    consumed: Option<u64>,
    partial: Vec<u8>,
}

/// Calls `map` with every complete line (without its newline) of the first
/// `len` bytes of `file`, on up to `threads` threads, and `fold` with the results in
/// file order on this one. `fold` also gets the offset read so far.
pub(crate) fn map_lines<T: Send>(
    file: &File,
    len: u64,
    threads: usize,
    map: impl Fn(&[u8]) -> T + Sync,
    fold: impl FnMut(T, u64),
) -> io::Result<ReadLines> {
    map_lines_with(file, len, CHUNK_BYTES, threads.min(MAX_WORKERS), map, fold)
}

/// The `threads` for a file that is read alone.
pub(crate) fn all_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

fn map_lines_with<T: Send>(
    file: &File,
    len: u64,
    chunk_bytes: u64,
    workers: usize,
    map: impl Fn(&[u8]) -> T + Sync,
    mut fold: impl FnMut(T, u64),
) -> io::Result<ReadLines> {
    let chunks = len.div_ceil(chunk_bytes);
    let mut read = ReadLines {
        consumed: 0,
        partial: Vec::new(),
    };
    let mut take = |index: u64, chunk: Chunk<T>| {
        let position = ((index + 1) * chunk_bytes).min(len);
        for item in chunk.mapped {
            fold(item, position);
        }
        if let Some(consumed) = chunk.consumed {
            read.consumed = consumed;
        }
        if !chunk.partial.is_empty() {
            read.partial = chunk.partial;
        }
    };
    let read_chunk = |index: u64| {
        let start = index * chunk_bytes;
        map_chunk(file, len, start, (start + chunk_bytes).min(len), &map)
    };

    let workers = u64::try_from(workers).unwrap_or(1).min(chunks).max(1);
    if workers == 1 {
        for index in 0..chunks {
            take(index, read_chunk(index)?);
        }
        return Ok(read);
    }

    std::thread::scope(|scope| {
        // Worker `w` reads chunks w, w + workers, ... and waits once it is
        // two chunks ahead of the fold.
        let mut results = Vec::new();
        for worker in 0..workers {
            let (sender, receiver) = sync_channel(1);
            results.push(receiver);
            let read_chunk = &read_chunk;
            scope.spawn(move || {
                for index in (worker..chunks).step_by(workers as usize) {
                    let chunk = read_chunk(index);
                    let failed = chunk.is_err();
                    if sender.send(chunk).is_err() || failed {
                        return;
                    }
                }
            });
        }
        for index in 0..chunks {
            let chunk = results[(index % workers) as usize]
                .recv()
                .map_err(|_| io::Error::other("a transcript reader thread stopped"))??;
            take(index, chunk);
        }
        // Dropping `results` on an early return ends the waiting workers.
        Ok(())
    })
    .map(|()| read)
}

/// The lines that start in `start..end`. A line belongs to the chunk it
/// starts in, however far it reaches past the end.
fn map_chunk<T>(
    file: &File,
    len: u64,
    start: u64,
    end: u64,
    map: impl Fn(&[u8]) -> T,
) -> io::Result<Chunk<T>> {
    let mut chunk = Chunk {
        mapped: Vec::new(),
        consumed: None,
        partial: Vec::new(),
    };
    // One byte earlier: a newline there means a line starts at `start`.
    let base = start.saturating_sub(1);
    let mut buffer = Vec::new();
    read_range(file, base, end, &mut buffer)?;
    let mut line_start = if start == 0 {
        0
    } else {
        match memchr::memchr(b'\n', &buffer) {
            Some(newline) => newline + 1,
            None => return Ok(chunk),
        }
    };
    let own = buffer.len();
    let mut searched = line_start;
    while line_start < own {
        match memchr::memchr(b'\n', &buffer[searched..]) {
            Some(newline) => {
                let newline = searched + newline;
                chunk.mapped.push(map(&buffer[line_start..newline]));
                line_start = newline + 1;
                searched = line_start;
                chunk.consumed = Some(base + line_start as u64);
            }
            None => {
                searched = buffer.len();
                let position = base + searched as u64;
                if position >= len {
                    chunk.partial = buffer.split_off(line_start);
                    break;
                }
                // Twice as much each time, for a line of many megabytes.
                let more = EXTEND_BYTES.max(position - base - line_start as u64);
                read_range(file, position, (position + more).min(len), &mut buffer)?;
            }
        }
    }
    Ok(chunk)
}

/// Appends the bytes `start..end` of `file` to `buffer`. Reads at given
/// offsets, so threads can share the open file.
fn read_range(file: &File, start: u64, end: u64, buffer: &mut Vec<u8>) -> io::Result<()> {
    let old = buffer.len();
    buffer.resize(old + (end - start) as usize, 0);
    let mut filled = old;
    while filled < buffer.len() {
        let position = start + (filled - old) as u64;
        match read_at(file, &mut buffer[filled..], position) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file became shorter while it was read",
                ))
            }
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(content: &[u8], chunk_bytes: u64, workers: usize) -> (Vec<Vec<u8>>, ReadLines) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, content).unwrap();
        let file = File::open(&path).unwrap();
        let mut lines = Vec::new();
        let read = map_lines_with(
            &file,
            content.len() as u64,
            chunk_bytes,
            workers,
            <[u8]>::to_vec,
            |line, _| lines.push(line),
        )
        .unwrap();
        (lines, read)
    }

    /// Whatever the chunk size cuts through, the lines are those a plain
    /// read gives, each once and in order.
    #[test]
    fn every_line_is_read_once_and_in_order_at_every_chunk_size() {
        let long = "x".repeat(200);
        let files = [
            String::new(),
            "\n".to_string(),
            "one".to_string(),
            "one\n".to_string(),
            "\n\none\n\ntwo\n".to_string(),
            format!("a\n{long}\nb\n{long}\n{long}\nc"),
            (0..60).map(|i| format!("line {i}\n")).collect(),
        ];
        for content in files {
            let bytes = content.as_bytes();
            let complete = content.rfind('\n').map_or(0, |at| at + 1);
            let expected: Vec<Vec<u8>> = content[..complete]
                .split_terminator('\n')
                .map(|line| line.as_bytes().to_vec())
                .collect();
            for chunk_bytes in 1..70 {
                for workers in [1, 3] {
                    let (lines, read) = read(bytes, chunk_bytes, workers);
                    assert_eq!(lines, expected, "chunks of {chunk_bytes}: {content:?}");
                    assert_eq!(read.consumed, complete as u64);
                    assert_eq!(read.partial, &bytes[complete..]);
                }
            }
        }
    }

    #[test]
    fn a_line_longer_than_many_chunks_is_read_whole() {
        let long = "y".repeat(3 * EXTEND_BYTES as usize);
        let (lines, read) = read(format!("a\n{long}\nb\n").as_bytes(), 1000, 4);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].len(), long.len());
        assert!(read.partial.is_empty());
    }

    #[test]
    fn a_file_that_became_shorter_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, "a\nb\n").unwrap();
        let file = File::open(&path).unwrap();
        for workers in [1, 4] {
            let result = map_lines_with(&file, 100, 10, workers, |_| (), |_, _| {});
            assert!(result.is_err());
        }
    }
}
