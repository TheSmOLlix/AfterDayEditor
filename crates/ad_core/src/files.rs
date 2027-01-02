//! Reads the files of a project, from its folder or from one packed file.
//!
//! A game that is given to players has all its content in one encrypted archive next to the
//! program. After [`mount`] everything inside the project folder is read from the archive only,
//! so a loose file cannot replace a packed one; other paths still mean the disk.
//!
//! The key is part of the program. That keeps players from browsing the content, but nobody can
//! hide it from a person who takes the program itself apart.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

const MAGIC: &[u8; 8] = b"ADPAK1\0\0";
const BLOCK: u64 = 64;
/// Files up to this size stay in memory once they were read: scripts are read all the time.
const SMALL: u64 = 256 * 1024;

pub type Key = [u8; 32];

// ---------------------------------------------------------------------------------------------
// What the rest of the engine uses
// ---------------------------------------------------------------------------------------------

struct Mounted {
    archive: Archive,
    root: String,
    memory: Mutex<HashMap<String, Vec<u8>>>,
}

static MOUNTED: OnceLock<Mounted> = OnceLock::new();

/// Lets the archive stand for the project folder `root`, for as long as the program runs.
pub fn mount(archive: &Path, root: &Path) -> io::Result<()> {
    mount_source(Box::new(File::open(archive)?), normal(&root.canonicalize()?), key())
}

/// The same with an archive that is in memory, for a system without files. Then `root` is only
/// a name. `own_key` opens an archive that was not packed with the key of this program.
pub fn mount_bytes(archive: Vec<u8>, root: &Path, own_key: Option<Key>) -> io::Result<()> {
    let key = own_key.unwrap_or_else(key);
    mount_source(Box::new(io::Cursor::new(archive)), normal(root), key)
}

fn mount_source(source: Box<dyn Source>, root: String, key: Key) -> io::Result<()> {
    let mounted = Mounted {
        archive: Archive::read_index(source, key)?,
        root,
        memory: Mutex::default(),
    };
    MOUNTED
        .set(mounted)
        .map_err(|_| io::Error::other("a packed game is open already"))
}

pub fn packed() -> bool {
    MOUNTED.get().is_some()
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let Some((mounted, name)) = inside(path) else {
        return fs::read(path);
    };
    if let Some(bytes) = mounted.memory.lock().expect("reader panicked").get(&name) {
        return Ok(bytes.clone());
    }
    let bytes = mounted.archive.read(&name)?;
    if bytes.len() as u64 <= SMALL {
        let mut memory = mounted.memory.lock().expect("reader panicked");
        memory.insert(name, bytes.clone());
    }
    Ok(bytes)
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Keeps something the engine derived from a project file. Goes to the disk only if the project
/// is a real folder.
pub fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some((mounted, name)) = inside(path) {
        let mut memory = mounted.memory.lock().expect("reader panicked");
        memory.insert(name, bytes.to_vec());
        return Ok(());
    }
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)
}

pub fn is_file(path: &Path) -> bool {
    match inside(path) {
        Some((mounted, name)) => mounted.archive.entries.contains_key(&name),
        None => path.is_file(),
    }
}

pub fn is_dir(path: &Path) -> bool {
    match inside(path) {
        Some((mounted, name)) => mounted.archive.below(&name).next().is_some(),
        None => path.is_dir(),
    }
}

/// When the file was last changed. Packed files never change.
pub fn modified(path: &Path) -> io::Result<SystemTime> {
    match inside(path) {
        Some((mounted, name)) => mounted
            .archive
            .find(&name)
            .map(|_| SystemTime::UNIX_EPOCH),
        None => fs::metadata(path)?.modified(),
    }
}

/// The files directly in a folder, sorted. Empty if there is no such folder.
pub fn list(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = match inside(folder) {
        Some((mounted, name)) => mounted
            .archive
            .below(&name)
            .filter(|rest| !rest.contains('/'))
            .map(|rest| folder.join(rest))
            .collect(),
        None => fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect(),
    };
    files.sort();
    files
}

