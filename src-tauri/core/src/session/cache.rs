//! Shared cache-consistency rules for provider-specific transcript readers.
//!
//! The parsers intentionally remain provider-specific.  They do, however,
//! need the same conservative rule before treating metadata equality as proof
//! that a cached transcript summary is still current.

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Keep small transcripts exact while avoiding a full-history read on every
/// poll of a large live transcript. The Claude-specific caches and the Cursor
/// transcript reader share these values, but each cache owns its validation
/// state independently.
pub(crate) const EXACT_PREFIX_VERIFY_LIMIT: u64 = 4 * 1024 * 1024;
pub(crate) const PREFIX_GUARD_BYTES: u64 = 64 * 1024;
pub(crate) const MIN_FULL_VERIFY_GROWTH_BYTES: u64 = 1024 * 1024;
pub(crate) const FULL_VERIFY_GROWTH_DIVISOR: u64 = 8;
pub(crate) const PREFIX_FULL_REVALIDATION_INTERVAL: Duration = Duration::from_secs(60);

/// Open `path` for reading only if it is a regular file, not through a
/// symlink in its last component. The open does not block, so a FIFO or
/// device under a transcript's name can never hang a detection tick; it is
/// refused instead.
pub(crate) fn open_regular(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Where a cached transcript reader gets its file: a path, opened anew for
/// each read, or a descriptor already checked (each read gets a copy, which
/// the reader seeks before it reads, and one copy is read at a time).
pub(crate) trait Source: Copy {
    fn open(self) -> io::Result<fs::File>;
    fn metadata(self) -> io::Result<fs::Metadata>;
}

impl Source for &Path {
    fn open(self) -> io::Result<fs::File> {
        open_regular(self)
    }

    fn metadata(self) -> io::Result<fs::Metadata> {
        fs::metadata(self)
    }
}

impl Source for &std::path::PathBuf {
    fn open(self) -> io::Result<fs::File> {
        open_regular(self)
    }

    fn metadata(self) -> io::Result<fs::Metadata> {
        fs::metadata(self)
    }
}

impl Source for &fs::File {
    fn open(self) -> io::Result<fs::File> {
        self.try_clone()
    }

    fn metadata(self) -> io::Result<fs::Metadata> {
        fs::File::metadata(self)
    }
}

pub(super) const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

/// Single-lane FNV-1a used by Codex's monitor and persisted archive.
pub(super) fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Hash at most `len` bytes from the current position. A short sample is
/// valid for the monitor; the archive requires a complete prefix.
pub(super) fn hash_sample(reader: impl Read, len: u64) -> io::Result<(u64, u64)> {
    let mut sample = reader.take(len);
    let mut buffer = [0; 8192];
    let mut hash = FNV_OFFSET_BASIS;
    loop {
        let n = sample.read(&mut buffer)?;
        if n == 0 {
            return Ok((hash, len - sample.limit()));
        }
        hash = hash_bytes(hash, &buffer[..n]);
    }
}

const HASH_LANES: usize = 8;

/// Upper bound on the line bytes one `LineBatches` batch holds. Callers parse
/// a batch before asking for the next one, so a cold read of an 800 MB live
/// transcript costs about one batch of memory instead of the whole file.
pub(crate) const LINE_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Reads non-empty JSONL lines starting at `offset` bytes into the file, up
/// to EOF, in batches of about `LINE_BATCH_BYTES`. `consumed` is the byte
/// offset immediately after the last *complete* line read so far.
///
/// A trailing line with no terminating newline (the file was read mid-write)
/// is left unconsumed rather than parsed: its bytes are not counted in
/// `consumed`, so the next read re-reads it from the start once it's
/// actually complete, instead of an incremental reader silently resuming
/// from the middle of a line.
pub(crate) struct LineBatches {
    reader: BufReader<fs::File>,
    consumed: u64,
    done: bool,
    /// The hash of every consumed byte, when the caller asked for it.
    hash: Option<ContentHash>,
}

impl LineBatches {
    pub(crate) fn open(path: impl Source, offset: u64) -> io::Result<Self> {
        let mut file = path.open()?;
        file.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            reader: BufReader::new(file),
            consumed: offset,
            done: false,
            hash: None,
        })
    }

    /// Reads from the start of the file and hashes every consumed byte, so
    /// a cold build gets its prefix hash from the same read as its lines
    /// instead of reading the file a second time.
    fn open_hashing(path: impl Source) -> io::Result<Self> {
        let mut batches = Self::open(path, 0)?;
        batches.hash = Some(ContentHash::new());
        Ok(batches)
    }

    pub(crate) fn consumed(&self) -> u64 {
        self.consumed
    }

    /// The next batch, or `None` at EOF (or at an incomplete trailing line).
    pub(crate) fn next_batch(&mut self) -> io::Result<Option<Vec<String>>> {
        let mut lines = Vec::new();
        let mut bytes = 0;
        let mut buf = Vec::new();
        while !self.done && bytes < LINE_BATCH_BYTES {
            buf.clear();
            // Bytes first: a line cut mid-write can end inside a UTF-8
            // character, and must stay unconsumed rather than fail the read.
            let n = self.reader.read_until(b'\n', &mut buf)?;
            if n == 0 || buf.last() != Some(&b'\n') {
                // EOF, or an incomplete trailing line — stop without consuming it.
                self.done = true;
                break;
            }
            let line = std::str::from_utf8(&buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if let Some(hash) = &mut self.hash {
                hash.feed(self.consumed, &buf);
            }
            self.consumed += n as u64;
            bytes += n;
            let trimmed = line.trim_end_matches(['\n', '\r']);
            if !trimmed.trim().is_empty() {
                lines.push(trimmed.to_string());
            }
        }
        Ok((bytes > 0).then_some(lines))
    }

    /// Folds every remaining batch into `value`.
    pub(crate) fn fold<T>(
        &mut self,
        mut value: T,
        mut fold: impl FnMut(T, &[String]) -> T,
    ) -> io::Result<T> {
        while let Some(batch) = self.next_batch()? {
            value = fold(value, &batch);
        }
        Ok(value)
    }
}

