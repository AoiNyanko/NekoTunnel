//! A deliberately small Linux share. The root is an open directory, never
//! a string prefix. Each new component is opened relative to a verified fd.
use anyhow::{bail, ensure, Context, Result};
use base::{fs, message_proto as rd};
use rustix::fs::{mkdirat, openat, renameat_with, unlinkat, AtFlags, Mode, OFlags, RenameFlags};
use std::{
    fs::File,
    io::{Read, Write},
    os::fd::AsRawFd,
    path::{Component, Path, PathBuf},
};

const CHUNK: usize = 128 * 1024;
const LIMIT: usize = 4096;
const RO: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

fn relative(raw: &str) -> Result<PathBuf> {
    ensure!(
        raw.len() <= 4096 && !raw.contains(['\\', '\0', ':']),
        "invalid path"
    );
    let path = PathBuf::from(raw.trim_start_matches('/'));
    ensure!(
        path.components().count() <= 32
            && path.components().all(|c| matches!(c, Component::Normal(_))),
        "invalid path"
    );
    Ok(path)
}
fn directory(root: &File, path: &Path, create: bool) -> Result<File> {
    let mut dir = root.try_clone()?;
    for part in path.components() {
        let Component::Normal(name) = part else {
            bail!("invalid component")
        };
        if create {
            match mkdirat(&dir, name, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        dir = openat(&dir, name, RO | OFlags::DIRECTORY, Mode::empty())?.into();
    }
    Ok(dir)
}
fn open(root: &File, path: &Path) -> Result<File> {
    let Some(name) = path.file_name() else {
        return Ok(root.try_clone()?);
    };
    let dir = directory(root, path.parent().context("missing parent")?, false)?;
    let f: File = openat(&dir, name, RO, Mode::empty())?.into();
    let m = f.metadata()?;
    ensure!(m.is_dir() || m.is_file(), "not a regular file");
    Ok(f)
}
fn entry(f: &File, name: String) -> Result<rd::FileEntry> {
    let m = f.metadata()?;
    Ok(rd::FileEntry {
        entry_type: if m.is_dir() {
            rd::FileType::Dir
        } else {
            rd::FileType::File
        }
        .into(),
        size: if m.is_file() { m.len() } else { 0 },
        modified_time: m
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        is_hidden: name.starts_with('.'),
        name,
        ..Default::default()
    })
}
fn scan(
    dir: &File,
    prefix: &Path,
    hidden: bool,
    recursive: bool,
    out: &mut Vec<rd::FileEntry>,
    budget: &mut usize,
) -> Result<()> {
    ensure!(prefix.components().count() < 32, "tree too deep");
    for e in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        ensure!(*budget > 0, "directory too large");
        *budget -= 1;
        let e = e?;
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        if (!hidden && name.starts_with('.'))
            || name.starts_with(".neko-part-")
            || relative(&name).is_err()
        {
            continue;
        }
        let ty = e.file_type()?;
        if !ty.is_file() && !ty.is_dir() {
            continue;
        }
        let Ok(f) = open(dir, Path::new(&name)) else {
            continue;
        };
        let dest = prefix.join(&name);
        if recursive && f.metadata()?.is_dir() {
            scan(&f, &dest, hidden, true, out, budget)?
        } else {
            out.push(entry(&f, fs::get_string(&dest))?)
        }
    }
    Ok(())
}

struct Download {
    id: i32,
    path: PathBuf,
    files: Vec<rd::FileEntry>,
    index: usize,
    file: Option<File>,
    sent: u64,
}
impl Download {
    fn digest(&self) -> rd::Message {
        let Some(f) = self.files.get(self.index) else {
            return fs::new_done(self.id, self.index as i32);
        };
        let mut res = rd::FileResponse::new();
        res.set_digest(rd::FileTransferDigest {
            id: self.id,
            file_num: self.index as i32,
            file_size: f.size,
            last_modified: f.modified_time,
            ..Default::default()
        });
        let mut m = rd::Message::new();
        m.set_file_response(res);
        m
    }
}
struct Partial {
    dir: File,
    tmp: String,
    name: String,
    file: File,
    written: u64,
    size: u64,
}
impl Drop for Partial {
    fn drop(&mut self) {
        if !self.tmp.is_empty() {
            let _ = unlinkat(&self.dir, self.tmp.as_str(), AtFlags::empty());
        }
    }
}
impl Partial {
    fn new(root: &File, path: &Path, size: u64) -> Result<Self> {
        let name = path
            .file_name()
            .context("invalid file name")?
            .to_str()
            .context("not UTF-8")?
            .to_string();
        ensure!(!name.starts_with(".neko-part-"), "reserved name");
        let dir = directory(root, path.parent().context("no parent")?, true)?;
        ensure!(
            matches!(
                rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ),
            "file exists"
        );
        let tmp = format!(".neko-part-{}", uuid::Uuid::new_v4());
        let file = openat(
            &dir,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        )?
        .into();
        Ok(Self {
            dir,
            tmp,
            name,
            file,
            written: 0,
            size,
        })
    }
    fn finish(&mut self) -> Result<()> {
        ensure!(self.written == self.size, "incomplete file");
        self.file.sync_all()?;
        renameat_with(
            &self.dir,
            self.tmp.as_str(),
            &self.dir,
            self.name.as_str(),
            RenameFlags::NOREPLACE,
        )?;
        self.tmp.clear();
        self.dir.sync_all()?;
        Ok(())
    }
}
struct Upload {
    request: rd::FileTransferReceiveRequest,
    index: usize,
    current: Option<Partial>,
    web_next_block: Option<u32>,
}
pub struct Share {
    root: File,
    down: Option<Download>,
    up: Option<Upload>,
    pending: Option<rd::Message>,
}
impl Share {
    pub fn new(path: &Path) -> Result<Self> {
        let root = rustix::fs::open(path, RO | OFlags::DIRECTORY, Mode::empty())?.into();
        Ok(Self {
            root,
            down: None,
            up: None,
            pending: None,
        })
    }
    fn entries(&self, path: &str, hidden: bool, recursive: bool) -> Result<Vec<rd::FileEntry>> {
        let f = open(&self.root, &relative(path)?)?;
        if f.metadata()?.is_file() {
            ensure!(recursive, "not a directory");
            return Ok(vec![entry(&f, String::new())?]);
        }
        let mut entries = Vec::new();
        let mut budget = LIMIT;
        scan(
            &f,
            Path::new(""),
            hidden,
            recursive,
            &mut entries,
            &mut budget,
        )?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }
    pub fn list(&self, path: &str, hidden: bool) -> Result<rd::Message> {
        Ok(fs::new_dir(
            0,
            format!("/{}", path.trim_start_matches('/')),
            self.entries(path, hidden, false)?,
        ))
    }
    pub fn sending(&self) -> bool {
        self.pending.is_some() || self.down.as_ref().is_some_and(|d| d.file.is_some())
    }
    pub fn next(&mut self) -> Option<rd::Message> {
        if let Some(m) = self.pending.take() {
            return Some(m);
        }
        let d = self.down.as_mut()?;
        let mut bytes = vec![0; CHUNK];
        let id = d.id;
        let num = d.index as i32;
        let len = match d.file.as_mut()?.read(&mut bytes) {
            Ok(n)
                if d.sent + n as u64 <= d.files[d.index].size
                    && (n > 0 || d.sent == d.files[d.index].size) =>
            {
                n
            }
            _ => {
                self.down = None;
                return Some(fs::new_error(id, "file changed during read", num));
            }
        };
        d.sent += len as u64;
        bytes.truncate(len);
        if len == 0 {
            d.index += 1;
            d.file = None;
            self.pending = Some(d.digest());
            if d.index >= d.files.len() {
                self.down = None
            }
        }
        Some(fs::new_block(rd::FileTransferBlock {
            id,
            file_num: num,
            data: bytes.into(),
            ..Default::default()
        }))
    }
    pub fn action(&mut self, action: rd::FileAction) -> Option<rd::Message> {
        use rd::file_action::Union::*;
        let a = action.union?;
        let id = match &a {
            Send(x) => x.id,
            Receive(x) => x.id,
            AllFiles(x) => x.id,
            Create(x) => x.id,
            SendConfirm(x) => x.id,
            Rename(x) => x.id,
            RemoveDir(x) => x.id,
            RemoveFile(x) => x.id,
            _ => 0,
        };
        let result = (|| -> Result<Option<rd::Message>> {
            Ok(match a {
                ReadDir(r) => Some(self.list(&r.path, r.include_hidden)?),
                AllFiles(r) => Some(fs::new_dir(
                    id,
                    r.path.clone(),
                    self.entries(&r.path, r.include_hidden, true)?,
                )),
                Create(r) => {
                    directory(&self.root, &relative(&r.path)?, true)?;
                    Some(fs::new_done(id, 0))
                }
                Send(r) => {
                    ensure!(
                        self.down.is_none() && r.file_type.value() == 0,
                        "unsupported or busy"
                    );
                    let files = self.entries(&r.path, r.include_hidden, true)?;
                    let path = relative(&r.path)?;
                    let index = usize::try_from(r.file_num.max(0))?;
                    ensure!(index <= files.len(), "invalid file number");
                    let d = Download {
                        id,
                        path,
                        files,
                        index,
                        file: None,
                        sent: 0,
                    };
                    let m = fs::new_dir(id, r.path, d.files.clone());
                    self.pending = Some(d.digest());
                    if d.index < d.files.len() {
                        self.down = Some(d)
                    }
                    Some(m)
                }
                SendConfirm(r) => {
                    let d = self.down.as_mut().context("no download")?;
                    ensure!(
                        d.id == id && r.file_num == d.index as i32 && d.file.is_none(),
                        "invalid file number"
                    );
                    if r.skip() {
                        d.index += 1;
                        self.pending = Some(d.digest());
                        if d.index >= d.files.len() {
                            self.down = None
                        }
                    } else {
                        ensure!(r.offset_blk() == 0, "classic resume unsupported");
                        let f = &d.files[d.index];
                        let path = if f.name.is_empty() {
                            d.path.clone()
                        } else {
                            d.path.join(relative(&f.name)?)
                        };
                        let file = open(&self.root, &path)?;
                        ensure!(
                            file.metadata()?.is_file() && file.metadata()?.len() == f.size,
                            "file changed"
                        );
                        d.file = Some(file);
                        d.sent = 0;
                    }
                    None
                }
                Receive(r) => {
                    ensure!(
                        self.up.is_none() && (1..=LIMIT).contains(&r.files.len()),
                        "unsupported or busy"
                    );
                    let index = r.file_num.max(0) as usize;
                    ensure!(index < r.files.len(), "invalid upload");
                    self.up = Some(Upload {
                        request: r,
                        index,
                        current: None,
                        web_next_block: None,
                    });
                    None
                }
                Cancel(c) => {
                    if self.down.as_ref().is_some_and(|d| d.id == c.id) {
                        self.down = None;
                        self.pending = None
                    }
                    if self.up.as_ref().is_some_and(|u| u.request.id == c.id) {
                        self.up = None
                    }
                    None
                }
                ReadEmptyDirs(_) => None,
                _ => bail!("delete and rename disabled"),
            })
        })();
        match result {
            Ok(m) => m,
            Err(_) => Some(fs::new_error(
                id,
                "unsupported, invalid path or share busy",
                -1,
            )),
        }
    }
    pub fn receive(&mut self, r: rd::FileResponse) -> Option<rd::Message> {
        use rd::file_response::Union::*;
        let u = self.up.as_mut()?;
        let id = u.request.id;
        let num = u.index as i32;
        let part = r.union?;
        let result = (|| -> Result<Option<rd::Message>> {
            // WebClient sends the full destination, numbered blocks and Done.
            // The classic flow uses a directory, Digest and an empty EOF block.
            if u.current.is_none() && u.index == 0 && matches!(&part, Block(_) | Done(_)) {
                let [f] = u.request.files.as_slice() else {
                    bail!("expected a single file");
                };
                let path = relative(&u.request.path)?;
                ensure!(
                    u.request.file_num == 0
                        && u.request.total_size == f.size
                        && f.entry_type.enum_value().ok() == Some(rd::FileType::File)
                        && path.file_name() == Some(std::ffi::OsStr::new(&f.name)),
                    "inconsistent web upload"
                );
                u.current = Some(Partial::new(&self.root, &path, f.size)?);
                u.web_next_block = Some(0);
            }
            Ok(match part {
                Digest(d) => {
                    ensure!(
                        d.id == id && d.file_num == num && u.current.is_none(),
                        "unexpected digest"
                    );
                    let f = u.request.files.get(u.index).context("unexpected file")?;
                    ensure!(
                        d.file_size == f.size && !f.name.starts_with('/'),
                        "inconsistent upload"
                    );
                    let path = relative(&u.request.path)?.join(relative(&f.name)?);
                    u.current = Some(Partial::new(&self.root, &path, d.file_size)?);
                    let mut confirmation = rd::FileTransferSendConfirmRequest {
                        id,
                        file_num: num,
                        ..Default::default()
                    };
                    confirmation.set_offset_blk(0);
                    Some(fs::new_send_confirm(confirmation))
                }
                Block(b) => {
                    ensure!(b.id == id && b.file_num == num, "unexpected block");
                    if let Some(next) = &mut u.web_next_block {
                        ensure!(!b.data.is_empty() && b.blk_id == *next, "invalid web block");
                        *next = next.checked_add(1).context("too many blocks")?;
                    }
                    let file = u.current.as_mut().context("missing upload digest")?;
                    if b.data.is_empty() {
                        file.finish()?;
                        u.current = None;
                        u.index += 1;
                    } else {
                        let bytes = if b.compressed {
                            zstd::bulk::decompress(&b.data, CHUNK)?
                        } else {
                            b.data.to_vec()
                        };
                        ensure!(
                            bytes.len() <= CHUNK && bytes.len() as u64 <= file.size - file.written,
                            "bad length"
                        );
                        file.file.write_all(&bytes)?;
                        file.written += bytes.len() as u64;
                    }
                    None
                }
                Done(d) => {
                    if u.web_next_block.is_some() {
                        ensure!(d.id == id && d.file_num == 0, "unexpected completion");
                        u.current.take().context("missing web upload")?.finish()?;
                        u.index += 1;
                    }
                    ensure!(
                        d.id == id && u.current.is_none() && u.index == u.request.files.len(),
                        "incomplete upload"
                    );
                    Some(fs::new_done(id, d.file_num))
                }
                Error(_) => bail!("cancelled"),
                _ => None,
            })
        })();
        match result {
            Ok(Some(m)) if m.has_file_response() && m.file_response().has_done() => {
                self.up = None;
                Some(m)
            }
            Ok(m) => m,
            Err(_) => {
                self.up = None;
                Some(fs::new_error(
                    id,
                    "upload refused, incomplete or destination exists",
                    num,
                ))
            }
        }
    }
}
