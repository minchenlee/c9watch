//! A Codex rollout file, plain or compressed.
//!
//! Codex writes the records of a thread to
//! `rollout-<time>-<thread id>.jsonl`. With its
//! `local_thread_store_compression` feature on, a background job replaces
//! each rollout that was not written for seven days with
//! `rollout-<time>-<thread id>.jsonl.zst`: the same bytes as one zstd
//! frame, with the same modification time. Resuming the thread turns it
//! back into the plain file. Either way the new file is complete before
//! the old one is removed, so for a moment (or after a crash) both are
//! there, and the plain one is the one that counts
//! (`codex-rs/rollout/src/compression.rs`, main, read on 2026-12-24).
//!
//! What reads past sessions (History, Cost, search, a conversation, the
//! activity timeline, the review card) takes both forms from here. What
//! watches live sessions looks for the plain file only
//! (`codex::is_rollout_file_name`): a compressed one has been quiet for a
//! week. Nothing here writes a file.

use super::cache::open_regular as open_regular_file;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

const PLAIN_SUFFIX: &str = ".jsonl";
const COMPRESSED_SUFFIX: &str = ".zst";

/// The most bytes a zstd frame header has (`ZSTD_FRAMEHEADERSIZE_MAX`).
const FRAME_HEADER_BYTES: u64 = 18;

fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(OsStr::to_str)
}

/// The name a rollout has in its plain form, from its name in either form:
/// `x.jsonl` for `x.jsonl` and `x.jsonl.zst`. `None` for any other file.
pub(crate) fn plain_name(name: &str) -> Option<&str> {
    let plain = name.strip_suffix(COMPRESSED_SUFFIX).unwrap_or(name);
    plain.ends_with(PLAIN_SUFFIX).then_some(plain)
}

/// Whether `path` names a rollout in its compressed form.
pub(crate) fn is_compressed(path: &Path) -> bool {
    file_name(path).is_some_and(|name| plain_name(name).is_some_and(|plain| plain != name))
}

/// The path that the rollout at `path` has in its other form.
pub(crate) fn other_form(path: &Path) -> Option<PathBuf> {
    let name = file_name(path)?;
    let plain = plain_name(name)?;
    Some(if plain == name {
        path.with_file_name(format!("{name}{COMPRESSED_SUFFIX}"))
    } else {
        path.with_file_name(plain)
    })
}

/// Takes the compressed form of a rollout out of `paths` when its plain
/// form is there too, as Codex does.
pub(crate) fn keep_one_form(paths: &mut Vec<PathBuf>) {
    if !paths.iter().any(|path| is_compressed(path)) {
        return;
    }
    let plain: HashSet<PathBuf> = paths
        .iter()
        .filter(|path| !is_compressed(path))
        .cloned()
        .collect();
    paths.retain(|path| {
        !is_compressed(path) || other_form(path).is_none_or(|other| !plain.contains(&other))
    });
}

/// The records of a rollout from its first byte, whatever its form.
pub(crate) enum RolloutReader {
    Plain(File),
    Compressed(Box<zstd::stream::read::Decoder<'static, BufReader<File>>>),
}

impl RolloutReader {
    fn new(file: File, path: &Path) -> io::Result<Self> {
        if is_compressed(path) {
            Ok(Self::Compressed(Box::new(
                zstd::stream::read::Decoder::new(file)?,
            )))
        } else {
            Ok(Self::Plain(file))
        }
    }
}

impl Read for RolloutReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(file) => file.read(buffer),
            Self::Compressed(decoder) => decoder.read(buffer),
        }
    }
}

/// Opens the rollout listed as `path`. When Codex has switched it to its
/// other form since it was listed, that one is opened: the bytes are the
/// same. A compressed file that is cut or damaged gives an error where the
/// damage starts, after what comes before it.
pub(crate) fn open(path: &Path) -> io::Result<RolloutReader> {
    open_with(path, |path| File::open(path))
}

/// [`open`] for a regular file only, not through a link
/// (`cache::open_regular`).
pub(crate) fn open_regular(path: &Path) -> io::Result<RolloutReader> {
    open_with(path, open_regular_file)
}

fn open_with(path: &Path, open: impl Fn(&Path) -> io::Result<File>) -> io::Result<RolloutReader> {
    let error = match open(path) {
        Ok(file) => return RolloutReader::new(file, path),
        Err(error) => error,
    };
    if error.kind() == io::ErrorKind::NotFound {
        if let Some(other) = other_form(path) {
            if let Ok(file) = open(&other) {
                return RolloutReader::new(file, &other);
            }
        }
    }
    Err(error)
}