/// `build` over the first batch of `path`, then `fold` over each later one,
/// so a cold read holds one batch at a time. Returns the value and the
/// offset after the last complete line.
pub(crate) fn build_from_line_batches<T>(
    path: impl Source,
    build: impl FnOnce(&[String]) -> T,
    fold: impl FnMut(T, &[String]) -> T,
) -> io::Result<(T, u64)> {
    let mut batches = LineBatches::open(path, 0)?;
    let first = batches.next_batch()?.unwrap_or_default();
    let value = build(&first);
    drop(first);
    let value = batches.fold(value, fold)?;
    Ok((value, batches.consumed()))
}

/// `build_from_line_batches`, also returning the prefix snapshot of the
/// bytes it consumed. The hash comes from the read itself; only the
/// fixed-size head/tail guard is read again.
fn build_with_prefix_snapshot<T>(
    path: impl Source,
    build: impl FnOnce(&[String]) -> T,
    fold: impl FnMut(T, &[String]) -> T,
) -> io::Result<(T, u64, Option<PrefixSnapshot>)> {
    let mut batches = LineBatches::open_hashing(path)?;
    let first = batches.next_batch()?.unwrap_or_default();
    let value = build(&first);
    drop(first);
    let value = batches.fold(value, fold)?;
    let offset = batches.consumed();
    let prefix = batches.hash.and_then(|hash| {
        let (guard, _) = hash_prefix_guard(path, offset).ok()?;
        Some(PrefixSnapshot { hash, guard })
    });
    Ok((value, offset, prefix))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrefixGuard {
    pub(crate) len: u64,
    pub(crate) head_hash: ContentHash,
    pub(crate) tail_hash: ContentHash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrefixSnapshot {
    pub(crate) hash: ContentHash,
    pub(crate) guard: PrefixGuard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrefixValidationKind {
    Full,
    Guard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrefixValidation {
    pub(crate) snapshot: PrefixSnapshot,
    pub(crate) kind: PrefixValidationKind,
    pub(crate) bytes_read: u64,
}

/// FNV-1a over eight interleaved lanes: lane `i` hashes the bytes whose file
/// offset is congruent to `i` modulo eight. The lanes are independent multiply
/// chains, so hashing runs several times faster than single-lane FNV, and
/// keying lanes by file offset keeps the result independent of how reads
/// split the range, which `extend_prefix_snapshot` relies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentHash([u64; HASH_LANES]);

impl ContentHash {
    fn new() -> Self {
        Self([FNV_OFFSET_BASIS; HASH_LANES])
    }

    fn feed(&mut self, offset: u64, bytes: &[u8]) {
        let lanes = &mut self.0;
        let misalignment = (offset % HASH_LANES as u64) as usize;
        let lead = ((HASH_LANES - misalignment) % HASH_LANES).min(bytes.len());
        let (head, rest) = bytes.split_at(lead);
        for (i, byte) in head.iter().enumerate() {
            let lane = &mut lanes[misalignment + i];
            *lane = (*lane ^ u64::from(*byte)).wrapping_mul(FNV_PRIME);
        }
        let mut chunks = rest.chunks_exact(HASH_LANES);
        for chunk in &mut chunks {
            for (lane, byte) in lanes.iter_mut().zip(chunk) {
                *lane = (*lane ^ u64::from(*byte)).wrapping_mul(FNV_PRIME);
            }
        }
        for (lane, byte) in lanes.iter_mut().zip(chunks.remainder()) {
            *lane = (*lane ^ u64::from(*byte)).wrapping_mul(FNV_PRIME);
        }
    }
}

fn hash_range(path: impl Source, start: u64, end: u64) -> io::Result<(ContentHash, u64)> {
    if end < start {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "prefix range ends before it starts",
        ));
    }
    if path.metadata()?.len() < end {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "file is shorter than the requested prefix range",
        ));
    }

    let mut file = path.open()?;
    file.seek(SeekFrom::Start(start))?;
    let mut hash = ContentHash::new();
    let mut remaining = end - start;
    let mut bytes_read = 0;
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        let want = buffer.len().min(remaining as usize);
        let read = file.read(&mut buffer[..want])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "file ended while hashing a prefix range",
            ));
        }
        hash.feed(start + bytes_read, &buffer[..read]);
        remaining -= read as u64;
        bytes_read += read as u64;
    }
    Ok((hash, bytes_read))
}

