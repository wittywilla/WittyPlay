use crate::ages::*;
use crate::client::{MAX_TEXT, clean_date, line, text, web_address};
use crate::merge::*;
use crate::names::*;
use crate::types::*;

#[test]
fn clean_name_cases() {
    for (inp, title, tags) in [
        ("Mega Game (USA) (Rev 1) [!]", "Mega Game", "USA, Rev 1"),
        ("Mega Game, The (Europe)", "The Mega Game", "Europe"),
        ("Legend of Stuff, The - Part Two (Japan)", "The Legend of Stuff - Part Two", "Japan"),
        ("plain_name", "plain name", ""),
        ("(USA)", "(USA)", "USA"),
    ] {
        let (t, g) = clean_name(inp);
        assert_eq!((t.as_str(), g.as_str()), (title, tags), "{inp}");
    }
}

#[test]
fn search_title_cases() {
    for (inp, want) in [
        ("Mega Game Disc 1", "Mega Game"),
        ("mega-game-disc1of3-u-scus-94163-", "mega game u"),
        ("Mega Game (USA)", "Mega Game (USA)"),
        ("Disc", "Disc"),
    ] {
        assert_eq!(search_title(inp), want, "{inp}");
    }
    assert_eq!(serial_in_name("mega-game-disc1of3-u-scus-94163-.7z"), "SCUS-94163");
    assert_eq!(serial_in_name("Mega Game (USA).7z"), "");
    assert_eq!(disc_number("Mega Game Disc 2"), 2);
}

#[test]
fn name_score_cases() {
    for (a, b, min, max) in [
        ("The Mega Game", "Mega Game, The (USA)", 100, 100),
        ("Mega Game II", "Mega Game 2", 100, 100),
        ("Mega & Game", "Mega and Game", 100, 100),
        ("Café Quest", "Cafe Quest", 100, 100),
        ("Mega Game 2", "Mega Game 3", 0, 50),
        ("Mega Game", "Mega Game 2", 0, 50),
        ("Mega Game", "Mega Game - The Quest", 70, 79),
        ("Mega Game", "Totally Different Thing", 0, 30),
        ("", "Anything", 0, 0),
    ] {
        let s = name_score(a, b);
        assert!(s >= min && s <= max, "{a:?} {b:?} = {s}");
    }
    // A subtitle left out isn't enough to use without asking: it may be the sequel.
    assert!(name_score("Mega Game", "Mega Game - The Quest") < ACCEPT_SCORE);
}

#[test]
fn ages_cases() {
    for (sys, val, want) in [
        ("ESRB", "E", 0),
        ("ESRB", "E10+", 10),
        ("ESRB", "T", 13),
        ("ESRB", "M", 17),
        ("ESRB", "AO", 18),
        ("ESRB", "RP", -1),
        ("ESRB", "NOT RATED", -1),
        ("PEGI", "3", 3),
        ("PEGI", "PEGI 18", 18),
        ("PEGI", "12+", 12),
        ("CERO", "A", 0),
        ("CERO", "B", 12),
        ("CERO", "Z", 18),
        ("USK", "6", 6),
        ("USK", "USK 16", 16),
        ("ACB", "MA15+", 15),
        ("ACB", "R18+", 18),
        ("CLASS_IND", "L", 0),
        ("Class_Ind", "14", 14),
        ("GRAC", "ALL", 0),
        ("GRAC", "Testing", -1),
        ("nonsense", "12", -1),
    ] {
        let got = age_for(sys, val);
        assert_eq!(got, if want < 0 { None } else { Some(want) }, "{sys} {val}");
    }
    assert!(!is_system("PG") && is_system("esrb"));
    let a = new_age("ESRB", "T").unwrap();
    let b = new_age("PEGI", "16").unwrap();
    let c = new_age("CERO", "B").unwrap();
    assert_eq!(strictest(&[a, b, c]).unwrap().system, "PEGI");
    assert!(strictest(&[]).is_none());
}

#[test]
fn text_and_web_addresses() {
    for (inp, want) in [
        ("<p>A <b>great</b> game &amp; more</p>", "A great game & more"),
        ("<script>alert(1)</script>Plain", "alert(1)Plain"),
        ("one<br>two", "one\ntwo"),
        ("bell\x07 and zero\u{200b} width", "bell and zero width"),
        ("  lots   of\t\tspace  ", "lots of space"),
        ("<img src=x onerror=alert(1)>text", "text"),
        ("&lt;script&gt;", "<script>"), // a page escapes it when shown
    ] {
        assert_eq!(text(inp), want, "{inp:?}");
    }
    assert!(text(&"x".repeat(50000)).chars().count() <= MAX_TEXT + 1);
    for (inp, want) in [
        ("https://example.com/a.png", "https://example.com/a.png"),
        ("http://example.com/a.png", "http://example.com/a.png"),
        ("javascript:alert(1)", ""),
        ("file:///etc/passwd", ""),
        ("https://user:pw@host/x", ""),
        ("/relative", ""),
    ] {
        assert_eq!(web_address(inp), want, "{inp}");
    }
}

