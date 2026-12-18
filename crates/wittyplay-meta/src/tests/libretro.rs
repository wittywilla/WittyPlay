use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use super::{mock, path_of};
use crate::ctx::Ctx;
use crate::error::Error;
use crate::http::{Response, mock::MockHttp};
use crate::libretro::{Libretro, LibretroArt, RDB_FRESH};
use crate::types::*;

pub(crate) fn pack_str(s: &[u8]) -> Vec<u8> {
    if s.len() < 32 {
        let mut o = vec![0xa0 | s.len() as u8];
        o.extend_from_slice(s);
        o
    } else {
        let mut o = vec![0xd9, s.len() as u8];
        o.extend_from_slice(s);
        o
    }
}

pub(crate) enum V<'a> {
    S(&'a str),
    I(u16),
    B(Vec<u8>),
}

pub(crate) fn pack_record(fields: &[(&str, V)]) -> Vec<u8> {
    let mut out = vec![0xde, (fields.len() >> 8) as u8, fields.len() as u8];
    for (k, v) in fields {
        out.extend(pack_str(k.as_bytes()));
        match v {
            V::S(s) => out.extend(pack_str(s.as_bytes())),
            V::I(x) => out.extend([0xcd, (x >> 8) as u8, *x as u8]),
            V::B(b) => {
                out.extend([0xc4, b.len() as u8]);
                out.extend(b);
            }
        }
    }
    out
}

pub(crate) fn crc_bytes(c: u32) -> V<'static> {
    V::B(c.to_be_bytes().to_vec())
}

pub(crate) fn make_rdb(records: &[Vec<(&str, V)>]) -> Vec<u8> {
    let mut body = Vec::new();
    for r in records {
        body.extend(pack_record(r));
    }
    body.push(0xc0);
    let mut out = b"RARCHDB\x00".to_vec();
    out.extend(((16 + body.len()) as u64).to_be_bytes());
    out.extend(body);
    out.push(0x81);
    out.extend(pack_str(b"count"));
    out.push(records.len() as u8);
    out
}

