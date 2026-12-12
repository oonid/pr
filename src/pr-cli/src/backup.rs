use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::commands_extra::{
    force_remove_dir_all, rewrite_l2s_targets, rootfs_spellings, walk_symlinks,
};
use crate::install::unpack_entry;
use crate::install_marker::{symlink_refusal, ContainerLock, InstallMarker};
use crate::oci::{decompressed_reader, link_inside_root, sanitize_layer_path};
use crate::shared::is_valid_container_name;

pub struct BackupDirs {
    pub staging: PathBuf,
    pub plugins: PathBuf,
    pub legacy: PathBuf,
    pub containers: PathBuf,
}

enum Output {
    Plain(fs::File),
    Gz(flate2::write::GzEncoder<fs::File>),
    Xz(xz2::write::XzEncoder<fs::File>),
}

impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Output::Plain(w) => w.write(buf),
            Output::Gz(w) => w.write(buf),
            Output::Xz(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Output::Plain(w) => w.flush(),
            Output::Gz(w) => w.flush(),
            Output::Xz(w) => w.flush(),
        }
    }
}

impl Output {
    fn create(path: &Path) -> std::io::Result<Self> {
        let name = path.to_string_lossy().to_ascii_lowercase();
        let unsupported = [
            ".bz2", ".tbz", ".tbz2", ".zst", ".tzst", ".lz4", ".lz", ".lzma", ".z",
        ];
        if unsupported.iter().any(|suffix| name.ends_with(suffix)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "unsupported compression; use .tar, .tar.gz or .tar.xz",
            ));
        }
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        Ok(if name.ends_with(".gz") || name.ends_with(".tgz") {
            Output::Gz(flate2::write::GzEncoder::new(
                file,
                flate2::Compression::default(),
            ))
        } else if name.ends_with(".xz") || name.ends_with(".txz") {
            Output::Xz(xz2::write::XzEncoder::new(file, 6))
        } else {
            Output::Plain(file)
        })
    }

    fn finish(self) -> std::io::Result<()> {
        let file = match self {
            Output::Plain(f) => f,
            Output::Gz(w) => w.finish()?,
            Output::Xz(w) => w.finish()?,
        };
        file.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_tree_skips_a_file_that_vanished() {
        let missing = std::env::temp_dir().join(format!(
            "pr-cli-backup-vanished-{}-does-not-exist",
            std::process::id()
        ));
        let mut builder = tar::Builder::new(Vec::new());
        let mut skipped = 0;
        assert_eq!(
            append_tree(&mut builder, &missing, Path::new("x"), &mut skipped),
            Ok(())
        );
        assert_eq!(skipped, 1);
        let bytes = builder.into_inner().expect("finish");
        assert!(bytes.iter().all(|b| *b == 0));
    }

    fn unique_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pr-cli-backup-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ))
    }

    #[test]
    fn l2s_root_finds_where_a_link_was_made() {
        let root = unique_dir("l2s-root");
        for dir in [".l2s", "usr/bin", "a"] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        for data in [
            ".l2s/.l2s.real0001.0002",
            ".l2s/real0001.0002",
            ".l2s/other.0002",
            "usr/bin/.l2s.tool0001.0002",
            "a/.l2s.x0001.0002",
        ] {
            fs::write(root.join(data), b"data").expect("write data");
        }
        let store = root.join(".l2s");
        let bin = root.join("usr/bin");
        let found = |dir: &Path, name: &str, target: &str| {
            l2s_root(&root, dir, OsStr::new(name), Path::new(target))
        };

        let old = Some(PathBuf::from("/old/box"));
        assert_eq!(
            found(&store, ".l2s.real0001", "/old/box/.l2s/.l2s.real0001.0002"),
            old
        );
        assert_eq!(
            found(&bin, ".l2s.tool0001", "/old/box/usr/bin/.l2s.tool0001.0002"),
            old
        );
        assert_eq!(
            found(&store, "real0001", "/old/box/.l2s/real0001.0002"),
            None
        );
        assert_eq!(
            found(&store, ".l2s.real0001", "/old/box/.l2s/other.0002"),
            None
        );
        assert_eq!(
            found(&store, ".l2s.gone0001", "/old/box/.l2s/.l2s.gone0001.0002"),
            None
        );
        assert_eq!(
            found(&root.join("a"), ".l2s.x0001", "z/a/.l2s.x0001.0002"),
            None
        );
        assert_eq!(
            found(&bin, ".l2s.tool0001", "/old/box/sbin/.l2s.tool0001.0002"),
            None
        );
        assert_eq!(
            found(&store, ".l2s.real0001", "/.l2s/.l2s.real0001.0002"),
            None
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn archived_roots_names_both_spellings_and_skips_the_destination() {
        let root = unique_dir("archived-roots");
        let store = root.join(".l2s");
        fs::create_dir_all(&store).expect("create store");
        let old = Path::new("/data/user/0/other.pkg/files/usr/var/lib/pr/installed-rootfs/box");
        let destination =
            Path::new("/data/data/id.or.oo.pr/files/usr/var/lib/pr/installed-rootfs/box");
        for (name, from) in [(".l2s.a0001", old), (".l2s.b0001", destination)] {
            fs::write(store.join(format!("{}.0002", name)), b"data").expect("write data");
            std::os::unix::fs::symlink(
                from.join(".l2s").join(format!("{}.0002", name)),
                store.join(name),
            )
            .expect("symlink");
        }

        let roots = archived_roots(&root, destination).expect("roots");

        assert_eq!(
            roots,
            [
                old.to_path_buf(),
                PathBuf::from("/data/data/other.pkg/files/usr/var/lib/pr/installed-rootfs/box")
            ]
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn move_into_place_releases_every_name_before_deleting_the_old_copies() {
        let base = std::env::temp_dir().join(format!(
            "pr-cli-backup-move-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        let dirs = BackupDirs {
            staging: base.join("staging"),
            plugins: base.join("plugins"),
            legacy: base.join("legacy"),
            containers: base.join("containers"),
        };
        let mut staged = BTreeMap::new();
        for name in ["a", "b"] {
            fs::create_dir_all(dirs.containers.join(name).join("rootfs/old")).expect("current");
            let staging = dirs.staging.join(format!("oci-{}", name));
            fs::create_dir_all(staging.join("rootfs/new")).expect("staged");
            staged.insert(
                (Kind::Oci, name.to_string()),
                Staged {
                    root: staging.join("rootfs"),
                    staging,
                },
            );
        }

        let mut replaced = Vec::new();

        let restored = move_into_place(&dirs, &mut staged, &[], &mut replaced).expect("move");

        assert_eq!(restored, ["a", "b"]);
        let olds: Vec<PathBuf> = ["a", "b"]
            .iter()
            .map(|name| dirs.staging.join(format!("oci-{}.old", name)))
            .collect();
        assert_eq!(replaced, olds);
        for (name, old) in ["a", "b"].iter().zip(&olds) {
            assert!(dirs.containers.join(name).join("rootfs/new").is_dir());
            assert!(!crate::install_marker::has_marker(&dirs.containers, name));
            assert!(old.join("rootfs/old").is_dir());
        }
        let _ = fs::remove_dir_all(base);
    }

    const LOG: &str = "containers/box/rootfs/var/log/x";

    fn changed_message(name: &str) -> String {
        format!(
            "{} changed while it was being backed up; stop what is using the container and try again",
            name
        )
    }

    fn write_log(file: &Path) {
        fs::write(file, vec![b'a'; 700]).expect("write log");
    }

    fn append_after_stat(
        label: &str,
        create: impl FnOnce(&Path),
        change: impl FnOnce(&Path),
    ) -> Result<(), String> {
        let root = unique_dir(label);
        fs::create_dir_all(&root).expect("create root");
        let file = root.join("log");
        create(&file);
        let meta = fs::symlink_metadata(&file).expect("stat");
        change(&file);
        let mut builder = tar::Builder::new(Vec::new());
        let result =
            append_file(&mut builder, &file, Path::new(LOG), &meta).map_err(|e| e.to_string());
        let _ = fs::remove_dir_all(&root);
        result
    }

    #[test]
    fn a_file_that_grows_during_backup_fails_the_backup() {
        let result = append_after_stat("grows", write_log, |file| {
            let mut log = fs::OpenOptions::new()
                .append(true)
                .open(file)
                .expect("open log");
            log.write_all(b"more").expect("grow log");
        });
        assert_eq!(result, Err(changed_message(LOG)));

        let root = unique_dir("grows-proc");
        fs::create_dir_all(&root).expect("create root");
        let output = root.join("out.tar");
        let status = PathBuf::from("/proc/self/status");
        let result = write_backup(&output, &[(PathBuf::from("status"), status.clone())]);
        assert_eq!(result, Err(changed_message("status")));
        assert!(!output.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_that_shrinks_during_backup_fails_the_backup() {
        for size in [0, 699] {
            let result = append_after_stat("shrinks", write_log, |file| {
                fs::OpenOptions::new()
                    .write(true)
                    .open(file)
                    .expect("open log")
                    .set_len(size)
                    .expect("shrink log");
            });
            assert_eq!(result, Err(changed_message(LOG)), "{}", size);
        }

        let sparse = |file: &Path| {
            let log = fs::File::create(file).expect("create log");
            log.write_all_at(b"x", 0).expect("write log");
            log.set_len(64 * 4096).expect("size log");
        };
        let result = append_after_stat("shrinks-sparse", sparse, |file| {
            fs::OpenOptions::new()
                .write(true)
                .open(file)
                .expect("open log")
                .set_len(2 * 4096)
                .expect("shrink log");
        });
        assert_eq!(result, Err(changed_message(LOG)));

        let root = unique_dir("shrinks-read");
        fs::create_dir_all(&root).expect("create root");
        let file = root.join("log");
        write_log(&file);
        let opened = fs::File::open(&file).expect("open log");
        let mut regions = Regions {
            file: &opened,
            name: Path::new(LOG),
            left: VecDeque::from([(0, 1000)]),
        };
        let result = std::io::copy(&mut regions, &mut std::io::sink()).map_err(|e| e.to_string());
        assert_eq!(result, Err(changed_message(LOG)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_replaced_by_a_symlink_during_backup_fails_the_backup() {
        let result = append_after_stat("replaced", write_log, |file| {
            fs::remove_file(file).expect("remove log");
            std::os::unix::fs::symlink("/etc/hostname", file).expect("symlink log");
        });
        assert_eq!(result, Err(changed_message(LOG)));
    }

    #[test]
    fn a_file_removed_after_the_stat_is_not_found() {
        let root = unique_dir("removed");
        fs::create_dir_all(&root).expect("create root");
        let file = root.join("log");
        write_log(&file);
        let meta = fs::symlink_metadata(&file).expect("stat");
        fs::remove_file(&file).expect("remove log");
        let mut builder = tar::Builder::new(Vec::new());

        let result = append_file(&mut builder, &file, Path::new(LOG), &meta);

        assert_eq!(
            result.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::NotFound)
        );
        let _ = fs::remove_dir_all(root);
    }

    const HOLE: libc::c_int = libc::SEEK_HOLE;
    const DATA: libc::c_int = libc::SEEK_DATA;

    fn walk(size: u64, blocks: u64, answers: &[(u64, libc::c_int, Result<u64, i32>)]) -> Layout {
        layout(size, blocks, |offset, whence| {
            answers
                .iter()
                .find(|answer| answer.0 == offset && answer.1 == whence)
                .map_or(Err(libc::ENXIO), |answer| answer.2)
        })
    }

    #[test]
    fn a_file_with_no_blocks_is_sparse_only_when_it_has_no_data() {
        assert_eq!(
            walk(4096, 0, &[(0, DATA, Err(libc::ENXIO))]),
            Layout::Sparse(vec![(4096, 0)])
        );
        assert_eq!(
            walk(4096, 0, &[(0, HOLE, Ok(4096)), (0, DATA, Ok(0))]),
            Layout::Dense
        );
        assert_eq!(
            walk(8192, 0, &[(0, HOLE, Ok(4096)), (0, DATA, Ok(0))]),
            Layout::Sparse(vec![(0, 4096), (8192, 0)])
        );
        assert_eq!(walk(4096, 0, &[(0, DATA, Err(libc::EIO))]), Layout::Dense);
        assert_eq!(walk(0, 0, &[]), Layout::Dense);
    }

    #[test]
    fn seek_errors_make_the_file_dense_or_changed() {
        let starts_with_a_hole = [(0, HOLE, Ok(0)), (0, DATA, Ok(4096))];
        let with = |more: &[(u64, libc::c_int, Result<u64, i32>)]| {
            let answers: Vec<_> = starts_with_a_hole.iter().chain(more).copied().collect();
            walk(16384, 8, &answers)
        };
        assert_eq!(
            with(&[(4096, HOLE, Ok(8192))]),
            Layout::Sparse(vec![(4096, 4096), (16384, 0)])
        );
        assert_eq!(walk(16384, 8, &[(0, HOLE, Err(libc::EIO))]), Layout::Dense);
        assert_eq!(
            with(&[(4096, HOLE, Ok(8192)), (8192, DATA, Err(libc::EIO))]),
            Layout::Dense
        );
        assert_eq!(with(&[(4096, HOLE, Err(libc::EIO))]), Layout::Dense);
        assert_eq!(with(&[(4096, HOLE, Err(libc::ENXIO))]), Layout::Changed);
        assert_eq!(with(&[(4096, HOLE, Ok(4096))]), Layout::Changed);
        assert_eq!(with(&[(4096, HOLE, Ok(4000))]), Layout::Changed);
    }

    #[test]
    fn a_seek_that_goes_backwards_means_the_file_changed() {
        assert_eq!(
            walk(
                16384,
                8,
                &[
                    (0, HOLE, Ok(0)),
                    (0, DATA, Ok(4096)),
                    (4096, HOLE, Ok(8192)),
                    (8192, DATA, Ok(4096)),
                ]
            ),
            Layout::Changed
        );
    }

    #[test]
    fn other_errors_name_the_file_being_archived() {
        let root = unique_dir("other-error");
        fs::create_dir_all(&root).expect("create root");
        let file = root.join("file");
        fs::write(&file, b"data").expect("write file");
        let mut builder = tar::Builder::new(Vec::new());
        let mut skipped = 0;

        let err = append_tree(&mut builder, &file, Path::new("../x"), &mut skipped)
            .expect_err("must fail");

        assert!(
            err.starts_with(&format!("archive {}: ", file.display())),
            "{}",
            err
        );
        assert_eq!(skipped, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_member_that_vanished_is_counted() {
        let root = unique_dir("vanished-member");
        fs::create_dir_all(root.join("tree")).expect("create tree");
        fs::write(root.join("tree/file"), b"data").expect("write file");
        let output = root.join("out.tar");

        let skipped = write_backup(
            &output,
            &[
                (PathBuf::from("a"), root.join("gone")),
                (PathBuf::from("b"), root.join("tree")),
                (PathBuf::from("c"), root.join("also-gone")),
            ],
        );

        assert_eq!(skipped, Ok(2));
        let _ = fs::remove_dir_all(root);
    }

    fn old_append_tree<W: Write>(builder: &mut tar::Builder<W>, source: &Path, name: &Path) {
        let meta = fs::symlink_metadata(source).expect("stat");
        if meta.file_type().is_symlink() {
            let target = fs::read_link(source).expect("read link");
            let mut header = tar::Header::new_gnu();
            header.set_metadata(&meta);
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder
                .append_link(&mut header, name, &target)
                .expect("append link");
        } else if meta.is_dir() {
            let mut children: Vec<_> = fs::read_dir(source)
                .expect("read dir")
                .map(|entry| entry.expect("entry").file_name())
                .collect();
            children.sort();
            builder.append_dir(name, source).expect("append dir");
            for child in children {
                old_append_tree(builder, &source.join(&child), &name.join(&child));
            }
        } else if meta.is_file() {
            builder
                .append_path_with_name(source, name)
                .expect("append file");
        }
    }

    fn idle_tree(root: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let long_dir = "d".repeat(120);
        for dir in ["bin", "etc/deep/er", "var/log", long_dir.as_str()] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        fs::write(root.join("etc/empty"), b"").expect("write empty");
        fs::write(root.join("etc/hostname"), b"box\n").expect("write hostname");
        fs::write(root.join("etc/deep/er/block"), vec![7u8; 512]).expect("write block");
        fs::write(root.join("bin/tool"), vec![0x7f; 1500]).expect("write tool");
        fs::set_permissions(root.join("bin/tool"), fs::Permissions::from_mode(0o755))
            .expect("chmod tool");
        fs::hard_link(root.join("bin/tool"), root.join("bin/tool2")).expect("hard link");
        std::os::unix::fs::symlink("../etc/hostname", root.join("bin/host")).expect("symlink");
        std::os::unix::fs::symlink("t".repeat(150), root.join("bin/far")).expect("long symlink");
        fs::write(root.join(&long_dir).join("f".repeat(150)), b"long").expect("write long");
        let sparse = fs::File::create(root.join("var/log/lastlog")).expect("create sparse");
        sparse.set_len(64 * 4096).expect("size sparse");
        for block in (1..62).step_by(2) {
            sparse
                .write_all_at(b"x", block * 4096)
                .expect("write sparse");
        }
        let head = fs::File::create(root.join("var/log/head")).expect("create head");
        head.write_all_at(b"head", 0).expect("write head");
        head.set_len(16 * 4096).expect("size head");
        let varied: Vec<u8> = (0..20000u32).map(|i| (i % 251) as u8).collect();
        fs::write(root.join("bin/large"), varied).expect("write large");
        fs::File::create(root.join("var/log/hole"))
            .expect("create hole")
            .set_len(1 << 20)
            .expect("size hole");
        let fifo = std::ffi::CString::new(root.join("var/log/fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    }

    #[test]
    fn an_idle_backup_is_unchanged() {
        let root = unique_dir("idle");
        let tree = root.join("tree");
        idle_tree(&tree);
        let members = [
            (PathBuf::from("installed-rootfs/box"), tree.clone()),
            (PathBuf::from("pr/box.sh"), tree.join("etc/hostname")),
        ];
        let mut old = tar::Builder::new(Vec::new());
        old.follow_symlinks(false);
        for (name, source) in &members {
            old_append_tree(&mut old, source, name);
        }
        let old = old.into_inner().expect("finish old");
        let output = root.join("new.tar");

        assert_eq!(write_backup(&output, &members), Ok(0));

        assert!(fs::read(&output).expect("read new") == old);
        let sparse: Vec<bool> = tar::Archive::new(&old[..])
            .entries()
            .expect("entries")
            .filter_map(|entry| {
                let entry = entry.expect("entry");
                let header = entry.header();
                header
                    .entry_type()
                    .is_gnu_sparse()
                    .then(|| header.as_gnu().expect("gnu").is_extended())
            })
            .collect();
        assert_eq!(sparse, [false, false, true]);
        let _ = fs::remove_dir_all(root);
    }
}

pub fn write_backup(output: &Path, members: &[(PathBuf, PathBuf)]) -> Result<usize, String> {
    let out = Output::create(output).map_err(|e| format!("create {}: {}", output.display(), e))?;
    let result = (|| {
        let mut builder = tar::Builder::new(out);
        builder.follow_symlinks(false);
        let mut skipped = 0;
        for (name, source) in members {
            append_tree(&mut builder, source, name, &mut skipped)?;
        }
        builder
            .into_inner()
            .and_then(Output::finish)
            .map_err(|e| format!("write {}: {}", output.display(), e))?;
        Ok(skipped)
    })();
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

fn append_tree<W: Write>(
    builder: &mut tar::Builder<W>,
    source: &Path,
    name: &Path,
    skipped: &mut usize,
) -> Result<(), String> {
    match append_entry(builder, source, name) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            *skipped += 1;
            Ok(())
        }
        Err(e) if e.get_ref().is_some_and(|inner| inner.is::<Changed>()) => Err(e.to_string()),
        Err(e) => Err(format!("archive {}: {}", source.display(), e)),
        Ok(None) => Ok(()),
        Ok(Some(children)) => {
            for child in children {
                append_tree(builder, &source.join(&child), &name.join(&child), skipped)?;
            }
            Ok(())
        }
    }
}

fn append_entry<W: Write>(
    builder: &mut tar::Builder<W>,
    source: &Path,
    name: &Path,
) -> std::io::Result<Option<Vec<std::ffi::OsString>>> {
    let meta = fs::symlink_metadata(source)?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = fs::read_link(source)?;
        let mut header = tar::Header::new_gnu();
        header.set_metadata(&meta);
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        builder.append_link(&mut header, name, &target)?;
    } else if file_type.is_dir() {
        let mut children: Vec<_> = fs::read_dir(source)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<Result<_, _>>()?;
        children.sort();
        builder.append_dir(name, source)?;
        return Ok(Some(children));
    } else if file_type.is_file() {
        append_file(builder, source, name, &meta)?;
    }
    Ok(None)
}

#[derive(Debug)]
struct Changed(PathBuf);

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} changed while it was being backed up; stop what is using the container and try again",
            self.0.display()
        )
    }
}

impl std::error::Error for Changed {}

struct Regions<'a> {
    file: &'a fs::File,
    name: &'a Path,
    left: VecDeque<(u64, u64)>,
}

impl Read for Regions<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while let Some((offset, length)) = self.left.front_mut() {
            if *length == 0 {
                self.left.pop_front();
                continue;
            }
            let want = buf
                .len()
                .min(usize::try_from(*length).unwrap_or(usize::MAX));
            let read = self.file.read_at(&mut buf[..want], *offset)?;
            if read == 0 {
                return Err(std::io::Error::other(Changed(self.name.to_path_buf())));
            }
            *offset += read as u64;
            *length -= read as u64;
            return Ok(read);
        }
        Ok(0)
    }
}

fn seek(file: &fs::File, offset: u64, whence: libc::c_int) -> Result<u64, i32> {
    let offset = i64::try_from(offset).map_err(|_| libc::EOVERFLOW)?;
    u64::try_from(unsafe { libc::lseek64(file.as_raw_fd(), offset, whence) }).map_err(|_| {
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO)
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Layout {
    Dense,
    Sparse(Vec<(u64, u64)>),
    Changed,
}

fn layout(
    size: u64,
    blocks: u64,
    mut seek: impl FnMut(u64, libc::c_int) -> Result<u64, i32>,
) -> Layout {
    if blocks == 0 && size > 0 {
        match seek(0, libc::SEEK_DATA) {
            Err(libc::ENXIO) => return Layout::Sparse(vec![(size, 0)]),
            Err(_) => return Layout::Dense,
            Ok(_) => {}
        }
    }
    if seek(0, libc::SEEK_HOLE).is_err() {
        return Layout::Dense;
    }
    let mut regions = Vec::new();
    let mut start = 0;
    loop {
        let data = match seek(start, libc::SEEK_DATA) {
            Ok(data) if data < start => return Layout::Changed,
            Ok(data) => data,
            Err(libc::ENXIO) => break,
            Err(_) => return Layout::Dense,
        };
        let end = match seek(data, libc::SEEK_HOLE) {
            Ok(end) if end > data => end,
            Ok(_) | Err(libc::ENXIO) => return Layout::Changed,
            Err(_) => return Layout::Dense,
        };
        if data == 0 && end == size {
            return Layout::Dense;
        }
        regions.push((data, end - data));
        start = end;
    }
    regions.push((size, 0));
    Layout::Sparse(regions)
}

fn sparse_header(header: &mut tar::Header, size: u64, regions: &[(u64, u64)]) -> Vec<u8> {
    header.set_entry_type(tar::EntryType::GNUSparse);
    header.set_size(regions.iter().map(|&(_, length)| length).sum());
    let Some(gnu) = header.as_gnu_mut() else {
        return Vec::new();
    };
    gnu.set_real_size(size);
    for (slot, &(offset, length)) in gnu.sparse.iter_mut().zip(regions) {
        slot.set_offset(offset);
        slot.set_length(length);
    }
    let inline = gnu.sparse.len().min(regions.len());
    gnu.set_is_extended(regions.len() > inline);
    let per_block = tar::GnuExtSparseHeader::new().sparse.len();
    let blocks: Vec<&[(u64, u64)]> = regions[inline..].chunks(per_block).collect();
    let mut extended = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let mut ext = tar::GnuExtSparseHeader::new();
        for (slot, &(offset, length)) in ext.sparse.iter_mut().zip(block.iter()) {
            slot.set_offset(offset);
            slot.set_length(length);
        }
        ext.set_is_extended(index + 1 < blocks.len());
        extended.extend_from_slice(ext.as_bytes());
    }
    extended
}

fn append_file<W: Write>(
    builder: &mut tar::Builder<W>,
    source: &Path,
    name: &Path,
    meta: &fs::Metadata,
) -> std::io::Result<()> {
    let changed = || std::io::Error::other(Changed(name.to_path_buf()));
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)
    {
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(changed()),
        opened => opened?,
    };
    let size = meta.len();
    let mut header = tar::Header::new_gnu();
    header.set_metadata(meta);
    let (regions, extended) = match layout(size, meta.blocks(), |offset, whence| {
        seek(&file, offset, whence)
    }) {
        Layout::Sparse(regions) => {
            let extended = sparse_header(&mut header, size, &regions);
            (regions, extended)
        }
        Layout::Dense => (vec![(0, size)], Vec::new()),
        Layout::Changed => return Err(changed()),
    };
    let data = Regions {
        file: &file,
        name,
        left: regions.into(),
    };
    builder.append_data(
        &mut header,
        name,
        std::io::Cursor::new(extended).chain(data),
    )?;
    let mut probe = [0u8; 1];
    if file.metadata()?.len() != size || file.read_at(&mut probe, size)? > 0 {
        return Err(changed());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Legacy,
    Oci,
}

struct Placement {
    kind: Kind,
    name: String,
    in_rootfs: bool,
    relative: PathBuf,
}

enum Target {
    Skip,
    Plugin(String),
    Container(Placement),
}

fn place(path: &Path) -> Result<Target, String> {
    let clean = sanitize_layer_path(path)?;
    let parts: Vec<String> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let unexpected = || format!("unexpected entry in backup: {}", path.display());
    let Some(top) = parts.first() else {
        return Ok(Target::Skip);
    };
    match top.as_str() {
        "pr" | "proot-distro" => match parts.len() {
            1 => Ok(Target::Skip),
            2 => {
                let file = &parts[1];
                let alias = file
                    .strip_suffix(".override.sh")
                    .or_else(|| file.strip_suffix(".sh"))
                    .ok_or_else(unexpected)?;
                if !is_valid_container_name(alias) {
                    return Err(unexpected());
                }
                Ok(Target::Plugin(file.clone()))
            }
            _ => Err(unexpected()),
        },
        "installed-rootfs" | "containers" => {
            let Some(name) = parts.get(1) else {
                return Ok(Target::Skip);
            };
            if !is_valid_container_name(name) {
                return Err(unexpected());
            }
            let kind = if top == "containers" {
                Kind::Oci
            } else {
                Kind::Legacy
            };
            let rest = &parts[2..];
            let in_rootfs =
                kind == Kind::Legacy || rest.first().map(String::as_str) == Some("rootfs");
            let skip = if kind == Kind::Oci && in_rootfs { 1 } else { 0 };
            Ok(Target::Container(Placement {
                kind,
                name: name.clone(),
                in_rootfs,
                relative: rest.iter().skip(skip).collect(),
            }))
        }
        _ => Err(unexpected()),
    }
}

struct Counted {
    inner: Box<dyn Read>,
    count: Rc<Cell<u64>>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.count.set(self.count.get() + read as u64);
        Ok(read)
    }
}

fn open_backup(path: &Path, count: Rc<Cell<u64>>) -> Result<Counted, String> {
    let failed = |e: String| format!("read backup {}: {}", path.display(), e);
    let file = fs::File::open(path).map_err(|e| failed(e.to_string()))?;
    let inner = decompressed_reader(file).map_err(failed)?;
    Ok(Counted { inner, count })
}

struct Staged {
    staging: PathBuf,
    root: PathBuf,
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Legacy => "legacy",
        Kind::Oci => "oci",
    }
}

fn plugin_alias(file: &str) -> &str {
    file.strip_suffix(".override.sh")
        .or_else(|| file.strip_suffix(".sh"))
        .unwrap_or(file)
}

pub fn restore_backup(archive: &Path, dirs: &BackupDirs) -> Result<Vec<String>, String> {
    let mut staged: BTreeMap<(Kind, String), Staged> = BTreeMap::new();
    let mut plugins: Vec<(String, Vec<u8>)> = Vec::new();
    let mut replaced: Vec<PathBuf> = Vec::new();
    let result = unpack_backup(archive, dirs, &mut staged, &mut plugins)
        .and_then(|_| check_plugins(&staged, &plugins))
        .and_then(|_| relocate_links(dirs, &staged))
        .and_then(|_| move_into_place(dirs, &mut staged, &plugins, &mut replaced));
    for entry in staged.values() {
        force_remove_dir_all(&entry.staging);
    }
    for old in &replaced {
        force_remove_dir_all(old);
    }
    let _ = fs::remove_dir(&dirs.staging);
    result
}

fn check_plugins(
    staged: &BTreeMap<(Kind, String), Staged>,
    plugins: &[(String, Vec<u8>)],
) -> Result<(), String> {
    if staged.is_empty() {
        return Err("no container in backup".to_string());
    }
    for (file, _) in plugins {
        if !staged.contains_key(&(Kind::Legacy, plugin_alias(file).to_string())) {
            return Err(format!("plugin {} has no container in the backup", file));
        }
    }
    Ok(())
}

fn l2s_root(root: &Path, dir: &Path, name: &OsStr, target: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let data = target.file_name()?;
    let shaped =
        name.as_bytes().starts_with(b".l2s.") && data.as_bytes().starts_with(name.as_bytes());
    let present = fs::symlink_metadata(dir.join(data)).is_ok_and(|meta| meta.is_file());
    if !shaped || !present || !target.is_absolute() {
        return None;
    }
    let relative = dir.strip_prefix(root).ok()?;
    let parent = target.parent()?;
    if !parent.ends_with(relative) {
        return None;
    }
    parent
        .ancestors()
        .nth(relative.components().count())
        .filter(|old| old.parent().is_some())
        .map(Path::to_path_buf)
}

fn archived_roots(root: &Path, destination: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut roots = BTreeSet::new();
    walk_symlinks(root, &mut |dir, name, target| {
        roots.extend(l2s_root(root, dir, name, target).filter(|old| old != destination));
        Ok(())
    })?;
    Ok(roots.iter().flat_map(|old| rootfs_spellings(old)).collect())
}

fn relocate_links(
    dirs: &BackupDirs,
    staged: &BTreeMap<(Kind, String), Staged>,
) -> Result<(), String> {
    for ((kind, name), entry) in staged {
        let destination = if *kind == Kind::Oci {
            dirs.containers.join(name).join("rootfs")
        } else {
            dirs.legacy.join(name)
        };
        let failed = |e: std::io::Error| format!("rewrite links in {}: {}", name, e);
        let old = archived_roots(&entry.root, &destination).map_err(failed)?;
        if old.is_empty() {
            continue;
        }
        rewrite_l2s_targets(&entry.root, &old, &destination).map_err(failed)?;
    }
    Ok(())
}

fn release(markers: impl IntoIterator<Item = InstallMarker>) {
    for marker in markers {
        if !marker.took_over() {
            let _ = marker.finish();
        }
    }
}

fn move_into_place(
    dirs: &BackupDirs,
    staged: &mut BTreeMap<(Kind, String), Staged>,
    plugins: &[(String, Vec<u8>)],
    replaced: &mut Vec<PathBuf>,
) -> Result<Vec<String>, String> {
    let mut restored = Vec::new();
    let keys: Vec<(Kind, String)> = staged.keys().cloned().collect();
    let base_of = |kind: Kind| {
        if kind == Kind::Oci {
            &dirs.containers
        } else {
            &dirs.legacy
        }
    };
    let mut markers = Vec::new();
    let mut locks = Vec::new();
    for (kind, name) in &keys {
        let base = base_of(*kind);
        let claimed = fs::create_dir_all(base)
            .map_err(|e| format!("create {}: {}", base.display(), e))
            .and_then(|_| InstallMarker::claim_reporting(base, name));
        match claimed {
            Ok(marker) => markers.push(marker),
            Err(e) => {
                release(markers);
                return Err(e);
            }
        }
        let destination = base.join(name);
        match ContainerLock::exclusive(&destination, name) {
            Ok(lock) => locks.push(lock),
            Err(e) if e == symlink_refusal(&destination) => {}
            Err(e) => {
                release(markers);
                return Err(e);
            }
        }
    }
    let mut markers = markers.into_iter();
    for key in keys {
        let marker = markers.next().expect("one marker per container");
        let (kind, name) = &key;
        let base = base_of(*kind);
        let destination = base.join(name);
        let old = dirs
            .staging
            .join(format!("{}-{}.old", kind_label(*kind), name));
        if fs::symlink_metadata(&old).is_ok() {
            force_remove_dir_all(&old);
        }
        let had_old = fs::symlink_metadata(&destination).is_ok();
        if had_old {
            if let Err(e) = fs::rename(&destination, &old) {
                release(std::iter::once(marker).chain(markers));
                return Err(format!("move the current {} aside: {}", name, e));
            }
        }
        let staging = staged[&key].staging.clone();
        if let Err(e) = fs::rename(&staging, &destination) {
            if had_old {
                let _ = fs::rename(&old, &destination);
            }
            release(std::iter::once(marker).chain(markers));
            return Err(format!("move {} into place: {}", name, e));
        }
        if had_old {
            replaced.push(old);
        }
        if let Err(e) = marker.finish() {
            release(markers);
            return Err(e);
        }
        staged.remove(&key);
        restored.push(name.clone());
    }
    fs::create_dir_all(&dirs.plugins)
        .map_err(|e| format!("create {}: {}", dirs.plugins.display(), e))?;
    for (file, contents) in plugins {
        let path = dirs.plugins.join(file);
        let tmp = dirs
            .plugins
            .join(format!(".{}.pr-cli.{}", file, std::process::id()));
        fs::write(&tmp, contents)
            .and_then(|_| fs::rename(&tmp, &path))
            .map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("write {}: {}", path.display(), e)
            })?;
    }
    Ok(restored)
}

fn unpack_backup(
    archive: &Path,
    dirs: &BackupDirs,
    staged: &mut BTreeMap<(Kind, String), Staged>,
    plugins: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("read backup {}: {}", archive.display(), e);
    let count = Rc::new(Cell::new(0u64));
    let mut tar = tar::Archive::new(open_backup(archive, count.clone())?);
    let mut entries_end = 0u64;
    for entry in tar.entries().map_err(failed)? {
        let mut entry = entry.map_err(failed)?;
        entries_end = entry.raw_file_position() + entry.size().div_ceil(512) * 512;
        let path = entry.path().map_err(failed)?.into_owned();
        let placement = match place(&path)? {
            Target::Skip => continue,
            Target::Plugin(file) => {
                if !entry.header().entry_type().is_file() {
                    return Err(format!("plugin {} is not a file", path.display()));
                }
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents).map_err(failed)?;
                plugins.push((file, contents));
                continue;
            }
            Target::Container(placement) => placement,
        };

        let key = (placement.kind, placement.name.clone());
        if !staged.contains_key(&key) {
            let staging =
                dirs.staging
                    .join(format!("{}-{}", kind_label(placement.kind), placement.name));
            if fs::symlink_metadata(&staging).is_ok() {
                force_remove_dir_all(&staging);
            }
            let root = if placement.kind == Kind::Oci {
                staging.join("rootfs")
            } else {
                staging.clone()
            };
            fs::create_dir_all(&root).map_err(|e| format!("create {}: {}", root.display(), e))?;
            staged.insert(key.clone(), Staged { staging, root });
        }
        let root = if placement.kind == Kind::Oci && !placement.in_rootfs {
            staged[&key].staging.clone()
        } else {
            staged[&key].root.clone()
        };
        if placement.relative.as_os_str().is_empty() {
            continue;
        }

        if entry.header().entry_type().is_hard_link() {
            let target = entry
                .link_name()
                .map_err(failed)?
                .ok_or_else(|| format!("hardlink {} has no target", path.display()))?
                .into_owned();
            let Target::Container(target) = place(&target)? else {
                return Err(format!("hardlink {} leaves its container", path.display()));
            };
            if (target.kind, &target.name, target.in_rootfs)
                != (placement.kind, &placement.name, placement.in_rootfs)
            {
                return Err(format!("hardlink {} leaves its container", path.display()));
            }
            if !link_inside_root(&root, &placement.relative, &target.relative, false)? {
                return Err(format!(
                    "hardlink {} target missing {}",
                    path.display(),
                    target.relative.display()
                ));
            }
            continue;
        }
        unpack_entry(&root, &placement.relative, &mut entry)?;
    }
    if count.get() < entries_end + 512 {
        return Err(format!(
            "backup {} ends before its end-of-archive marker; it may be truncated",
            archive.display()
        ));
    }
    Ok(())
}