fn hash_prefix_guard(path: impl Source, len: u64) -> io::Result<(PrefixGuard, u64)> {
    let head_len = len.min(PREFIX_GUARD_BYTES);
    let (head_hash, head_bytes) = hash_range(path, 0, head_len)?;
    if len <= PREFIX_GUARD_BYTES {
        return Ok((
            PrefixGuard {
                len,
                head_hash,
                tail_hash: head_hash,
            },
            head_bytes,
        ));
    }

    let tail_start = len.saturating_sub(PREFIX_GUARD_BYTES);
    let (tail_hash, tail_bytes) = hash_range(path, tail_start, len)?;
    Ok((
        PrefixGuard {
            len,
            head_hash,
            tail_hash,
        },
        head_bytes + tail_bytes,
    ))
}

/// The head and tail guard of the first `len` bytes of the file at `path`,
/// as plain numbers a cache can keep between processes: the length, then
/// the two hashes. `None` when the file is shorter or cannot be read.
pub(crate) fn prefix_guard_words(path: impl Source, len: u64) -> Option<Vec<u64>> {
    if path.metadata().ok()?.len() < len {
        return None;
    }
    let (guard, _) = hash_prefix_guard(path, len).ok()?;
    let mut words = vec![guard.len];
    words.extend(guard.head_hash.0);
    words.extend(guard.tail_hash.0);
    Some(words)
}

fn hash_file_prefix_with_bytes(path: impl Source, len: u64) -> io::Result<(PrefixSnapshot, u64)> {
    let (hash, full_bytes) = hash_range(path, 0, len)?;
    let (guard, guard_bytes) = hash_prefix_guard(path, len)?;
    Ok((PrefixSnapshot { hash, guard }, full_bytes + guard_bytes))
}

/// Hash the first `len` bytes and store both an exact prefix hash and the
/// bounded head/tail guard used between full validations.
pub(crate) fn hash_file_prefix(path: impl Source, len: u64) -> io::Result<PrefixSnapshot> {
    hash_file_prefix_with_bytes(path, len).map(|(snapshot, _)| snapshot)
}

/// Extend an existing prefix hash over the newly complete bytes and refresh
/// the bounded guard for the new prefix length.
pub(crate) fn extend_prefix_snapshot(
    path: impl Source,
    start: u64,
    end: u64,
    previous: PrefixSnapshot,
) -> io::Result<PrefixSnapshot> {
    if end < start {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "prefix range ends before it starts",
        ));
    }
    if path.metadata()?.len() < end {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "file is shorter than the requested prefix range",
        ));
    }

    let suffix_len = end.saturating_sub(start);
    let mut hash = previous.hash;
    if suffix_len > 0 {
        let mut file = path.open()?;
        file.seek(SeekFrom::Start(start))?;
        let mut remaining = suffix_len;
        let mut position = start;
        let mut buffer = [0u8; 64 * 1024];
        while remaining > 0 {
            let want = buffer.len().min(remaining as usize);
            let read = file.read(&mut buffer[..want])?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "file ended while extending a prefix hash",
                ));
            }
            hash.feed(position, &buffer[..read]);
            position += read as u64;
            remaining -= read as u64;
        }
    }
    let (guard, _) = hash_prefix_guard(path, end)?;
    Ok(PrefixSnapshot { hash, guard })
}

pub(crate) fn next_full_verify_offset(offset: u64) -> u64 {
    if offset <= EXACT_PREFIX_VERIFY_LIMIT {
        return offset;
    }
    let growth = (offset / FULL_VERIFY_GROWTH_DIVISOR).max(MIN_FULL_VERIFY_GROWTH_BYTES);
    offset.saturating_add(growth)
}

/// Validate the cached prefix. Small prefixes and scheduled/deadline checks
/// read the whole cached prefix; otherwise only fixed-size head/tail guards
/// are read. The deadline is checked on lookup, not in a background task, so
/// the contract is "no later than the next lookup after 60 seconds".
pub(crate) fn validate_cached_prefix(
    path: impl Source,
    expected: PrefixSnapshot,
    next_full_verify_offset: u64,
    last_full_validation_at: Instant,
    now: Instant,
) -> Option<PrefixValidation> {
    let prefix_len = expected.guard.len;
    let full_validation_due = prefix_len <= EXACT_PREFIX_VERIFY_LIMIT
        || prefix_len >= next_full_verify_offset
        || now.saturating_duration_since(last_full_validation_at)
            >= PREFIX_FULL_REVALIDATION_INTERVAL;

    if full_validation_due {
        let (snapshot, bytes_read) = hash_file_prefix_with_bytes(path, prefix_len).ok()?;
        return (snapshot == expected).then_some(PrefixValidation {
            snapshot,
            kind: PrefixValidationKind::Full,
            bytes_read,
        });
    }

    let (guard, bytes_read) = hash_prefix_guard(path, prefix_len).ok()?;
    (guard == expected.guard).then_some(PrefixValidation {
        snapshot: PrefixSnapshot {
            hash: expected.hash,
            guard,
        },
        kind: PrefixValidationKind::Guard,
        bytes_read,
    })
}

