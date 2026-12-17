//! Working out which exact game a file is, as cheaply as possible, and without ever sending any of
//! it anywhere. An archive already records its files' checksums, so only its headers are read, in
//! the worker process that reads all archives. A cartridge is small enough to read through once. A
//! disc isn't: its product code is on the disc, a few sectors in, and that's all that's read of it.

use std::cell::RefCell;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use regex::bytes::Regex as BytesRegex;
use wittyplay_archive::{Entry, Lister, Listing, SCAN_BUDGET};
use wittyplay_gameid::ReadAt;

use crate::gopath;
use crate::hooks;
use crate::lazy::lazy_re;

/// What a file says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    /// CRC-32s of the file, best guess first.
    pub crcs: Vec<u32>,
    /// Those of other versions in the same archive.
    pub alt_crcs: Vec<u32>,
    /// The first file's size.
    pub size: i64,
    /// A disc's product code.
    pub serial: String,
}

/// The biggest file read whole to take its checksum. Every cartridge game is well under this, and a
/// slow disk shouldn't have to read a disc image for nothing.
pub const MAX_HASHED: i64 = 128 << 20;

const HASH_BUF: usize = 256 << 10;

thread_local! {
    static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Files inside an archive that aren't the game.
const NOT_GAME_EXTS: &[&str] = &[
    ".cue", ".m3u", ".gdi", ".ccd", ".toc", ".sub", ".sbi", ".txt", ".nfo", ".diz", ".pdf", ".url", ".htm", ".html", ".jpg", ".jpeg",
    ".png", ".gif", ".bmp", ".sfv", ".md5", ".sha1", ".dat",
];

/// Looks at game files one after another, keeping one archive worker going between them. It isn't
/// for use by two threads at once.
#[derive(Default)]
pub struct Identifier {
    lister: Option<Lister>,
}

impl Identifier {
    /// A new identifier. The archive worker starts when the first archive is looked at.
    pub fn new() -> Identifier {
        Identifier::default()
    }

    /// Ends the archive worker, if one was started.
    pub fn close(&mut self) {
        if let Some(mut l) = self.lister.take() {
            l.close();
        }
    }

    /// Looks at a game file. It always returns something: at worst, nothing known. `chosen`, for an
    /// archive, is the file in it someone chose to play.
    pub fn identify(&mut self, p: &str, console: &str, chosen: &str) -> Identity {
        let name = gopath::file_base(p);
        if wittyplay_archive::is_archive(&name) {
            let l = self.lister.get_or_insert_with(Lister::new);
            return match l.list(Path::new(p), SCAN_BUDGET) {
                Ok(l) => identify_listing(&l, console, &name, chosen),
                Err(_) => Identity::default(),
            };
        }
        let ext = gopath::file_ext(p).to_lowercase();
        match ext.as_str() {
            ".cue" | ".m3u" | ".gdi" => {
                let first = first_track(p);
                return if first.is_empty() { Identity::default() } else { identify_disc(&first, console) };
            }
            // Compressed discs: nothing cheap to read, so these go by name.
            ".chd" | ".cso" | ".pbp" | ".rvz" | ".gcz" | ".wbfs" | ".cdi" | ".xiso" => return Identity::default(),
            ".iso" | ".img" | ".bin" | ".gcm" => {
                if let Ok(st) = std::fs::metadata(p)
                    && st.len() as i64 > MAX_HASHED
                {
                    return identify_disc(p, console);
                }
            }
            _ => {}
        }
        let Ok(st) = std::fs::metadata(p) else { return Identity::default() };
        if !st.is_file() || st.len() as i64 > MAX_HASHED {
            return Identity::default();
        }
        Identity { crcs: file_crcs(p, st.len() as i64, &ext), size: st.len() as i64, serial: disc_serial(p, console), ..Default::default() }
    }
}

fn identify_disc(p: &str, console: &str) -> Identity {
    let mut id = Identity { serial: disc_serial(p, console), ..Default::default() };
    if let Ok(st) = std::fs::metadata(p)
        && st.is_file()
    {
        id.size = st.len() as i64;
        if id.size <= MAX_HASHED {
            id.crcs = file_crcs(p, id.size, &gopath::file_ext(p).to_lowercase());
        }
    }
    id
}

/// What an archive's listing says a file is. `chosen` is the entry someone picked.
pub fn identify_listing(l: &Listing, console: &str, archive: &str, chosen: &str) -> Identity {
    let c = wittyplay_core::by_id(console);
    let mut picks: Vec<&Entry> = Vec::new();
    for e in &l.entries {
        let x = gopath::ext(&e.name).to_lowercase();
        if e.crc == 0 || NOT_GAME_EXTS.contains(&x.as_str()) {
            continue;
        }
        if c.as_ref().is_none_or(|c| c.accepts(&x)) || wittyplay_core::known_extension(&x) {
            picks.push(e);
        }
    }
    // A set can hold hacks and bad dumps, which databases can know by checksum as something else
    // altogether. What's asked about first is the file that would be played, and an altered copy
    // isn't asked about while there's anything else in the archive.
    let base = wittyplay_archive::base_name(archive).to_lowercase();
    let mut chosen = chosen.to_string();
    if let Some(c) = &c
        && let Ok(plan) = wittyplay_archive::choose_entry(l, c, archive, &chosen)
        && plan.want.len() == 1
    {
        chosen = plan.want[0].name.clone(); // the one file a core would be given
    }
    let played: Vec<&Entry> = picks.iter().copied().filter(|e| hooks::played(&gopath::base(&e.name)) || e.name == chosen).collect();
    if !played.is_empty() {
        picks = played;
    }
    // For discs, track 1 holds the data and is what databases key on; the name sorts it first.
    // Biggest next: a game's main file. A set's versions are the same size, so next comes whichever
    // would be chosen to play.
    picks.sort_by(|a, b| {
        use std::cmp::Ordering::*;
        let (ca, cb) = (a.name == chosen, b.name == chosen);
        if ca != cb {
            return if ca { Less } else { Greater };
        }
        let (ta, tb) = (is_first_track(&a.name), is_first_track(&b.name));
        if ta != tb {
            return if ta { Less } else { Greater };
        }
        if a.size != b.size {
            return b.size.cmp(&a.size);
        }
        wittyplay_archive::score(&b.name, &base).cmp(&wittyplay_archive::score(&a.name, &base))
    });
    let mut id = Identity::default();
    for (i, e) in picks.iter().enumerate() {
        if i >= 6 {
            break;
        }
        if i == 0 {
            id.crcs.push(e.crc);
            id.size = e.size;
        } else {
            id.alt_crcs.push(e.crc);
        }
    }
    id
}

lazy_re!(FIRST_TRACK_RE, r"(?i)track(?-u:\s)*0*1(?-u:\b)");

fn is_first_track(name: &str) -> bool {
    FIRST_TRACK_RE.is_match(&gopath::base(name))
}

lazy_re!(CUE_FILE_RE, r#"(?i)^(?-u:\s)*FILE(?-u:\s)+"?(.+?)"?(?-u:\s)+[A-Z0-9]+(?-u:\s)*$"#);
lazy_re!(GDI_LINE_RE, r#"^(?-u:\s)*[0-9]+(?-u:\s)+[0-9]+(?-u:\s)+[0-9]+(?-u:\s)+[0-9]+(?-u:\s)+"?([^"]+?)"?(?-u:\s)+[0-9]+(?-u:\s)*$"#);

/// Finds the first file a cue sheet, playlist or GD-ROM description names, staying inside its own
/// folder. "" if there's none.
pub fn first_track(p: &str) -> String {
    let Ok(f) = File::open(p) else { return String::new() };
    let x = gopath::file_ext(p).to_lowercase();
    let dir = if cfg!(windows) { gopath::dir(&p.replace('\\', "/")) } else { gopath::dir(p) };
    let mut data = Vec::new();
    if f.take(1 << 20).read_to_end(&mut data).is_err() {
        return String::new();
    }
    let mut lines = 0;
    for raw in data.split(|b| *b == b'\n') {
        if lines >= 2000 {
            break;
        }
        lines += 1;
        // bufio.Scanner stops at a line longer than its 64 KB buffer.
        if raw.len() > 64 * 1024 {
            break;
        }
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line_s = String::from_utf8_lossy(raw);
        let line = line_s.trim();
        let mut name = String::new();
        match x.as_str() {
            ".cue" => {
                if let Some(m) = CUE_FILE_RE.captures(line) {
                    name = m[1].to_string();
                }
            }
            ".gdi" => {
                if let Some(m) = GDI_LINE_RE.captures(line) {
                    name = m[1].to_string();
                }
            }
            _ => {
                if !line.is_empty() && !line.starts_with('#') {
                    name = line.to_string();
                }
            }
        }
        if name.is_empty() {
            continue;
        }
        let rel_name = name.replace('\\', "/");
        let full = gopath::clean(&format!("{dir}/{rel_name}"));
        // filepath.Rel(dir, full) must not start with ".."
        let rel = if dir == "." {
            full.clone()
        } else if dir == "/" {
            full.trim_start_matches('/').to_string()
        } else if let Some(r) = full.strip_prefix(&format!("{dir}/")) {
            r.to_string()
        } else if full == dir {
            ".".to_string()
        } else {
            return String::new();
        };
        if rel.starts_with("..") {
            return String::new();
        }
        if x == ".m3u" {
            return first_in_list(&full);
        }
        return full;
    }
    String::new()
}

/// A playlist's first entry can itself be a cue sheet.
fn first_in_list(p: &str) -> String {
    match gopath::file_ext(p).to_lowercase().as_str() {
        ".cue" | ".gdi" => first_track(p),
        _ => p.to_string(),
    }
}

/// How many bytes of a cartridge dump aren't the cartridge. Databases list cartridges without
/// them, and old dumps commonly have them.
pub fn copier_header(size: i64, ext: &str, head: &[u8]) -> i64 {
    if head.len() >= 16 && head.starts_with(b"NES\x1a") {
        return 16;
    }
    if head.len() >= 16 && head.starts_with(b"FDS\x1a") {
        return 16;
    }
    if head.len() >= 128 && &head[1..10] == b"ATARI7800" {
        return 128;
    }
    if head.len() >= 64 && head.starts_with(b"LYNX") {
        return 64;
    }
    if matches!(ext, ".smc" | ".sfc" | ".fig" | ".swc") && size % 1024 == 512 {
        return 512;
    }
    0
}

fn read_full(f: &mut File, buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(n)
}

/// Takes a file's checksum, and again without a copier's header if it has one. Databases list some
/// dumps one way and some the other.
pub fn file_crcs(p: &str, size: i64, ext: &str) -> Vec<u32> {
    let Ok(mut f) = File::open(p) else { return Vec::new() };
    BUF.with(|b| {
        let mut buf = std::mem::take(&mut *b.borrow_mut());
        buf.resize(HASH_BUF, 0);
        let out = crcs_of(&mut f, &mut buf, size, ext);
        *b.borrow_mut() = buf;
        out
    })
}

fn crcs_of(f: &mut File, buf: &mut [u8], size: i64, ext: &str) -> Vec<u32> {
    let Some(mut n) = read_full(f, buf) else { return Vec::new() };
    let head = &buf[..n];
    let skip = copier_header(size, ext, head);
    let mut whole = crc32fast::Hasher::new();
    let mut stripped = crc32fast::Hasher::new();
    whole.update(head);
    if skip > 0 && head.len() as i64 >= skip {
        stripped.update(&head[skip as usize..]);
    }
    while n == buf.len() {
        let Some(k) = read_full(f, buf) else { return Vec::new() };
        n = k;
        whole.update(&buf[..n]);
        if skip > 0 {
            stripped.update(&buf[..n]);
        }
    }
    if skip > 0 { vec![whole.finalize(), stripped.finalize()] } else { vec![whole.finalize()] }
}

// ---------------------------------------------------------------- disc serials

/// Reads a disc's product code. It looks only a few sectors into the file and gives up quietly on
/// anything it doesn't recognise.
pub fn disc_serial(p: &str, console: &str) -> String {
    let Ok(f) = File::open(p) else { return String::new() };
    let size = f.metadata().map(|m| m.len() as i64).unwrap_or(0);
    disc_serial_of(&f, size, console)
}

/// `disc_serial` for anything that can be read at any place, which holds `size` bytes.
pub fn disc_serial_of(f: &dyn ReadAt, size: i64, console: &str) -> String {
    match console {
        "ps1" | "ps2" => play_station_serial(f),
        "psp" => umd_serial(f),
        "gc" | "wii" => game_cube_serial(f),
        "wiiu" | "ps3" | "xbox" => {
            // Their product codes are read where the scan reads them, in the same form the libretro
            // lists use: AXXE, BLUS-30443 (BLUS30443 there), MS-004.
            let (c, serial) = hooks::sniff_serial(f, size);
            if c == console { serial } else { String::new() }
        }
        "saturn" => sega_serial(f, "SEGA SEGASATURN"),
        "dc" => sega_serial(f, "SEGA SEGAKATANA"),
        "segacd" => sega_serial(f, "SEGADISCSYSTEM"),
        _ => String::new(),
    }
}

fn read_exact_at(f: &dyn ReadAt, buf: &mut [u8], off: i64) -> bool {
    if off < 0 {
        return false;
    }
    matches!(f.read_at(buf, off as u64), Ok(n) if n == buf.len())
}

/// Finds how a disc image lays out its sectors, from where the ISO 9660 volume descriptor is: plain
/// 2048-byte sectors, or raw 2352-byte ones with a header before the data. Returns the sector size
/// and the offset of the data in it.
fn iso_layout(f: &dyn ReadAt) -> Option<(i64, i64)> {
    let mut tag = [0u8; 6];
    for (sector, offset) in [(2048i64, 0i64), (2352, 24), (2352, 16), (2336, 8)] {
        if !read_exact_at(f, &mut tag, 16 * sector + offset) {
            continue;
        }
        if &tag[1..6] == b"CD001" {
            return Some((sector, offset));
        }
    }
    None
}

/// Finds a file in a disc's root folder, and reads up to `limit` bytes of it.
pub(crate) fn iso_file(f: &dyn ReadAt, want: &str, limit: usize) -> Vec<u8> {
    let Some((sector, offset)) = iso_layout(f) else { return Vec::new() };
    let mut pvd = vec![0u8; 2048];
    if !read_exact_at(f, &mut pvd, 16 * sector + offset) {
        return Vec::new();
    }
    let root_lba = u32::from_le_bytes(pvd[158..162].try_into().unwrap()) as i64;
    let root_len = (u32::from_le_bytes(pvd[166..170].try_into().unwrap()) as i64).min(16 * 2048);
    let mut s = 0i64;
    while s * 2048 < root_len {
        let mut block = vec![0u8; 2048];
        if !read_exact_at(f, &mut block, (root_lba + s) * sector + offset) {
            return Vec::new();
        }
        let mut i = 0usize;
        while i + 33 < block.len() {
            let n = block[i] as usize;
            if n == 0 || i + n > block.len() {
                break;
            }
            let name_len = block[i + 32] as usize;
            if 33 + name_len <= n {
                let name = String::from_utf8_lossy(&block[i + 33..i + 33 + name_len]).to_uppercase();
                let name = name.split(';').next().unwrap_or("");
                if name == want {
                    let lba = u32::from_le_bytes(block[i + 2..i + 6].try_into().unwrap()) as i64;
                    let size = (u32::from_le_bytes(block[i + 10..i + 14].try_into().unwrap()) as usize).min(limit);
                    if size == 0 || size > 1 << 20 {
                        return Vec::new();
                    }
                    let mut out: Vec<u8> = Vec::with_capacity(size);
                    let mut read = 0i64;
                    while out.len() < size {
                        let mut chunk = vec![0u8; 2048];
                        if !read_exact_at(f, &mut chunk, (lba + read) * sector + offset) {
                            break;
                        }
                        let take = 2048.min(size - out.len());
                        out.extend_from_slice(&chunk[..take]);
                        read += 1;
                    }
                    return out;
                }
            }
            i += n;
        }
        s += 1;
    }
    Vec::new()
}

fn bytes_re(p: &str) -> BytesRegex {
    BytesRegex::new(p).expect("pattern")
}

static BOOT_LINE_RE: std::sync::LazyLock<BytesRegex> =
    std::sync::LazyLock::new(|| bytes_re(r"(?i)BOOT2?(?-u:\s)*=(?-u:\s)*cdrom0?:\\?([A-Z]{4})[_-]?([0-9]{3})\.?([0-9]{2})"));
static UMD_RE: std::sync::LazyLock<BytesRegex> = std::sync::LazyLock::new(|| bytes_re(r"^([A-Z]{4})-?([0-9]{5})"));
static GC_ID_RE: std::sync::LazyLock<BytesRegex> = std::sync::LazyLock::new(|| bytes_re(r"^[A-Z0-9]{6}$"));

/// Reads SYSTEM.CNF, which names the program to start after the disc.
pub(crate) fn play_station_serial(f: &dyn ReadAt) -> String {
    let cnf = iso_file(f, "SYSTEM.CNF", 2048);
    match BOOT_LINE_RE.captures(&cnf) {
        Some(m) => format!(
            "{}-{}{}",
            String::from_utf8_lossy(&m[1]).to_uppercase(),
            String::from_utf8_lossy(&m[2]),
            String::from_utf8_lossy(&m[3])
        ),
        None => String::new(),
    }
}

/// Reads a PSP disc's UMD_DATA.BIN.
fn umd_serial(f: &dyn ReadAt) -> String {
    match UMD_RE.captures(&iso_file(f, "UMD_DATA.BIN", 64)) {
        Some(m) => format!("{}-{}", String::from_utf8_lossy(&m[1]), String::from_utf8_lossy(&m[2])),
        None => String::new(),
    }
}

/// The first six bytes of a GameCube or Wii disc.
fn game_cube_serial(f: &dyn ReadAt) -> String {
    let mut b = [0u8; 32];
    if !read_exact_at(f, &mut b, 0) {
        return String::new();
    }
    if !GC_ID_RE.is_match(&b[..6]) {
        return String::new();
    }
    // A Wii disc says so at 0x18 and a GameCube one at 0x1c.
    if u32::from_be_bytes(b[0x18..0x1c].try_into().unwrap()) == 0x5d1c9ea3
        || u32::from_be_bytes(b[0x1c..0x20].try_into().unwrap()) == 0xc2339f3d
    {
        return String::from_utf8_lossy(&b[..6]).into_owned();
    }
    String::new()
}

/// Reads the product code from the IP header at the start of a Sega disc, which is at a fixed place
/// after the name of the system.
pub(crate) fn sega_serial(f: &dyn ReadAt, magic: &str) -> String {
    for off in [0i64, 16, 24] {
        let mut b = vec![0u8; 0x200];
        if !read_exact_at(f, &mut b, off) {
            continue;
        }
        if !b.starts_with(magic.as_bytes()) {
            continue;
        }
        let field = match magic {
            "SEGA SEGAKATANA" => &b[0x40..0x4a],
            "SEGADISCSYSTEM" => &b[0x183..0x18e],
            _ => &b[0x20..0x29],
        };
        let s = String::from_utf8_lossy(field);
        let s = s.trim();
        if !s.is_empty() && is_serial_text(s) {
            return s.to_string();
        }
    }
    String::new()
}

fn is_serial_text(s: &str) -> bool {
    s.chars().all(|r| (0x20..=0x7e).contains(&(r as u32)))
}