/// All files below a packed folder, or `None` if the folder is a real one.
pub fn packed_below(folder: &Path) -> Option<Vec<PathBuf>> {
    let (mounted, name) = inside(folder)?;
    let files = mounted.archive.below(&name);
    Some(files.map(|rest| folder.join(rest)).collect())
}

/// Where a file named by a script lies, or `None` if that is not inside of the project. A leading
/// slash means the project folder too.
pub fn within(root: &Path, name: &str) -> Option<PathBuf> {
    let name = Path::new(name.trim_start_matches(['/', '\\']));
    let inside = name.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    inside.then(|| root.join(name))
}

/// The name in the archive that a path stands for, if the path lies in a packed project.
fn inside(path: &Path) -> Option<(&'static Mounted, String)> {
    let mounted = MOUNTED.get()?;
    let name = normal(path);
    // On the web Rust knows no absolute paths.
    if path.is_absolute() || cfg!(target_arch = "wasm32") && path.has_root() {
        let rest = name.strip_prefix(&mounted.root)?;
        if !rest.is_empty() && !rest.starts_with('/') {
            return None;
        }
        return Some((mounted, rest.trim_start_matches('/').to_string()));
    }
    // The project folder is the current folder.
    Some((mounted, name))
}

/// One spelling for every way to write a path.
fn normal(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let text = match text.strip_prefix("//?/") {
        Some(long) => long.strip_prefix("unc/").unwrap_or(long),
        None => &text,
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in text.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

// ---------------------------------------------------------------------------------------------
// The archive: a header, the files and an index of them, each encrypted from a new block on
// ---------------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct Entry {
    name: String,
    start: u64,
    /// Bytes in the archive, compressed.
    stored: u64,
    size: u64,
}

trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}

struct Archive {
    file: Mutex<Box<dyn Source>>,
    key: Key,
    nonce: [u8; 12],
    entries: HashMap<String, Entry>,
}

/// Packs the files with these names, relative to `root`, with the key of this program or with
/// another one that the program is only told when it may open them.
pub fn pack(root: &Path, names: &[String], to: &Path, own_key: Option<Key>) -> io::Result<()> {
    write_archive(root, names, to, own_key.unwrap_or_else(key))
}

/// A key written as 64 hexadecimal digits.
pub fn key_from_text(text: &str) -> io::Result<Key> {
    let text = text.trim().to_ascii_lowercase();
    let digits = text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit());
    if !digits {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a key"));
    }
    Ok(from_hex(text.as_bytes()))
}

fn write_archive(root: &Path, names: &[String], to: &Path, key: Key) -> io::Result<()> {
    let mut nonce = [0; 12];
    // The first bytes of two random ids; each has a few fixed bits further back.
    nonce[..6].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..6]);
    nonce[6..].copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..6]);

    let mut out = io::BufWriter::new(File::create(to)?);
    out.write_all(&[0; BLOCK as usize])?;
    let mut end = BLOCK;
    let mut add = |bytes: &[u8]| -> io::Result<(u64, u64)> {
        let mut data = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6);
        let (start, stored) = (end, data.len() as u64);
        chacha20(&key, &nonce, (start / BLOCK) as u32, &mut data);
        // The next one starts at a new block, so that no part of the key stream is used twice.
        data.resize(stored.next_multiple_of(BLOCK) as usize, 0);
        out.write_all(&data)?;
        end += data.len() as u64;
        Ok((start, stored))
    };
    let mut entries = Vec::new();
    for name in names {
        let name = name.replace('\\', "/");
        let bytes = fs::read(root.join(&name))?;
        let (start, stored) = add(&bytes)?;
        entries.push(Entry {
            name,
            start,
            stored,
            size: bytes.len() as u64,
        });
    }
    let (start, stored) = add(&serde_json::to_vec(&entries)?)?;
    out.seek(SeekFrom::Start(0))?;
    out.write_all(MAGIC)?;
    out.write_all(&nonce)?;
    out.write_all(&start.to_le_bytes())?;
    out.write_all(&stored.to_le_bytes())?;
    out.flush()
}