/// One cached, incrementally maintained summary of an append-only JSONL file.
///
/// `value` is whatever the caller folds the file's lines into (a subagent
/// list, a message count). The other fields are the version stamp and byte
/// offset `value` is current as of, plus the prefix-validation state that
/// [`refresh_incremental_entry`] uses to decide whether the cached prefix can
/// still be trusted.
pub(crate) struct IncrementalEntry<T> {
    pub(crate) stamp: FileVersion,
    pub(crate) offset: u64,
    pub(crate) value: T,
    pub(crate) prefix: Option<PrefixSnapshot>,
    pub(crate) next_full_verify_offset: u64,
    pub(crate) last_full_validation_at: Instant,
    #[cfg(test)]
    pub(crate) last_prefix_validation_bytes: u64,
    pub(crate) last_access: Instant,
}

/// An [`IncrementalEntry`] as `session::scan_store` keeps it between
/// processes: everything but the two instants, which a new process starts
/// from the time it read the entry.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredEntry<T> {
    len: u64,
    modified_ns: u64,
    changed_ns: u64,
    identity: u64,
    offset: u64,
    hash: [u64; HASH_LANES],
    guard_len: u64,
    head: [u64; HASH_LANES],
    tail: [u64; HASH_LANES],
    next_full_verify_offset: u64,
    pub(crate) value: T,
}

impl<T> StoredEntry<T> {
    /// When the file last changed, as of this entry.
    pub(crate) fn modified_nanos(&self) -> u64 {
        self.modified_ns
    }
}

impl<T> IncrementalEntry<T> {
    /// The entry for the store, with `value` as the store writes it. `None`
    /// for an entry a later process could not trust: no prefix hash, or a
    /// stamp too weak for the unchanged fast path.
    pub(crate) fn to_stored<U>(&self, value: impl FnOnce(&T) -> U) -> Option<StoredEntry<U>> {
        let prefix = self.prefix?;
        if !self.stamp.supports_unchanged_fast_path() {
            return None;
        }
        Some(StoredEntry {
            len: self.stamp.len,
            modified_ns: u64::try_from(self.stamp.modified_nanos).ok()?,
            changed_ns: u64::try_from(self.stamp.changed_nanos).ok()?,
            identity: self.stamp.identity,
            offset: self.offset,
            hash: prefix.hash.0,
            guard_len: prefix.guard.len,
            head: prefix.guard.head_hash.0,
            tail: prefix.guard.tail_hash.0,
            next_full_verify_offset: self.next_full_verify_offset,
            value: value(&self.value),
        })
    }

    /// The entry a stored one stands for, as of `now`. A file with the same
    /// stamp is then answered from it for the next
    /// [`PREFIX_FULL_REVALIDATION_INTERVAL`], as an entry this process built
    /// would be; a grown file has its prefix checked before its new lines
    /// are folded in.
    pub(crate) fn from_stored<U>(
        stored: StoredEntry<U>,
        value: impl FnOnce(U) -> T,
        now: Instant,
    ) -> Self {
        Self {
            stamp: FileVersion {
                len: stored.len,
                modified_nanos: u128::from(stored.modified_ns),
                changed_nanos: u128::from(stored.changed_ns),
                identity: stored.identity,
            },
            offset: stored.offset,
            value: value(stored.value),
            prefix: Some(PrefixSnapshot {
                hash: ContentHash(stored.hash),
                guard: PrefixGuard {
                    len: stored.guard_len,
                    head_hash: ContentHash(stored.head),
                    tail_hash: ContentHash(stored.tail),
                },
            }),
            next_full_verify_offset: stored.next_full_verify_offset,
            last_full_validation_at: now,
            #[cfg(test)]
            last_prefix_validation_bytes: 0,
            last_access: now,
        }
    }
}

