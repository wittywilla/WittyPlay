//! Reading libretro's RDB files: the magic `RARCHDB\0`, the offset of a small trailing map as a
//! big-endian 64-bit number, then one MessagePack map per game until that offset. These files come
//! off the internet, so the reader trusts no length in them.

use crate::error::{Error, Result};

/// What's kept of one game. Only the fields something reads are kept: a console's list is in
/// memory while its games are being worked on.
#[derive(Debug, Clone, Default)]
pub struct RdbRecord {
    /// The game's full name.
    pub name: String,
    /// A description.
    pub description: String,
    /// The file's name.
    pub rom_name: String,
    /// Who made it.
    pub developer: String,
    /// Who published it.
    pub publisher: String,
    /// Its genre.
    pub genre: String,
    /// Its series.
    pub franchise: String,
    /// Where it's from.
    pub origin: String,
    /// ESRB rating.
    pub esrb: String,
    /// PEGI rating.
    pub pegi: String,
    /// CERO rating.
    pub cero: String,
    /// ELSPA rating.
    pub elspa: String,
    /// A disc's product code.
    pub serial: String,
    /// How many can play.
    pub users: i32,
    /// Year released.
    pub release_year: i32,
    /// Month released.
    pub release_month: i32,
    /// Edge's score out of 10.
    pub edge: i32,
    /// Famitsu's score out of 40.
    pub famitsu: i32,
    /// The file's CRC-32.
    pub crc: u32,
    /// Whether the record has one.
    pub has_crc: bool,
    /// The file's size.
    pub size: i64,
}

/// The biggest list read.
pub const RDB_MAX_FILE: usize = 64 << 20;
const RDB_MAX_STRING: usize = 4 << 10;
const RDB_MAX_FIELDS: usize = 64;
const RDB_MAX_DEPTH: usize = 4;

/// Reads a whole file's records, calling `f` for each.
pub fn parse_rdb(b: &[u8], mut f: impl FnMut(RdbRecord)) -> Result<()> {
    if b.len() < 16 || &b[..8] != b"RARCHDB\x00" {
        return Err(Error::BadRdb);
    }
    let mut end = u64::from_be_bytes(b[8..16].try_into().unwrap());
    if end == 0 {
        end = b.len() as u64; // an old file: it has nothing after its records
    }
    if end < 16 || end > b.len() as u64 {
        return Err(Error::BadRdb);
    }
    let mut p = PackReader { b: &b[..end as usize], off: 16 };
    while p.off < p.b.len() {
        if p.b[p.off] == 0xc0 {
            return Ok(()); // the end of the records
        }
        if let Some(rec) = p.record()? {
            f(rec);
        }
    }
    Ok(())
}

/// Reads the parts of MessagePack these files use.
struct PackReader<'a> {
    b: &'a [u8],
    off: usize,
}

/// One decoded value: raw bytes, a number, or nothing useful.
#[derive(Default)]
struct PackValue<'a> {
    raw: Option<&'a [u8]>,
    num: i64,
    is_num: bool,
    size: usize,
    is_map: bool,
    is_arr: bool,
}

fn eof() -> Error {
    Error::other("unexpected EOF")
}

impl<'a> PackReader<'a> {
    fn byte(&mut self) -> Result<u8> {
        let c = *self.b.get(self.off).ok_or_else(eof)?;
        self.off += 1;
        Ok(c)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.b.len() - self.off {
            return Err(eof());
        }
        let out = &self.b[self.off..self.off + n];
        self.off += n;
        Ok(out)
    }

    fn uint(&mut self, n: usize) -> Result<u64> {
        Ok(self.take(n)?.iter().fold(0u64, |v, c| v << 8 | *c as u64))
    }

    fn sized(&mut self, width: usize) -> Result<usize> {
        let n = self.uint(width)?;
        if n > self.b.len() as u64 {
            return Err(Error::BadRdb);
        }
        Ok(n as usize)
    }