/// How many bytes [`open`] gives for `path`, to show how far a read is. A
/// compressed file says so in its first bytes; the file's own size when it
/// does not, 0 when there is no such file.
pub(crate) fn content_len(path: &Path) -> u64 {
    let Ok(file) = File::open(path) else {
        return 0;
    };
    let file_len = file.metadata().map_or(0, |metadata| metadata.len());
    if !is_compressed(path) {
        return file_len;
    }
    let mut header = Vec::new();
    match file.take(FRAME_HEADER_BYTES).read_to_end(&mut header) {
        Ok(_) => zstd::zstd_safe::get_frame_content_size(&header)
            .ok()
            .flatten()
            .unwrap_or(file_len),
        Err(_) => file_len,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Replaces the plain rollout at `path` with its compressed
    /// form as Codex does (level 3, size in the header, same modification
    /// time) and returns the new path.
    pub(crate) fn compress_for_test(path: &Path) -> PathBuf {
        let compressed = other_form(path).expect("a plain rollout");
        let bytes = std::fs::read(path).unwrap();
        let modified = std::fs::metadata(path).unwrap().modified().unwrap();
        let mut encoder =
            zstd::stream::write::Encoder::new(File::create(&compressed).unwrap(), 3).unwrap();
        encoder
            .set_pledged_src_size(Some(bytes.len() as u64))
            .unwrap();
        io::copy(&mut bytes.as_slice(), &mut encoder).unwrap();
        encoder.finish().unwrap().set_modified(modified).unwrap();
        std::fs::remove_file(path).unwrap();
        compressed
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::compress_for_test;
    use super::*;

    const NAME: &str = "rollout-2026-12-01T10-00-00-00000000-0000-7000-8000-00000000aaaa.jsonl";

    fn read_all(path: &Path) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        open(path)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Text with enough lines for several zstd blocks (128 KB each).
    fn many_lines() -> Vec<u8> {
        (0..20_000)
            .flat_map(|n| format!("{{\"n\":{n},\"text\":\"line {}\"}}\n", n * 7919).into_bytes())
            .collect()
    }

    #[test]
    fn the_two_names_of_one_rollout() {
        let compressed = format!("{NAME}.zst");
        assert_eq!(plain_name(NAME), Some(NAME));
        assert_eq!(plain_name(&compressed), Some(NAME));
        for other in ["notes.zst", "a.json", "a.jsonl.gz", "a.jsonl.zst.tmp", ""] {
            assert_eq!(plain_name(other), None, "{other}");
        }
        let (plain, compressed) = (Path::new("/s").join(NAME), Path::new("/s").join(compressed));
        assert!(!is_compressed(&plain));
        assert!(is_compressed(&compressed));
        assert!(!is_compressed(Path::new("/s/notes.zst")));
        assert_eq!(other_form(&plain), Some(compressed.clone()));
        assert_eq!(other_form(&compressed), Some(plain));
        assert_eq!(other_form(Path::new("/s/notes.txt")), None);
    }

    #[test]
    fn a_compressed_file_counts_only_without_its_plain_one() {
        let path = |name: &str| PathBuf::from("/s").join(name);
        let mut paths = vec![
            path("a.jsonl"),
            path("a.jsonl.zst"),
            path("b.jsonl.zst"),
            path("c.jsonl"),
            PathBuf::from("/other/c.jsonl.zst"),
        ];
        keep_one_form(&mut paths);
        assert_eq!(
            paths,
            [
                path("a.jsonl"),
                path("b.jsonl.zst"),
                path("c.jsonl"),
                PathBuf::from("/other/c.jsonl.zst"),
            ]
        );
    }

    #[test]
    fn both_forms_give_the_same_bytes_and_length() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join(NAME);
        for bytes in [many_lines(), b"{}\n".to_vec(), Vec::new()] {
            std::fs::write(&plain, &bytes).unwrap();
            assert_eq!(read_all(&plain).unwrap(), bytes);
            assert_eq!(content_len(&plain), bytes.len() as u64);

            let compressed = compress_for_test(&plain);
            assert_eq!(read_all(&compressed).unwrap(), bytes);
            assert_eq!(content_len(&compressed), bytes.len() as u64);
            std::fs::remove_file(compressed).unwrap();
        }
        assert_eq!(content_len(&plain), 0);
    }

    /// Codex switches a rollout between listing and opening it.
    #[test]
    fn a_rollout_that_was_switched_after_it_was_listed_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join(NAME);
        std::fs::write(&plain, "{}\n").unwrap();
        let compressed = compress_for_test(&plain);
        assert_eq!(read_all(&plain).unwrap(), b"{}\n");
        let mut bytes = Vec::new();
        let mut reader = open_regular(&plain).unwrap();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"{}\n");

        std::fs::remove_file(&compressed).unwrap();
        std::fs::write(&plain, "{}\n{}\n").unwrap();
        assert_eq!(read_all(&compressed).unwrap(), b"{}\n{}\n");

        std::fs::remove_file(&plain).unwrap();
        let error = open(&plain).map(|_| ()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_refused_in_both_forms() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join(NAME);
        std::fs::write(&plain, "{}\n").unwrap();
        let compressed = compress_for_test(&plain);
        let link = dir.path().join("link.jsonl.zst");
        std::os::unix::fs::symlink(&compressed, &link).unwrap();
        assert!(open(&link).is_ok());
        assert!(open_regular(&link).is_err());
        // The link under the other name is refused too.
        assert!(open_regular(&dir.path().join("link.jsonl")).is_err());
    }

    /// A cut or damaged file is an error, never a short but complete read.
    #[test]
    fn a_damaged_file_gives_what_comes_before_the_damage_and_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join(NAME);
        let bytes = many_lines();
        std::fs::write(&plain, &bytes).unwrap();
        let compressed = compress_for_test(&plain);
        let packed = std::fs::read(&compressed).unwrap();

        std::fs::write(&compressed, &packed[..packed.len() * 2 / 3]).unwrap();
        let mut read = Vec::new();
        let mut reader = open(&compressed).unwrap();
        assert!(reader.read_to_end(&mut read).is_err());
        assert!(!read.is_empty() && read.len() < bytes.len());
        assert!(bytes.starts_with(&read));

        std::fs::write(&compressed, "not zstd at all, but long enough\n").unwrap();
        assert!(read_all(&compressed).is_err());
        assert_eq!(
            content_len(&compressed),
            std::fs::metadata(&compressed).unwrap().len()
        );
    }
}