/// Bring one cache entry up to date with the file at `path`.
///
/// `previous` is the entry the caller took out of its cache (if any) and
/// `stamp` the file version the caller read before taking its lock. The steps
/// run in this order:
///
/// 1. Unchanged strong stamp inside the full-revalidation interval: return the
///    entry as is, with only `last_access` bumped.
/// 2. Unchanged strong stamp past the deadline: validate the cached prefix and
///    keep the value. A guard-only validation keeps the previous
///    `next_full_verify_offset` and `last_full_validation_at`.
/// 3. Same-file growth: validate the prefix, read the newly complete lines
///    from the cached offset, extend the prefix hash, and `fold` the new lines
///    into the cached value.
/// 4. Otherwise (or when any step above fails): read the whole file and
///    `build` the value from scratch.
///
/// Returns `None` when the full read fails; the caller then drops its entry.
/// The function holds no lock and touches no cache, so each caller keeps its
/// own storage, lock, poison fallback and eviction policy.
pub(crate) fn refresh_incremental_entry<T>(
    previous: Option<IncrementalEntry<T>>,
    path: impl Source,
    stamp: FileVersion,
    now: Instant,
    build: impl FnOnce(&[String]) -> T,
    mut fold: impl FnMut(T, &[String]) -> T,
) -> Option<IncrementalEntry<T>> {
    if let Some(entry) = previous
        .and_then(|existing| advance_incremental_entry(existing, path, stamp, now, &mut fold))
    {
        return Some(entry);
    }

    let (value, offset, prefix) = build_with_prefix_snapshot(path, build, fold).ok()?;
    Some(new_incremental_entry(stamp, offset, value, prefix, now))
}

fn new_incremental_entry<T>(
    stamp: FileVersion,
    offset: u64,
    value: T,
    prefix: Option<PrefixSnapshot>,
    now: Instant,
) -> IncrementalEntry<T> {
    IncrementalEntry {
        stamp,
        offset,
        value,
        prefix,
        next_full_verify_offset: next_full_verify_offset(offset),
        last_full_validation_at: now,
        #[cfg(test)]
        last_prefix_validation_bytes: 0,
        last_access: now,
    }
}

/// Step 4 of [`refresh_incremental_entry`] for a large file: the lines are
/// mapped on several threads (`session::parallel_lines`) and folded in
/// order, while another thread hashes the prefix. With `threads` at 1 all of
/// it happens on this thread.
pub(crate) fn build_incremental_entry_parallel<T, M: Send>(
    file: &fs::File,
    stamp: FileVersion,
    now: Instant,
    threads: usize,
    mut value: T,
    map: impl Fn(&[u8]) -> M + Sync,
    mut fold: impl FnMut(&mut T, M),
) -> io::Result<IncrementalEntry<T>> {
    let complete = complete_lines_len(file, stamp.len)?;
    let read_lines = || {
        super::parallel_lines::map_lines(file, complete, threads, map, |mapped, _| {
            fold(&mut value, mapped)
        })
    };
    let (read, prefix) = if threads <= 1 {
        (read_lines()?, hash_file_prefix(file, complete)?)
    } else {
        let (read, prefix) = std::thread::scope(|scope| {
            let hash = scope.spawn(|| hash_file_prefix(file, complete));
            (read_lines(), hash.join())
        });
        let prefix = prefix.map_err(|_| io::Error::other("the prefix hash thread stopped"))?;
        (read?, prefix?)
    };
    Ok(new_incremental_entry(
        stamp,
        read.consumed,
        value,
        Some(prefix),
        now,
    ))
}

/// The offset after the last newline in the first `len` bytes of `file`.
pub(crate) fn complete_lines_len(file: &fs::File, len: u64) -> io::Result<u64> {
    let mut file = file.try_clone()?;
    let mut end = len;
    let mut buffer = Vec::new();
    while end > 0 {
        let start = end.saturating_sub(PREFIX_GUARD_BYTES);
        buffer.resize((end - start) as usize, 0);
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer)?;
        if let Some(newline) = memchr::memrchr(b'\n', &buffer) {
            return Ok(start + newline as u64 + 1);
        }
        end = start;
    }
    Ok(0)
}

/// Steps 1 to 3 of [`refresh_incremental_entry`]: `None` when the file has
/// to be read from its start.
pub(crate) fn advance_incremental_entry<T>(
    mut existing: IncrementalEntry<T>,
    path: impl Source,
    stamp: FileVersion,
    now: Instant,
    mut fold: impl FnMut(T, &[String]) -> T,
) -> Option<IncrementalEntry<T>> {
    {
        if let Some(previous_prefix) = existing.prefix {
            if existing.stamp == stamp && stamp.supports_unchanged_fast_path() {
                if now.saturating_duration_since(existing.last_full_validation_at)
                    < PREFIX_FULL_REVALIDATION_INTERVAL
                {
                    existing.last_access = now;
                    return Some(existing);
                }

                if let Some(validation) = validate_cached_prefix(
                    path,
                    previous_prefix,
                    existing.next_full_verify_offset,
                    existing.last_full_validation_at,
                    now,
                ) {
                    existing.prefix = Some(validation.snapshot);
                    if validation.kind == PrefixValidationKind::Full {
                        existing.last_full_validation_at = now;
                        existing.next_full_verify_offset = next_full_verify_offset(existing.offset);
                    }
                    #[cfg(test)]
                    {
                        existing.last_prefix_validation_bytes = validation.bytes_read;
                    }
                    existing.last_access = now;
                    return Some(existing);
                }
            }

            if can_incrementally_read(existing.stamp, stamp) {
                if let Some(validation) = validate_cached_prefix(
                    path,
                    previous_prefix,
                    existing.next_full_verify_offset,
                    existing.last_full_validation_at,
                    now,
                ) {
                    let delta = LineBatches::open(path, existing.offset).and_then(|mut batches| {
                        let value = batches.fold(existing.value, &mut fold)?;
                        Ok((value, batches.consumed()))
                    });
                    if let Ok((value, new_offset)) = delta {
                        if let Ok(prefix) = extend_prefix_snapshot(
                            path,
                            existing.offset,
                            new_offset,
                            validation.snapshot,
                        ) {
                            let full_validation = validation.kind == PrefixValidationKind::Full;
                            return Some(IncrementalEntry {
                                stamp,
                                offset: new_offset,
                                value,
                                prefix: Some(prefix),
                                next_full_verify_offset: if full_validation {
                                    next_full_verify_offset(new_offset)
                                } else {
                                    existing.next_full_verify_offset
                                },
                                last_full_validation_at: if full_validation {
                                    now
                                } else {
                                    existing.last_full_validation_at
                                },
                                #[cfg(test)]
                                last_prefix_validation_bytes: validation.bytes_read,
                                last_access: now,
                            });
                        }
                    }
                }
            }
        }
    }
    None
}