impl Archive {
    #[cfg(test)]
    fn open(path: &Path, key: Key) -> io::Result<Self> {
        Self::read_index(Box::new(File::open(path)?), key)
    }

    fn read_index(mut file: Box<dyn Source>, key: Key) -> io::Result<Self> {
        let mut header = [0; 36];
        file.read_exact(&mut header)?;
        if &header[..8] != MAGIC {
            return Err(damaged());
        }
        let number = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let mut archive = Self {
            file: Mutex::new(file),
            key,
            nonce: header[8..20].try_into().unwrap(),
            entries: HashMap::new(),
        };
        let index = archive.segment(number(20), number(28))?;
        let entries: Vec<Entry> = serde_json::from_slice(&index).map_err(|_| damaged())?;
        archive.entries = entries
            .into_iter()
            .map(|entry| (normal(Path::new(&entry.name)), entry))
            .collect();
        Ok(archive)
    }

    fn find(&self, name: &str) -> io::Result<&Entry> {
        self.entries
            .get(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not in the packed game"))
    }

    fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let entry = self.find(name)?;
        let bytes = self.segment(entry.start, entry.stored)?;
        if bytes.len() as u64 != entry.size {
            return Err(damaged());
        }
        Ok(bytes)
    }

    fn segment(&self, start: u64, stored: u64) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        {
            let mut file = self.file.lock().expect("reader panicked");
            file.seek(SeekFrom::Start(start))?;
            (&mut *file).take(stored).read_to_end(&mut data)?;
        }
        if data.len() as u64 != stored {
            return Err(damaged());
        }
        chacha20(&self.key, &self.nonce, (start / BLOCK) as u32, &mut data);
        // Contains a checksum, so a damaged file is noticed here.
        miniz_oxide::inflate::decompress_to_vec_zlib(&data).map_err(|_| damaged())
    }

    /// Names below a folder, without the folder itself.
    fn below<'a>(&'a self, folder: &str) -> impl Iterator<Item = &'a str> {
        let depth = folder.split('/').filter(|part| !part.is_empty()).count();
        let start = if depth == 0 { String::new() } else { format!("{folder}/") };
        self.entries
            .iter()
            .filter(move |(name, _)| name.starts_with(&start))
            .filter_map(move |(_, entry)| entry.name.splitn(depth + 1, '/').nth(depth))
    }
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the packed game is damaged")
}

// ---------------------------------------------------------------------------------------------
// Encryption
// ---------------------------------------------------------------------------------------------

/// Not the key itself, so that it cannot be found in the program by looking for it.
const MASKED_KEY: Key = masked(match option_env!("GAME_KEY") {
    Some(hex) => from_hex(hex.as_bytes()),
    None => [0; 32],
});

/// Whether this program was built for one game, by `tools/package.py`.
pub const FOR_ONE_GAME: bool = option_env!("GAME_KEY").is_some();

fn key() -> Key {
    masked(std::hint::black_box(MASKED_KEY))
}

const fn masked(mut key: Key) -> Key {
    let (mut i, mut mask) = (0, 0x9e37_79b9_u32);
    while i < key.len() {
        mask ^= mask << 13;
        mask ^= mask >> 17;
        mask ^= mask << 5;
        key[i] ^= mask as u8;
        i += 1;
    }
    key
}

const fn from_hex(text: &[u8]) -> Key {
    const fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("GAME_KEY must be 64 small hexadecimal digits"),
        }
    }
    assert!(text.len() == 64, "GAME_KEY must be 64 small hexadecimal digits");
    let (mut key, mut i) = ([0; 32], 0);
    while i < 32 {
        key[i] = digit(text[2 * i]) << 4 | digit(text[2 * i + 1]);
        i += 1;
    }
    key
}