type Files = Vec<(&'static str, Vec<u8>)>;

/// A host of lists. Counts requests; answers 304 to a matching ETag.
pub(crate) fn rdb_server(files: Files) -> (Arc<MockHttp>, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let m = mock(move |req| {
        h.fetch_add(1, Ordering::SeqCst);
        let p = path_of(&req.url);
        let name = p.trim_start_matches('/').trim_end_matches(".rdb");
        let Some((_, b)) = files.iter().find(|(n, _)| *n == name) else { return Response::new(404, "not found") };
        if req.header("If-None-Match") == "\"v1\"" {
            return Response::new(304, "").with_header("ETag", "\"v1\"");
        }
        Response::new(200, b.clone()).with_header("ETag", "\"v1\"")
    });
    (m, hits)
}

const SNES: &str = "Nintendo - Super Nintendo Entertainment System";

pub(crate) fn snes_file() -> Files {
    use V::*;
    vec![(
        SNES,
        make_rdb(&[
            vec![("name", S("Mega Game (Japan)")), ("crc", crc_bytes(0xAAAA0001)), ("serial", B(b"SHVC-XX".to_vec()))],
            vec![
                ("name", S("Mega Game (USA)")),
                ("crc", crc_bytes(0xAAAA0002)),
                ("developer", S("A Studio")),
                ("publisher", S("A Publisher")),
                ("genre", S("Action")),
                ("users", I(2)),
                ("releaseyear", I(1994)),
                ("esrb_rating", S("T")),
            ],
            vec![("name", S("Mega Game (Europe)")), ("crc", crc_bytes(0xAAAA0003))],
            vec![("name", S("Mega Game 2 (USA)")), ("crc", crc_bytes(0xBBBB0001))],
            vec![("name", S("Other Game & Friends (USA)")), ("crc", crc_bytes(0xCCCC0001)), ("edge_rating", I(9))],
            vec![("name", S("Disc Game (USA) (Disc 1)")), ("serial", B(b"SLUS-00123".to_vec())), ("crc", crc_bytes(0xDDDD0001))],
            vec![("name", S("Quest of Long Names Part Two (USA)")), ("crc", crc_bytes(0xEEEE0001))],
        ]),
    )]
}

fn lib(m: &Arc<MockHttp>, dir: &std::path::Path) -> Libretro {
    Libretro::new(m.clone(), dir).with_base("http://rdb.test")
}

fn q(title: &str, tags: &str, crcs: &[u32]) -> Query {
    Query { console: "snes".into(), title: title.into(), tags: tags.into(), crcs: crcs.to_vec(), ..Default::default() }
}

#[test]
fn libretro_matching() {
    let (m, _) = rdb_server(snes_file());
    let dir = tempfile::tempdir().unwrap();
    let src = lib(&m, dir.path());
    let ctx = Ctx::background();
    let check = |q: Query, want: &str, method: &str, conf: i32| {
        let r = src.lookup(&ctx, &q);
        if want.is_empty() {
            assert!(matches!(r, Err(Error::NotFound)), "{q:?}: {r:?}");
            return;
        }
        let inf = r.unwrap_or_else(|e| panic!("{q:?}: {e}"));
        assert!(
            inf.title == want && inf.method == method && inf.confidence == conf,
            "{q:?}: {} {} {}",
            inf.title,
            inf.method,
            inf.confidence
        );
    };
    // The checksum beats the name.
    check(q("Totally Misnamed", "", &[0xBBBB0001]), "Mega Game 2 (USA)", METHOD_CHECKSUM, 100);
    check(q("Mega Game", "", &[1, 0xAAAA0003]), "Mega Game (Europe)", METHOD_CHECKSUM, 100);
    // By name: the file's own region if it says, and otherwise the most useful.
    check(q("Mega Game", "", &[]), "Mega Game (USA)", METHOD_NAME, 92);
    check(q("Mega Game", "Japan", &[]), "Mega Game (Japan)", METHOD_NAME, 92);
    check(q("Other Game and Friends", "", &[]), "Other Game & Friends (USA)", METHOD_NAME, 92);
    // Close, but not the same word for word.
    let inf = src.lookup(&ctx, &q("Quest of Long Name Part Two", "", &[])).unwrap();
    assert!(inf.confidence >= crate::merge::ACCEPT_CONFIDENCE && inf.confidence <= 91, "{inf:?}");
    // Numbers matter, and strangers aren't guessed at.
    check(q("Mega Game 9", "", &[]), "", "", 0);
    check(q("Nothing Like Anything", "", &[]), "", "", 0);
    // A serial, however it's written; a disc in a set.
    check(
        Query { console: "snes".into(), title: "x".into(), serial: "slus_001.23".into(), ..Default::default() },
        "Disc Game (USA) (Disc 1)",
        METHOD_SERIAL,
        98,
    );
    // A record with no facts borrows from its other releases.
    let inf = src.lookup(&ctx, &q("x", "", &[0xAAAA0003])).unwrap();
    assert!(
        inf.developer == "A Studio" && inf.publisher == "A Publisher" && inf.players == 2 && inf.released == "1994" && inf.ages.len() == 1,
        "{inf:?}"
    );
    // A console nobody has a list for.
    assert!(matches!(
        src.lookup(&ctx, &Query { console: "pc".into(), title: "Mega Game".into(), ..Default::default() }),
        Err(Error::NotFound)
    ));
    // Choosing by hand.
    let inf = src.fetch(&ctx, "snes", "Mega Game (Europe)").unwrap();
    assert_eq!(inf.method, METHOD_MANUAL);
    let list = src.search(&ctx, "snes", "mega game").unwrap();
    assert!(list.len() >= 3 && list[0].score == 100, "{list:?}");
}

#[test]
fn libretro_downloads_once() {
    let (m, hits) = rdb_server(snes_file());
    let dir = tempfile::tempdir().unwrap();
    let ctx = Ctx::background();
    let first = lib(&m, dir.path());
    first.prepare(&ctx, "snes", &[]).unwrap();
    let asked = hits.load(Ordering::SeqCst);
    assert!(asked > 0, "nothing downloaded");
    // Lookups cost nothing further, and neither does a restart.
    first.lookup(&ctx, &q("Mega Game", "", &[])).unwrap();
    lib(&m, dir.path()).lookup(&ctx, &q("Mega Game", "", &[])).unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), asked);
    // An old list is checked, and a 304 keeps it. The host being down keeps it too.
    let p = dir.path().join(format!("{SNES}.rdb"));
    let old = SystemTime::now() - 2 * RDB_FRESH;
    let age = |t| std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(t).unwrap();
    age(old);
    lib(&m, dir.path()).lookup(&ctx, &q("Mega Game", "", &[])).unwrap();
    let st = std::fs::metadata(&p).unwrap().modified().unwrap();
    assert!(SystemTime::now().duration_since(st).unwrap() < Duration::from_secs(3600), "the check didn't count as fresh");
    age(old);
    m.down.store(true, Ordering::SeqCst);
    lib(&m, dir.path()).lookup(&ctx, &q("Mega Game", "", &[])).expect("with the host down");
}

#[test]
fn libretro_refuses_bad_file() {
    let (m, _) = rdb_server(vec![(SNES, b"<html>nope</html>".to_vec())]);
    let dir = tempfile::tempdir().unwrap();
    assert!(lib(&m, dir.path()).lookup(&Ctx::background(), &q("Mega Game", "", &[])).is_err());
    assert!(!dir.path().join(format!("{SNES}.rdb")).exists(), "kept it");
}

