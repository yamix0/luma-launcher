use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_OPEN_REPARSE_POINT,
    },
};

pub fn key(path: &Path) -> String {
    let normalized: PathBuf = path.components().collect();
    let s = normalized.to_string_lossy().replace('/', r"\");
    s.trim_start_matches(r"\\?\")
        .trim_end_matches('\\')
        .to_lowercase()
}

// Canonicalize only explicit roots. Never follow child junctions or file links.
pub fn root(path: &Path) -> io::Result<PathBuf> {
    let path = deep_root(path)?;
    if path.parent().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a game folder, not a drive root",
        ));
    }
    Ok(path)
}
pub fn deep_root(path: &Path) -> io::Result<PathBuf> {
    let full = path.canonicalize()?;
    let s = full.to_string_lossy();
    let path = match s.strip_prefix(r"\\?\") {
        Some(local) if local.as_bytes().get(1) == Some(&b':') => PathBuf::from(local),
        _ => full,
    };
    if !path.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a drive or folder",
        ));
    }
    Ok(path)
}
pub fn real(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}
pub fn directory(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| real(&m) && m.is_dir())
}

#[derive(Clone, Copy, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileId(u32, u64);
fn identity(file: &File) -> Option<FileId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).ok()? };
    let id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    (id != 0 && info.dwVolumeSerialNumber != 0).then_some(FileId(info.dwVolumeSerialNumber, id))
}
pub fn existing_id(path: &Path) -> Option<FileId> {
    if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    let f = File::options().access_mode(0).open(path).ok()?;
    identity(&f)
}

// Inspect a bounded DOS header and PE/COFF header. Never load a module or spawn it.
pub fn executable(path: &Path) -> Option<Option<FileId>> {
    let mut f = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let meta = f.metadata().ok()?;
    if !real(&meta) || !meta.is_file() {
        return None;
    }
    let mut dos = [0; 64];
    f.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes(dos[60..].try_into().ok()?) as u64;
    if !(64..=1_048_576).contains(&offset) {
        return None;
    }
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut pe = [0; 26];
    f.read_exact(&mut pe).ok()?;
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let size = u16::from_le_bytes([pe[20], pe[21]]) as u64;
    let magic = u16::from_le_bytes([pe[24], pe[25]]);
    if &pe[..4] != b"PE\0\0"
        || flags & 0x2002 != 2
        || !matches!(magic, 0x10b | 0x20b)
        || size < 96
        || offset + 24 + size > meta.len()
    {
        return None;
    }
    Some(identity(&f))
}

#[derive(Default)]
pub struct Exclusions(Vec<String>);
impl Exclusions {
    pub fn new(paths: &[PathBuf]) -> Self {
        Self(
            paths
                .iter()
                .flat_map(|p| [Some(key(p)), deep_root(p).ok().map(|d| key(&d))])
                .flatten()
                .filter(|s| !s.is_empty())
                .collect(),
        )
    }
    pub fn contains(&self, p: &Path) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let name = key(p);
        self.0.iter().any(|root| {
            name.strip_prefix(root)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('\\'))
        })
    }
}