/// ChaCha20 of RFC 8439. The same call encrypts and decrypts.
fn chacha20(key: &Key, nonce: &[u8; 12], first_block: u32, data: &mut [u8]) {
    fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        s[a] = s[a].wrapping_add(s[b]);
        s[d] = (s[d] ^ s[a]).rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] = (s[b] ^ s[c]).rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]);
        s[d] = (s[d] ^ s[a]).rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] = (s[b] ^ s[c]).rotate_left(7);
    }
    let word = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap());
    let mut start = [0; 16];
    start[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for (to, bytes) in start[4..12].iter_mut().zip(key.chunks_exact(4)) {
        *to = word(bytes);
    }
    for (to, bytes) in start[13..].iter_mut().zip(nonce.chunks_exact(4)) {
        *to = word(bytes);
    }
    for (i, block) in data.chunks_mut(BLOCK as usize).enumerate() {
        start[12] = first_block.wrapping_add(i as u32);
        let mut s = start;
        for _ in 0..10 {
            quarter(&mut s, 0, 4, 8, 12);
            quarter(&mut s, 1, 5, 9, 13);
            quarter(&mut s, 2, 6, 10, 14);
            quarter(&mut s, 3, 7, 11, 15);
            quarter(&mut s, 0, 5, 10, 15);
            quarter(&mut s, 1, 6, 11, 12);
            quarter(&mut s, 2, 7, 8, 13);
            quarter(&mut s, 3, 4, 9, 14);
        }
        for ((bytes, a), b) in block.chunks_mut(4).zip(s).zip(start) {
            for (byte, k) in bytes.iter_mut().zip(a.wrapping_add(b).to_le_bytes()) {
                *byte ^= k;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("ad_files_{name}_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(folder.join("Content/Fonts")).unwrap();
        folder
    }

    fn contains(bytes: &[u8], text: &str) -> bool {
        bytes.windows(text.len()).any(|w| w == text.as_bytes())
    }

    #[test]
    fn encryption_matches_the_example_of_the_standard() {
        // RFC 8439, section 2.4.2.
        let key: Key = std::array::from_fn(|i| i as u8);
        let nonce = [0, 0, 0, 0, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let mut data = text.to_vec();
        chacha20(&key, &nonce, 1, &mut data);
        assert_eq!(data[..8], [0x6e, 0x2e, 0x35, 0x9a, 0x25, 0x68, 0xf9, 0x80]);
        assert_eq!(data[112..], [0x87, 0x4d]);
        chacha20(&key, &nonce, 1, &mut data);
        assert_eq!(data, text);
    }

    #[test]
    fn keys_are_read_and_masked() {
        let key = from_hex(b"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1eff");
        assert_eq!((key[1], key[30], key[31]), (1, 30, 255));
        assert_eq!(key_from_text(&format!(" {} ", "0F".repeat(32))).unwrap(), [15; 32]);
        assert!(key_from_text("0f").is_err() && key_from_text(&"xy".repeat(32)).is_err());
        assert_ne!(masked(key), key);
        assert_eq!(masked(masked(key)), key);
    }

    #[test]
    fn a_damaged_archive_or_a_wrong_key_is_noticed() {
        let root = folder("damaged");
        fs::write(root.join("a.txt"), "some text ".repeat(50)).unwrap();
        let file = root.join("game.pak");
        write_archive(&root, &["a.txt".into()], &file, [7; 32]).unwrap();
        assert!(Archive::open(&file, [7; 32]).unwrap().read("a.txt").is_ok());
        assert!(Archive::open(&file, [8; 32]).is_err());

        let good = fs::read(&file).unwrap();
        let mut bad = good.clone();
        bad[BLOCK as usize + 9] ^= 1;
        fs::write(&file, bad).unwrap();
        assert!(Archive::open(&file, [7; 32]).unwrap().read("a.txt").is_err());
        // One in memory is the same.
        let in_memory = Box::new(io::Cursor::new(good.clone()));
        let archive = Archive::read_index(in_memory, [7; 32]).unwrap();
        assert_eq!(archive.read("a.txt").unwrap(), "some text ".repeat(50).as_bytes());
        fs::write(&file, &good[..good.len() - 80]).unwrap();
        assert!(Archive::open(&file, [7; 32]).is_err());
        fs::write(&file, "x").unwrap();
        assert!(Archive::open(&file, [7; 32]).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    /// The only test that mounts something: that lasts as long as the program.
    #[test]
    fn a_mounted_archive_stands_for_the_project_folder() {
        let source = folder("source");
        let big: Vec<u8> = (0..SMALL as u32 * 2).flat_map(|i| i.wrapping_mul(i).to_le_bytes()).collect();
        fs::write(source.join("Content/Big.bin"), &big).unwrap();
        fs::write(source.join("Content/Fonts/Ładny.ttf"), "font").unwrap();
        fs::write(source.join("menu.lua"), "print('secret')").unwrap();
        fs::write(source.join("empty"), "").unwrap();
        let names = ["Content\\Big.bin", "Content/Fonts/Ładny.ttf", "menu.lua", "empty"];

        let game = folder("game");
        let file = game.join("Game.pak");
        pack(&source, &names.map(String::from), &file, None).unwrap();
        fs::remove_dir_all(&source).unwrap();
        let raw = fs::read(&file).unwrap();
        assert!(!contains(&raw, "secret") && !contains(&raw, "menu.lua"));

        // Loose files in the game's folder count for nothing.
        fs::write(game.join("menu.lua"), "print('mine')").unwrap();
        fs::write(game.join("extra.lua"), "").unwrap();
        assert!(!packed());
        mount(&file, &game).unwrap();
        assert!(packed());
        assert!(mount(&file, &game).is_err());

        for path in ["menu.lua", ".\\MENU.lua", "Content/../menu.lua"] {
            assert_eq!(read_to_string(Path::new(path)).unwrap(), "print('secret')");
        }
        for root in [game.clone(), game.canonicalize().unwrap()] {
            assert_eq!(read(&root.join("menu.lua")).unwrap(), b"print('secret')");
            assert_eq!(read(&root.join("Content/Big.bin")).unwrap(), big);
            assert_eq!(read(&root.join("empty")).unwrap(), b"");
            assert!(is_file(&root.join("menu.lua")) && !is_file(&root.join("Content")));
            assert!(is_dir(&root.join("Content")) && !is_dir(&root.join("Cont")));
            assert_eq!(list(&root.join("content/fonts")).len(), 1);
            let font = root.join("Content/Fonts").join("Ładny.ttf");
            assert_eq!(list(&root.join("Content/Fonts")), [font]);
            assert_eq!(list(&root).len(), 2);
            assert_eq!(packed_below(&root).unwrap().len(), 4);
            let missing = read(&root.join("extra.lua")).unwrap_err();
            assert_eq!(missing.kind(), io::ErrorKind::NotFound);
            assert_eq!(
                modified(&root.join("menu.lua")).unwrap(),
                modified(&root.join("menu.lua")).unwrap()
            );
            assert!(modified(&root.join("extra.lua")).is_err());
        }

        // Derived files stay in memory.
        let derived = game.join("Content/.cache/a.png");
        put(&derived, b"picture").unwrap();
        assert_eq!(read(&derived).unwrap(), b"picture");
        assert!(!derived.exists());

        // Everything outside the project is still the disk.
        let other = folder("other");
        put(&other.join("new/a.txt"), b"disk").unwrap();
        assert_eq!(read(&other.join("new/a.txt")).unwrap(), b"disk");
        assert_eq!(list(&other.join("new")).len(), 1);
        assert!(packed_below(&other).is_none());
        fs::remove_dir_all(other).unwrap();
    }
}