#[test]
fn libretro_art() {
    use V::*;
    let (m, _) = rdb_server(vec![(
        SNES,
        make_rdb(&[
            vec![("name", S("Odd: Name & \"More\"? (USA)")), ("crc", crc_bytes(1))],
            vec![("name", S("Odd: Name & \"More\"? (Japan)")), ("crc", crc_bytes(2))],
        ]),
    )]);
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(lib(&m, dir.path()));
    let art = LibretroArt::new(db.clone()).with_base("https://pics.test");
    let ctx = Ctx::background();
    let inf = art.lookup(&ctx, &q("x", "", &[1])).unwrap();
    let want = "https://pics.test/Nintendo%20-%20Super%20Nintendo%20Entertainment%20System/Named_Boxarts/Odd_%20Name%20_%20_More__%20%28USA%29.png";
    assert_eq!(inf.poster, want);
    assert!(inf.more_posters.len() == 2 && inf.more_posters[0].contains("Japan"), "{:?}", inf.more_posters);
    assert!(inf.art.len() == 3 && inf.art[1].kind == "title" && inf.art[2].kind == "logo" && inf.title.is_empty());
    let mut list = db.search(&ctx, "snes", "Odd Name More").unwrap();
    assert_eq!(list.len(), 2);
    art.decorate(&ctx, "snes", &mut list);
    assert!(list[0].poster.starts_with("https://pics.test/"), "{list:?}");
}

#[test]
fn serial_forms() {
    use V::*;
    let (m, _) = rdb_server(vec![(
        "Nintendo - GameCube",
        make_rdb(&[
            vec![("name", S("Redump Style (USA)")), ("serial", B(b"DL-DOL-GMGE-USA".to_vec())), ("crc", crc_bytes(1))],
            vec![("name", S("Set Game (USA) (Disc 2)")), ("serial", B(b"GSTE01-1".to_vec())), ("crc", crc_bytes(2))],
        ]),
    )]);
    let dir = tempfile::tempdir().unwrap();
    let src = lib(&m, dir.path());
    let ctx = Ctx::background();
    let inf = src.lookup(&ctx, &Query { console: "gc".into(), title: "x".into(), serial: "GMGE01".into(), ..Default::default() }).unwrap();
    assert_eq!(inf.title, "Redump Style (USA)");
    let inf = src
        .lookup(
            &ctx,
            &Query { console: "gc".into(), title: "x".into(), serial: "GSTE01".into(), tags: "Disc 2".into(), ..Default::default() },
        )
        .unwrap();
    assert_eq!(inf.title, "Set Game (USA) (Disc 2)");
}

// A scan describing one console's games while the worker asks about another's must not read both
// lists again for every game: each is read once while a few consoles fit in memory.
#[test]
fn libretro_lists_stay_loaded_across_consoles() {
    use V::*;
    let mut files = snes_file();
    files.push(("Nintendo - Nintendo 64", make_rdb(&[vec![("name", S("Mega Racer 64 (USA)")), ("crc", crc_bytes(0xCCCC0001))]])));
    let (m, _) = rdb_server(files);
    let dir = tempfile::tempdir().unwrap();
    let src = lib(&m, dir.path());
    let ctx = Ctx::background();
    for _ in 0..5 {
        src.lookup(&ctx, &Query { console: "snes".into(), crcs: vec![0xAAAA0002], ..Default::default() }).unwrap();
        src.lookup(&ctx, &Query { console: "n64".into(), crcs: vec![0xCCCC0001], ..Default::default() }).unwrap();
    }
    // snes has three lists (two not on the server), n64 one: each read once.
    assert!(src.reads() <= 2, "lists read {} times for two consoles, want each once", src.reads());
}

// A list not downloaded yet is used as it is by a scan's lookups, which may not download it,
// instead of being read again for every game; a lookup that may download still gets the rest.
#[test]
fn libretro_partial_list_kept_for_offline_lookups() {
    let (m, hits) = rdb_server(snes_file());
    let dir = tempfile::tempdir().unwrap();
    // Download only the main list, as the worker would have.
    lib(&m, dir.path()).fetch_file(&Ctx::background(), SNES).unwrap();
    let src = lib(&m, dir.path());
    let off = Ctx::background().offline();
    for _ in 0..10 {
        src.lookup(&off, &q("x", "", &[0xAAAA0002])).unwrap();
    }
    assert_eq!(src.reads(), 1, "a partial list was read {} times by offline lookups, want once", src.reads());
    let before = hits.load(Ordering::SeqCst);
    src.lookup(&Ctx::background(), &q("x", "", &[0xAAAA0002])).unwrap();
    assert!(hits.load(Ordering::SeqCst) > before, "a lookup that may download didn't ask for the lists still missing");
}