    fn head(&mut self) -> Result<PackValue<'a>> {
        let c = self.byte()?;
        let num = |n: i64| PackValue { num: n, is_num: true, ..Default::default() };
        let map = |n: usize| PackValue { is_map: true, size: n, ..Default::default() };
        let arr = |n: usize| PackValue { is_arr: true, size: n, ..Default::default() };
        match c {
            0..=0x7f => return Ok(num(c as i64)),
            0xe0..=0xff => return Ok(num(c as i8 as i64)),
            0x80..=0x8f => return Ok(map((c & 0x0f) as usize)),
            0x90..=0x9f => return Ok(arr((c & 0x0f) as usize)),
            0xa0..=0xbf => return Ok(PackValue { raw: Some(self.take((c & 0x1f) as usize)?), ..Default::default() }),
            _ => {}
        }
        Ok(match c {
            0xc0 | 0xc2 | 0xc3 => PackValue::default(),
            0xc4 | 0xd9 => {
                let n = self.sized(1)?;
                PackValue { raw: Some(self.take(n)?), ..Default::default() }
            }
            0xc5 | 0xda => {
                let n = self.sized(2)?;
                PackValue { raw: Some(self.take(n)?), ..Default::default() }
            }
            0xc6 | 0xdb => {
                let n = self.sized(4)?;
                PackValue { raw: Some(self.take(n)?), ..Default::default() }
            }
            0xcc..=0xcf => {
                let v = self.uint(1 << (c - 0xcc))?;
                num(v.min(i64::MAX as u64) as i64)
            }
            0xd0 => num(self.uint(1)? as u8 as i8 as i64),
            0xd1 => num(self.uint(2)? as u16 as i16 as i64),
            0xd2 => num(self.uint(4)? as u32 as i32 as i64),
            0xd3 => num(self.uint(8)? as i64),
            0xdc => arr(self.sized(2)?),
            0xdd => arr(self.sized(4)?),
            0xde => map(self.sized(2)?),
            0xdf => map(self.sized(4)?),
            _ => return Err(Error::BadRdb),
        })
    }

    /// Passes over a value's contents, for fields nothing reads.
    fn skip(&mut self, v: &PackValue<'a>, depth: usize) -> Result<()> {
        if depth > RDB_MAX_DEPTH {
            return Err(Error::BadRdb);
        }
        let mut n = v.size;
        if v.is_map {
            n *= 2;
        } else if !v.is_arr {
            return Ok(());
        }
        for _ in 0..n {
            let x = self.head()?;
            self.skip(&x, depth + 1)?;
        }
        Ok(())
    }

    /// Reads one top-level value. Anything that isn't a map is passed over.
    fn record(&mut self) -> Result<Option<RdbRecord>> {
        let v = self.head()?;
        if !v.is_map {
            self.skip(&v, 0)?;
            return Ok(None);
        }
        if v.size > RDB_MAX_FIELDS {
            return Err(Error::BadRdb);
        }
        let mut r = RdbRecord::default();
        for _ in 0..v.size {
            let k = self.head()?;
            let x = self.head()?;
            self.skip(&x, 1)?;
            let text = match x.raw {
                Some(b) if b.len() <= RDB_MAX_STRING => String::from_utf8_lossy(b).into_owned(),
                _ => String::new(),
            };
            let num = if x.is_num && x.num > 0 && x.num < i32::MAX as i64 { x.num as i32 } else { 0 };
            match k.raw.unwrap_or(&[]) {
                b"name" => r.name = text,
                b"description" => r.description = text,
                b"rom_name" => r.rom_name = text,
                b"developer" => r.developer = text,
                b"publisher" => r.publisher = text,
                b"genre" => r.genre = text,
                b"franchise" => r.franchise = text,
                b"origin" => r.origin = text,
                b"esrb_rating" => r.esrb = text,
                b"pegi_rating" => r.pegi = text,
                b"cero_rating" => r.cero = text,
                b"elspa_rating" => r.elspa = text,
                b"serial" => r.serial = text.trim_matches(|c: char| c <= ' ' || c == '\x7f').to_string(),
                b"users" => r.users = num,
                b"releaseyear" => r.release_year = num,
                b"releasemonth" => r.release_month = num,
                b"edge_rating" => r.edge = num,
                b"famitsu_rating" => r.famitsu = num,
                b"size" => r.size = num as i64,
                b"crc" => {
                    if let Some(b) = x.raw
                        && b.len() == 4
                    {
                        r.crc = u32::from_be_bytes(b.try_into().unwrap());
                        r.has_crc = true;
                    }
                }
                _ => {}
            }
        }
        Ok(Some(r))
    }
}