#[test]
fn clean_date_whole_parts() {
    for (inp, want) in [
        ("2001", "2001"),
        ("2001-02", "2001-02"),
        ("2001-02-03", "2001-02-03"),
        (" 2001-02-03T10:00:00Z", "2001-02-03"),
        ("2001-", "2001"),
        ("2001-1", "2001"),
        ("2001-13", "2001"),
        ("2001-00-10", "2001"),
        ("2001-02-", "2001-02"),
        ("2001-02-3", "2001-02"),
        ("2001-02-40", "2001-02"),
        ("2001/02/03", "2001"),
        ("Feb 2001", ""),
        ("1800-01-01", ""),
        ("", ""),
    ] {
        assert_eq!(clean_date(inp), want, "{inp:?}");
    }
}

#[test]
fn non_latin_cases() {
    for (s, want) in [
        ("メガゲーム", true),
        ("Mega Game 2", false),
        ("Café Game", false),
        ("Мега", true),
        ("メガ Game", true),
        ("", false),
        ("1-2-3!", false),
        ("메가", true),
        ("超级游戏", true),
    ] {
        assert_eq!(non_latin(s), want, "{s}");
    }
}

#[test]
fn unknown_is_nobody() {
    use crate::libretro::company;
    assert!(company("Unknown").is_empty() && company(" unknown ").is_empty() && company("Maker") == "Maker");
}

#[test]
fn merge_takes_other_names_from_sure_sources() {
    let a = |s: &str, i: Info| Answer { source: s.into(), info: Some(i) };
    let m = merge(&[
        a("libretro", mk("a", "Mega Geemu (Japan)", METHOD_CHECKSUM, 100)),
        a("unsure", Info { native: "ちがう".into(), english: "Wrong".into(), ..mk("b", "Other", METHOD_NAME, ACCEPT_CONFIDENCE) }),
        a(
            "igdb",
            Info { native: "メガゲーム".into(), english: "Mega Game".into(), ..mk("c", "Mega Game", METHOD_NAME, RENAME_CONFIDENCE) },
        ),
    ]);
    assert!(m.title == "Mega Geemu (Japan)" && m.native == "メガゲーム" && m.english == "Mega Game", "{m:?}");
}

fn mk(id: &str, title: &str, method: &str, conf: i32) -> Info {
    Info { id: id.into(), title: title.into(), method: method.into(), confidence: conf, ..Default::default() }
}

#[test]
fn merge_cases() {
    let esrb = new_age("ESRB", "T").unwrap();
    let pegi = new_age("PEGI", "18").unwrap();
    let sc = |s: &str, k: &str, v: f64| Score { source: s.into(), kind: k.into(), value: v, ..Default::default() };
    let first = Info {
        developer: "First".into(),
        poster: "https://a/p.png".into(),
        scores: vec![sc("A", "critic", 90.0)],
        ages: vec![esrb],
        ..mk("1", "Mega Game", METHOD_CHECKSUM, 100)
    };
    let second = Info {
        developer: "Second".into(),
        publisher: "Second Pub".into(),
        description: "Words".into(),
        poster: "https://b/p.png".into(),
        scores: vec![sc("A", "critic", 10.0), sc("B", "user", 50.0)],
        ages: vec![pegi],
        genres: vec!["Action".into()],
        players: 2,
        ..mk("2", "Other", METHOD_NAME, 85)
    };
    let unsure = Info { franchise: "Not this one".into(), description: "Wrong".into(), ..mk("3", "", METHOD_NAME, 40) };
    let ans = |s: &str, i: &Info| Answer { source: s.into(), info: Some(i.clone()) };
    let m = merge(&[ans("a", &first), ans("b", &second), ans("c", &unsure)]);
    assert!(
        m.title == "Mega Game"
            && m.developer == "First"
            && m.publisher == "Second Pub"
            && m.description == "Words"
            && m.franchise.is_empty(),
        "{m:?}"
    );
    assert!(m.match_source == "a" && m.match_method == METHOD_CHECKSUM && m.confidence == 100);
    assert!(m.scores.len() == 2 && m.ages.len() == 2 && m.posters.len() == 2 && m.posters[0] == "https://a/p.png");
    assert_eq!(m.rating(), Some(9.0), "critics count first");
    assert_eq!(m.content_rating(), "PEGI 18", "the strictest counts");
    assert_eq!(m.used.len(), 2);
    // A manual choice comes first, whatever the order.
    let chosen = mk("9", "Chosen", METHOD_MANUAL, 100);
    let m = merge(&[ans("a", &first), ans("b", &chosen)]);
    assert!(m.title == "Chosen" && m.match_source == "b");
    let m = merge(&[]);
    assert!(m.title.is_empty() && m.gaps() && m.rating().is_none() && m.content_rating().is_empty());
}

#[test]
fn line_keeps_one_short_line() {
    assert_eq!(line("  a \n b  "), "a b");
}