/// Provider-neutral metadata version used by file-backed caches.
///
/// The parsers keep their own cache entries and parsing semantics, but they
/// now consume the same file-version primitive. `identity` is the Unix inode
/// when available and zero on platforms without a replacement identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileVersion {
    pub(crate) len: u64,
    pub(crate) modified_nanos: u128,
    pub(crate) changed_nanos: u128,
    pub(crate) identity: u64,
}

impl FileVersion {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        Self::from_metadata(&metadata)
    }

    pub(crate) fn from_metadata(metadata: &fs::Metadata) -> io::Result<Self> {
        let modified_nanos = metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let changed_nanos = metadata
                .ctime()
                .saturating_mul(1_000_000_000)
                .saturating_add(metadata.ctime_nsec())
                .max(0) as u128;
            Ok(Self {
                len: metadata.len(),
                modified_nanos,
                changed_nanos,
                identity: metadata.ino(),
            })
        }

        #[cfg(not(unix))]
        Ok(Self {
            len: metadata.len(),
            modified_nanos,
            changed_nanos: 0,
            identity: 0,
        })
    }

    pub(crate) fn supports_unchanged_fast_path(self) -> bool {
        has_strong_file_stamp(self.changed_nanos, self.identity)
    }
}

/// Whether a cache may use its append-only incremental path for `current`.
///
/// This is deliberately a conservative metadata gate, not a content proof:
/// a same-inode file that grows can still have been rewritten by a producer
/// that does not honor the append-only contract. Callers must use a full
/// reparse for weak metadata, equal-length observations, or shrink/rewrite
/// cases. In this repository, c9watch's own native-title writer explicitly
/// opens Claude JSONL with `append(true)`, but there is no Claude producer
/// implementation or compact/rewind fixture proving that every Claude live
/// update is append-only. Treat that producer behavior as a bounded contract
/// assumption; this function must not be broadened to treat `len >= offset`
/// as sufficient evidence.
pub(crate) fn can_incrementally_read(previous: FileVersion, current: FileVersion) -> bool {
    previous.supports_unchanged_fast_path()
        && current.supports_unchanged_fast_path()
        && previous.identity != 0
        && previous.identity == current.identity
        && current.len > previous.len
}

/// Return whether a file stamp is strong enough for an unchanged fast path.
///
/// A non-zero inode/file identity distinguishes replacement, while a
/// sub-second change time avoids trusting filesystems whose timestamps only
/// advance once per second.  Callers must content-validate or fully parse when
/// this returns false.
pub(crate) fn has_strong_file_stamp(changed_nanos: u128, file_id: u64) -> bool {
    file_id != 0 && changed_nanos != 0 && !changed_nanos.is_multiple_of(1_000_000_000)
}

#[cfg(test)]
mod tests {
    use super::{build_with_prefix_snapshot, LineBatches, LINE_BATCH_BYTES};
    use super::{can_incrementally_read, has_strong_file_stamp, FileVersion};
    use super::{hash_file_prefix, next_full_verify_offset, validate_cached_prefix};
    use std::time::{Duration, Instant};

    #[test]
    fn line_batches_split_large_reads_and_keep_every_line() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("big.jsonl");
        let line = format!("{{\"pad\":\"{}\"}}", "x".repeat(1000));
        let count = 2 * LINE_BATCH_BYTES / line.len() + 10;
        std::fs::write(&path, format!("{line}\n").repeat(count) + "\n{\"partial\"").unwrap();

        let mut batches = LineBatches::open(&path, 0).unwrap();
        let mut sizes = Vec::new();
        while let Some(batch) = batches.next_batch().unwrap() {
            assert!(batch.iter().all(|l| *l == line));
            sizes.push(batch.len());
        }

        assert_eq!(sizes.len(), 3, "two full batches and a remainder");
        // The blank line counts toward the offset but yields no entry, and
        // the unterminated trailing line is left for the next read.
        assert_eq!(sizes.iter().sum::<usize>(), count);
        assert_eq!(batches.consumed(), ((line.len() + 1) * count + 1) as u64);
    }

    #[test]
    fn line_batches_leave_a_line_cut_inside_a_character() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("t.jsonl");
        let mut bytes = "a\n".as_bytes().to_vec();
        bytes.extend_from_slice(&"中".as_bytes()[..2]);
        std::fs::write(&path, bytes).unwrap();

        let mut batches = LineBatches::open(&path, 0).unwrap();
        assert_eq!(batches.next_batch().unwrap(), Some(vec!["a".into()]));
        assert_eq!(batches.next_batch().unwrap(), None);
        assert_eq!(batches.consumed(), 2);
    }

    #[test]
    fn line_batches_resume_from_offset() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("t.jsonl");
        std::fs::write(&path, "a\nb\nc\n").unwrap();

        let mut batches = LineBatches::open(&path, 2).unwrap();
        assert_eq!(
            batches.next_batch().unwrap(),
            Some(vec!["b".into(), "c".into()])
        );
        assert_eq!(batches.next_batch().unwrap(), None);
        assert_eq!(batches.consumed(), 6);
    }

    #[test]
    fn rejects_missing_or_seconds_only_metadata() {
        assert!(!has_strong_file_stamp(0, 1));
        assert!(!has_strong_file_stamp(1_000_000_000, 1));
        assert!(!has_strong_file_stamp(1_000_000_001, 0));
    }

    #[test]
    fn accepts_subsecond_change_time_with_identity() {
        assert!(has_strong_file_stamp(1_000_000_001, 42));
    }

    #[test]
    fn incremental_read_requires_strong_same_file_growth() {
        let previous = FileVersion {
            len: 100,
            modified_nanos: 1,
            changed_nanos: 1_000_000_001,
            identity: 42,
        };
        let grown = FileVersion {
            len: 120,
            modified_nanos: 2,
            changed_nanos: 1_000_000_002,
            identity: 42,
        };
        assert!(can_incrementally_read(previous, grown));

        let same_length = FileVersion { len: 100, ..grown };
        assert!(!can_incrementally_read(previous, same_length));

        let truncated = FileVersion { len: 80, ..grown };
        assert!(!can_incrementally_read(previous, truncated));

        let weak = FileVersion {
            changed_nanos: 2_000_000_000,
            ..grown
        };
        assert!(!can_incrementally_read(previous, weak));
    }

    #[test]
    fn file_version_reads_shared_metadata_shape() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("synthetic.jsonl");
        std::fs::write(&path, b"one\ntwo\n").unwrap();

        let version = FileVersion::read(&path).unwrap();

        assert_eq!(version.len, 8);
        assert!(version.modified_nanos > 0);
        #[cfg(unix)]
        assert!(version.identity > 0);
    }

    #[test]
    fn extended_prefix_hash_matches_full_hash_across_unaligned_splits() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("growing.jsonl");
        let bytes: Vec<u8> = (0..200_003u32).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let len = bytes.len() as u64;

        let full = hash_file_prefix(&path, len).unwrap();
        for split in [0, 1, 7, 9, 65_541, len - 3, len] {
            let prefix = hash_file_prefix(&path, split).unwrap();
            let extended = super::extend_prefix_snapshot(&path, split, len, prefix).unwrap();
            assert_eq!(extended, full, "split at {split}");
        }
    }

    /// A cold build hashes the bytes as it reads them. The snapshot must be
    /// the one a separate read of the same prefix gives, or the next
    /// validation would reject the entry.
    #[test]
    fn cold_build_snapshot_matches_a_separate_prefix_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("single-pass.jsonl");
        let mut content = String::new();
        for i in 0..5000 {
            content.push_str(&format!(
                "{{\"line\":{i},\"pad\":\"{}\"}}\n",
                "x".repeat(i % 97)
            ));
            if i % 50 == 0 {
                content.push_str("\n   \r\n");
            }
        }
        // A last line with no newline is not consumed and not hashed.
        content.push_str("{\"partial\":");
        std::fs::write(&path, &content).unwrap();

        let (lines, offset, prefix) = build_with_prefix_snapshot(
            path.as_path(),
            |lines| lines.len(),
            |count, lines| count + lines.len(),
        )
        .unwrap();
        assert_eq!(lines, 5000);
        assert_eq!(offset as usize, content.len() - "{\"partial\":".len());
        assert_eq!(
            prefix,
            Some(hash_file_prefix(path.as_path(), offset).unwrap())
        );
    }

    #[test]
    fn prefix_hash_detects_a_single_changed_byte() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rewritten.jsonl");
        let mut bytes = vec![b'a'; 10_000];
        std::fs::write(&path, &bytes).unwrap();
        let before = hash_file_prefix(&path, 10_000).unwrap();

        for index in [0, 5, 4_099, 9_999] {
            bytes[index] = b'b';
            std::fs::write(&path, &bytes).unwrap();
            assert_ne!(
                hash_file_prefix(&path, 10_000).unwrap().hash,
                before.hash,
                "byte {index}"
            );
            bytes[index] = b'a';
        }
    }

    #[test]
    fn large_prefix_guard_validation_reads_bounded_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large.jsonl");
        let len = super::EXACT_PREFIX_VERIFY_LIMIT + 256 * 1024;
        std::fs::write(&path, vec![b'x'; len as usize]).unwrap();

        let snapshot = hash_file_prefix(&path, len).unwrap();
        let first_check = Instant::now();
        let validation = validate_cached_prefix(
            &path,
            snapshot,
            next_full_verify_offset(len),
            first_check,
            first_check + Duration::from_secs(1),
        )
        .unwrap();

        assert_eq!(validation.kind, super::PrefixValidationKind::Guard);
        assert!(validation.bytes_read <= super::PREFIX_GUARD_BYTES * 2);
        assert!(validation.bytes_read < len);
    }

    fn refresh_line_count(
        previous: Option<super::IncrementalEntry<usize>>,
        path: &std::path::Path,
        now: Instant,
    ) -> Option<super::IncrementalEntry<usize>> {
        let stamp = FileVersion::read(path).ok()?;
        super::refresh_incremental_entry(
            previous,
            path,
            stamp,
            now,
            |lines| lines.len(),
            |count, lines| count + lines.len(),
        )
    }

    #[test]
    fn a_stored_entry_answers_for_the_same_file_and_folds_what_it_gained() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("lines.jsonl");
        std::fs::write(&path, b"a\nb\n").unwrap();
        let t0 = Instant::now();
        let entry = refresh_line_count(None, &path, t0).unwrap();
        let Some(stored) = entry.to_stored(|count| *count) else {
            assert!(!entry.stamp.supports_unchanged_fast_path());
            return;
        };
        let text = serde_json::to_string(&stored).unwrap();
        let later = |text: &str| {
            let stored: super::StoredEntry<usize> = serde_json::from_str(text).unwrap();
            // A value no read of the file gives, to see whether it was read.
            super::IncrementalEntry::from_stored(stored, |count| count + 100, t0)
        };

        // Same file: the stored value, with no read.
        let entry = refresh_line_count(Some(later(&text)), &path, t0).unwrap();
        assert_eq!(entry.value, 102);

        // Grown file: the stored value plus the new lines.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"c\n").unwrap();
        drop(file);
        let entry = refresh_line_count(Some(later(&text)), &path, t0).unwrap();
        assert_eq!(entry.value, 103);
        assert_eq!(entry.offset, 6);

        // Same size, other bytes: read again from the start.
        std::fs::write(&path, b"x\ny\nz\n").unwrap();
        let entry = refresh_line_count(Some(later(&text)), &path, t0).unwrap();
        assert_eq!(entry.value, 3);
    }

    #[test]
    fn incremental_entry_builds_reuses_folds_and_reparses() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("lines.jsonl");
        std::fs::write(&path, b"a\nb\npartial").unwrap();
        let t0 = Instant::now();

        // Full build ignores the incomplete trailing line.
        let entry = refresh_line_count(None, &path, t0).unwrap();
        assert_eq!(entry.value, 2);
        assert_eq!(entry.offset, 4);
        assert_eq!(entry.last_access, t0);
        assert_eq!(entry.last_full_validation_at, t0);

        // Unchanged file inside the interval: same value, only last_access moves.
        let t1 = t0 + Duration::from_secs(1);
        let entry = refresh_line_count(Some(entry), &path, t1).unwrap();
        assert_eq!(entry.value, 2);
        assert_eq!(entry.last_access, t1);
        if entry.stamp.supports_unchanged_fast_path() {
            assert_eq!(entry.last_full_validation_at, t0);
        }

        // Append completes the partial line and adds one more: fold only the delta.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"\nc\n").unwrap();
        drop(file);
        let t2 = t0 + Duration::from_secs(2);
        let entry = refresh_line_count(Some(entry), &path, t2).unwrap();
        assert_eq!(entry.value, 4);
        assert_eq!(entry.offset, std::fs::metadata(&path).unwrap().len());

        // Shrinking rewrite falls back to a full rebuild.
        std::fs::write(&path, b"x\n").unwrap();
        let entry = refresh_line_count(Some(entry), &path, t2).unwrap();
        assert_eq!(entry.value, 1);
        assert_eq!(entry.offset, 2);

        // A missing file yields no entry.
        let missing = temp.path().join("missing.jsonl");
        assert!(super::refresh_incremental_entry(
            Some(entry),
            &missing,
            FileVersion {
                len: 0,
                modified_nanos: 0,
                changed_nanos: 0,
                identity: 0,
            },
            t2,
            |lines| lines.len(),
            |count, lines| count + lines.len(),
        )
        .is_none());
    }
}
