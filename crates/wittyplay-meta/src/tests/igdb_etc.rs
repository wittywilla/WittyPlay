use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

use super::{mock, param, path_of};
use crate::client::Gate;
use crate::ctx::Ctx;
use crate::error::Error;
use crate::http::{Response, mock::MockHttp};
use crate::igdb::{IGDB_FIELDS, Igdb, escape_apicalypse};
use crate::libretro::{LibDb, Libretro};
use crate::names::{clean_name, drop_disc_tag};
use crate::rawg::Rawg;
use crate::rdb::RdbRecord;
use crate::screenscraper::{ScreenScraper, ScreenScraperConfig};
use crate::tgdb::{TGDB_FLOOR, Tgdb};
use crate::types::*;
use crate::wikidata::{WikidataSource, parse_review};

fn query(console: &str, title: &str) -> Query {
    Query { console: console.into(), title: title.into(), ..Default::default() }
}

fn leak(what: &str, text: &str, secrets: &[&str]) {
    for s in secrets {
        assert!(s.is_empty() || !text.contains(s), "{what} holds a secret: {text}");
    }
}

#[test]
fn igdb() {
    let tokens = Arc::new(AtomicUsize::new(0));
    let expired = Arc::new(AtomicBool::new(false));
    let (t, e) = (tokens.clone(), expired.clone());
    let m = mock(move |req| match path_of(&req.url).as_str() {
        "/token" => {
            if param(req, "client_secret") != "the-secret" {
                return Response::new(403, "bad");
            }
            let n = t.fetch_add(1, Ordering::SeqCst) + 1;
            Response::new(200, format!("{{\"access_token\":\"tok{n}\",\"expires_in\":5000000}}"))
        }
        "/v4/games" => {
            if req.header("Client-ID") != "the-id" || !req.header("Authorization").starts_with("Bearer tok") {
                return Response::new(401, "no");
            }
            if e.swap(false, Ordering::SeqCst) {
                return Response::new(401, "expired");
            }
            Response::new(
                    200,
                    json!([{"id":7,"name":"Mega Game","url":"https://www.igdb.com/games/mega-game","summary":"<b>Words</b> about it","first_release_date":774662400,
                    "aggregated_rating":88.5,"aggregated_rating_count":4,"rating":71,"rating_count":200,"cover":{"image_id":"cov1"},"screenshots":[{"image_id":"s1"},{"image_id":"s2"}],"artworks":[{"image_id":"a1"}],
                    "genres":[{"name":"Platform"},{"name":"Adventure"}],"franchises":[{"name":"Mega"}],
                    "involved_companies":[{"company":{"name":"Maker"},"developer":true},{"company":{"name":"Seller"},"publisher":true}],
                    "multiplayer_modes":[{"offlinemax":4}],
                    "age_ratings":[{"organization":{"name":"ESRB"},"rating_category":{"rating":"T"}},{"organization":{"name":"PEGI"},"rating_category":{"rating":"12"}},{"organization":{"name":"CERO"},"rating_category":{"rating":"B"}},{"organization":{"name":"USK"},"rating_category":{"rating":"RP"}}]},
                    {"id":8,"name":"Mega Game 2"}])
                    .to_string(),
                )
        }
        _ => Response::new(404, ""),
    });
    let mk = |secret: &str| {
        Igdb::new(m.clone(), "the-id", secret).with_bases("http://igdb.test/token", "http://igdb.test/v4", "https://img.test")
    };
    let src = mk("the-secret");
    let ctx = Ctx::background();
    let inf = src.lookup(&ctx, &query("snes", "Mega Game")).unwrap();
    assert!(
        inf.id == "7"
            && inf.description == "Words about it"
            && inf.released == "1994-07-20"
            && inf.developer == "Maker"
            && inf.publisher == "Seller"
            && inf.players == 4
            && inf.franchise == "Mega",
        "{inf:?}"
    );
    assert!(
        inf.poster == "https://img.test/t_cover_big_2x/cov1.jpg" && inf.backdrop == "https://img.test/t_1080p/a1.jpg" && inf.art.len() == 3,
        "art {inf:?}"
    );
    assert!(
        inf.scores.len() == 2 && inf.scores[0].kind == "critic" && inf.scores[0].value == 88.5 && inf.scores[1].kind == "user",
        "{:?}",
        inf.scores
    );
    assert_eq!(inf.ages.len(), 3, "pending ratings aren't ratings: {:?}", inf.ages);
    assert!(inf.method == METHOD_NAME && inf.confidence == 92);
    // One token, reused.
    src.lookup(&ctx, &query("snes", "Mega Game")).unwrap();
    assert_eq!(tokens.load(Ordering::SeqCst), 1);
    // A token that stops working is replaced, once.
    expired.store(true, Ordering::SeqCst);
    src.lookup(&ctx, &query("snes", "Mega Game")).expect("after expiry");
    assert_eq!(tokens.load(Ordering::SeqCst), 2);
    assert!(matches!(src.lookup(&ctx, &query("snes", "Something Else")), Err(Error::NotFound)));
    assert!(!src.test(&ctx).unwrap().is_empty());
    assert!(matches!(mk("wrong").test(&ctx), Err(Error::Key)));
    let none = Igdb::new(m.clone(), "", "");
    assert!(matches!(none.test(&ctx), Err(Error::NotSet)));
}

#[test]
fn igdb_escapes_names() {
    assert_eq!(escape_apicalypse("a\"; fields *; \\"), "a\\\"; fields *; \\\\");
}

#[test]
fn rawg() {
    let m = mock(|req| {
        if param(req, "key") != "rawg-key" {
            return Response::new(401, "no");
        }
        match path_of(&req.url).as_str() {
            "/games" => Response::new(
                200,
                r#"{"results":[{"id":5,"slug":"mega-game","name":"Mega Game","released":"1994-03-02","background_image":"https://img.test/b.jpg","short_screenshots":[{"image":"https://img.test/b.jpg"},{"image":"https://img.test/s.jpg"}]}]}"#,
            ),
            "/games/5" => Response::new(
                200,
                r#"{"id":5,"slug":"mega-game","name":"Mega Game","released":"1994-03-02","background_image":"https://img.test/b.jpg","description":"<p>Hello</p>","description_raw":"Hello",
                "metacritic":81,"metacritic_url":"https://mc.test/x","rating":4.0,"rating_top":5,"ratings_count":10,"genres":[{"name":"Action"}],"developers":[{"name":"Maker"}],"publishers":[{"name":"Seller"}],"esrb_rating":{"name":"Everyone 10+"}}"#,
            ),
            "/platforms" => Response::new(200, r#"{"count":1}"#),
            _ => Response::new(404, ""),
        }
    });
    let src = Rawg::new(m, "rawg-key").with_base("http://rawg.test");
    let ctx = Ctx::background();
    let inf = src.lookup(&ctx, &query("snes", "Mega Game")).unwrap();
    assert!(
        inf.description == "Hello"
            && inf.developer == "Maker"
            && inf.publisher == "Seller"
            && inf.url == "https://rawg.io/games/mega-game"
            && inf.poster.is_empty()
            && inf.backdrop == "https://img.test/b.jpg",
        "{inf:?}"
    );
    assert!(
        inf.scores.len() == 2 && inf.scores[0].source == "Metacritic" && inf.scores[0].value == 81.0 && inf.scores[1].value == 80.0,
        "{:?}",
        inf.scores
    );
    assert!(inf.ages.len() == 1 && inf.ages[0].value == "E10+");
    assert!(inf.art.len() == 1 && inf.art[0].ref_ == "https://img.test/s.jpg", "{:?}", inf.art);
    // The allowance is respected: a spent meter stops requests before they're made.
    let spent = Arc::new(AtomicI64::new(0));
    let sp = spent.clone();
    src.set_meter(Some(Arc::new(move |n| {
        if sp.fetch_add(n, Ordering::SeqCst) + n > 1 {
            return Err(Error::RateLimited(crate::error::RateLimited {
                until: SystemTime::now() + Duration::from_secs(3600),
                why: "spent".into(),
            }));
        }
        Ok(())
    })));
    assert!(matches!(src.lookup(&ctx, &query("snes", "Mega Game")), Err(Error::RateLimited(_))), "past the allowance");
}

// A key in an address must not reach an error, however the request fails.
#[test]
fn keys_stay_out_of_errors() {
    let secrets = ["SECRETKEY", "SECRETUSER", "SECRETPASS", "SECRETDEV", "SECRETDEVPASS", "apikey", "devpassword"];
    for down in [false, true] {
        let m = mock(|_| Response::new(500, "boom"));
        m.down.store(down, Ordering::SeqCst);
        let srcs: Vec<(&str, Box<dyn Source>)> = vec![
            ("rawg", Box::new(Rawg::new(m.clone(), "SECRETKEY").with_base("http://x.test"))),
            ("tgdb", Box::new(Tgdb::new(m.clone(), "SECRETKEY").with_base("http://x.test"))),
            (
                "ss",
                Box::new(
                    ScreenScraper::new(
                        m.clone(),
                        ScreenScraperConfig {
                            user: "SECRETUSER".into(),
                            password: "SECRETPASS".into(),
                            dev_user: "SECRETDEV".into(),
                            dev_pass: "SECRETDEVPASS".into(),
                            ..Default::default()
                        },
                    )
                    .with_base("http://x.test"),
                ),
            ),
        ];
        let ctx = Ctx::background();
        for (name, src) in srcs {
            let q = Query { console: "snes".into(), title: "Mega Game".into(), crcs: vec![1], ..Default::default() };
            let err = src.lookup(&ctx, &q).expect_err(name);
            leak(&format!("{name} error"), &err.to_string(), &secrets);
            if let Err(e) = src.test(&ctx) {
                leak(&format!("{name} test error"), &e.to_string(), &secrets);
            }
        }
    }
}

#[test]
fn rate_limits_are_obeyed() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let m = mock(move |_| {
        h.fetch_add(1, Ordering::SeqCst);
        Response::new(429, "").with_header("Retry-After", "600")
    });
    let src = Rawg::new(m, "k").with_base("http://x.test");
    let ctx = Ctx::background();
    match src.lookup(&ctx, &query("", "A")) {
        Err(Error::RateLimited(r)) => assert!(r.until.duration_since(SystemTime::now()).unwrap() > Duration::from_secs(9 * 60)),
        e => panic!("{e:?}"),
    }
    // It isn't asked again until then.
    assert!(matches!(src.lookup(&ctx, &query("", "B")), Err(Error::RateLimited(_))));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[test]
fn pacing() {
    let g = Gate::new(Duration::from_millis(40));
    let began = Instant::now();
    for _ in 0..4 {
        g.wait(&Ctx::background()).unwrap();
    }
    assert!(began.elapsed() >= Duration::from_millis(110), "four requests in {:?}", began.elapsed());
    let ctx = Ctx::background();
    ctx.cancel();
    let g = Gate::new(Duration::from_secs(3600));
    g.wait(&Ctx::background()).unwrap();
    assert!(g.wait(&ctx).is_err(), "a cancelled wait carried on");
}

#[test]
fn tgdb() {
    let remaining = Arc::new(AtomicI64::new(3000));
    let r = remaining.clone();
    let m = mock(move |req| {
        if param(req, "apikey") != "tg-key" {
            return Response::new(403, "no");
        }
        let tail = format!(
            "\"remaining_monthly_allowance\":{},\"extra_allowance\":0,\"allowance_refresh_timer\":3600}}",
            r.load(Ordering::SeqCst)
        );
        let body = |b: &str| Response::new(200, format!("{b}{tail}"));
        match path_of(&req.url).as_str() {
            "/v1/Games/ByGameHash" => {
                if param(req, "hash") == "0000002a" && param(req, "filter[type]") == "crc" {
                    return body(
                        r#"{"code":200,"data":{"games":[{"id":3,"game_title":"Mega Game","release_date":"1994-01-01","overview":"Hello","players":2,"rating":"T - Teen","developers":[1],"publishers":[2],"genres":[3]}]},
                    "include":{"boxart":{"base_url":{"original":"https://img.test/"},"data":{"3":[{"type":"boxart","side":"front","filename":"f.jpg"},{"type":"fanart","filename":"fa.jpg"},{"type":"screenshot","filename":"s.jpg"}]}}},"#,
                    );
                }
                body(r#"{"code":200,"data":{"games":[]},"#)
            }
            "/v1.1/Games/ByGameName" => {
                body(r#"{"code":200,"data":{"games":[{"id":4,"game_title":"Other Name","alternates":["Plain Game"]}]},"#)
            }
            "/v1/Developers" => body(r#"{"code":200,"data":{"count":1,"developers":{"1":{"name":"Maker"}}},"#),
            "/v1/Publishers" => body(r#"{"code":200,"data":{"count":1,"publishers":{"2":{"name":"Seller"}}},"#),
            "/v1/Genres" => body(r#"{"code":200,"data":{"count":1,"genres":{"3":{"name":"Action"}}},"#),
            "/v1/API/Limit" => Response::new(200, r#"{"remaining_monthly_allowance":12,"extra_allowance":3}"#),
            _ => Response::new(200, ""),
        }
    });
    let src = Tgdb::new(m, "tg-key").with_base("http://tg.test");
    src.c_gap(Duration::from_millis(1));
    let ctx = Ctx::background();
    let inf = src.lookup(&ctx, &Query { console: "snes".into(), title: "x".into(), crcs: vec![42], ..Default::default() }).unwrap();
    assert!(
        inf.method == METHOD_CHECKSUM
            && inf.developer == "Maker"
            && inf.publisher == "Seller"
            && inf.poster == "https://img.test/f.jpg"
            && inf.backdrop == "https://img.test/fa.jpg"
            && inf.art.len() == 1
            && inf.players == 2
            && inf.ages.len() == 1,
        "{inf:?}"
    );
    // Another name it goes by counts.
    let inf = src.lookup(&ctx, &Query { console: "snes".into(), title: "Plain Game".into(), crcs: vec![1], ..Default::default() }).unwrap();
    assert!(inf.method == METHOD_NAME && inf.id == "4", "{inf:?}");
    assert!(src.test(&ctx).unwrap().contains("15"));
    // Running low on the allowance: stop, and leave the rest for the person's own use.
    remaining.store(TGDB_FLOOR - 1, Ordering::SeqCst);
    src.lookup(&ctx, &query("snes", "Plain Game")).expect("the request that found out");
    assert!(matches!(src.lookup(&ctx, &query("snes", "Plain Game")), Err(Error::RateLimited(_))), "after the floor");
}

#[test]
fn screen_scraper() {
    let bad = Arc::new(AtomicBool::new(false));
    let b = bad.clone();
    let m = mock(move |req| {
        if param(req, "devid") != "dev" || b.load(Ordering::SeqCst) {
            return Response::new(403, "");
        }
        match path_of(&req.url).as_str() {
            "/jeuInfos.php" => {
                if param(req, "crc") != "0000002A" && param(req, "gameid").is_empty() {
                    return Response::new(404, "");
                }
                Response::new(
                    200,
                    r#"{"response":{"jeu":{"id":"99","systeme":{"id":"4"},"noms":[{"region":"jp","text":"Nihon Name"},{"region":"us","text":"Mega Game"}],"synopsis":[{"langue":"fr","text":"Bonjour"},{"langue":"en","text":"<i>Hello</i>"}],
                    "dates":[{"region":"us","text":"1994-03-02"}],"editeur":{"text":"Seller"},"developpeur":{"text":"Maker"},"joueurs":{"text":"1-4"},"note":{"text":"16"},
                    "classifications":[{"type":"ESRB","text":"T"},{"type":"SS","text":"nope"}],
                    "genres":[{"noms":[{"langue":"en","text":"Action"}]}],
                    "medias":[{"type":"box-2D","region":"us","parent":"jeu"},{"type":"ss","parent":"jeu"},{"type":"sstitle","parent":"jeu"},{"type":"fanart","parent":"jeu"}]}}}"#,
                )
            }
            "/jeuRecherche.php" => Response::new(200, r#"{"response":{"jeux":[{"id":"5","noms":[{"region":"us","text":"By Name"}]}]}}"#),
            "/ssuserInfos.php" => Response::new(200, r#"{"response":{"ssuser":{"maxrequestsperday":"20000"}}}"#),
            _ => Response::new(200, ""),
        }
    });
    let src = ScreenScraper::new(
        m,
        ScreenScraperConfig {
            user: "me".into(),
            password: "pw".into(),
            dev_user: "dev".into(),
            dev_pass: "devpw".into(),
            ..Default::default()
        },
    )
    .with_base("http://ss.test");
    let ctx = Ctx::background();
    let inf = src
        .lookup(&ctx, &Query { console: "snes".into(), title: "whatever".into(), crcs: vec![42], size: 1024, ..Default::default() })
        .unwrap();
    assert!(
        inf.method == METHOD_CHECKSUM
            && inf.title == "Mega Game"
            && inf.description == "Hello"
            && inf.players == 4
            && inf.released == "1994-03-02",
        "{inf:?}"
    );
    assert!(inf.scores.len() == 1 && inf.scores[0].value == 80.0 && inf.ages.len() == 1);
    // Pictures are references. Nothing that gets stored holds a login.
    let stored = serde_json::to_string(&inf).unwrap();
    leak("what's stored", &stored, &["devpw", "pw\"", "devid", "sspassword", "ssid="]);
    assert_eq!(inf.poster, "ss:4:99:box-2D(us)");
    let u = src.picture_url(&inf.poster).unwrap().unwrap();
    assert!(u.contains("devpassword=devpw") && u.contains("media=box-2D%28us%29"), "{u}");
    // By name, when the checksum isn't known.
    let inf = src.lookup(&ctx, &Query { console: "snes".into(), title: "By Name".into(), crcs: vec![1], ..Default::default() }).unwrap();
    assert_eq!(inf.method, METHOD_NAME);
    // Candidates show no pictures, as their addresses would hold logins.
    let list = src.search(&ctx, "snes", "By Name").unwrap();
    assert!(list.len() == 1 && list[0].poster.is_empty(), "{list:?}");
    assert!(src.test(&ctx).unwrap().contains("20000"));
    bad.store(true, Ordering::SeqCst);
    assert!(matches!(src.test(&ctx), Err(Error::Key)));
}

#[test]
fn screen_scraper_needs_a_developer_id() {
    let m = mock(|_| Response::new(200, "{}"));
    let src = ScreenScraper::new(m, ScreenScraperConfig { user: "me".into(), password: "pw".into(), ..Default::default() });
    // A build without WITTYPLAY_SS_DEVID has none built in (the Go set DevID by linker flag).
    if crate::screenscraper::built_in_dev().0.is_empty() {
        assert!(!src.about().unavailable.is_empty(), "no reason given");
        assert!(matches!(src.lookup(&Ctx::background(), &query("", "x")), Err(Error::NotSet)));
    } else {
        assert!(src.about().unavailable.is_empty(), "a release has one built in");
    }
}

#[test]
fn wikidata_asks_in_bulk() {
    let (sparql, entities, wiki) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (s, e, w) = (sparql.clone(), entities.clone(), wiki.clone());
    let m = mock(move |req| match path_of(&req.url).as_str() {
        "/sparql" => {
            s.fetch_add(1, Ordering::SeqCst);
            let q = param(req, "query");
            assert!(q.contains("wd:Q183259") && !q.contains("wikibase:label"), "query: {q}");
            let rows: Vec<_> = (1..=60)
                .map(|i| json!({"game":{"value":format!("http://www.wikidata.org/entity/Q{}", 1000 + i)},"gameLabel":{"value":format!("Game Number {i}")},"wiki":{"value":format!("Game Number {i} (video game)")}}))
                .collect();
            Response::new(200, json!({"results":{"bindings":rows}}).to_string())
        }
        "/api" => {
            assert_eq!(param(req, "maxlag"), "5", "no maxlag: {}", req.url);
            assert_eq!(param(req, "action"), "wbgetentities", "unexpected: {}", req.url);
            let ids_s = param(req, "ids");
            let ids: Vec<&str> = ids_s.split('|').collect();
            assert!(ids.len() <= 50, "{} ids in one request", ids.len());
            if !param(req, "props").contains("claims") {
                return Response::new(
                    200,
                    r#"{"entities":{"Q500":{"id":"Q500","labels":{"en":{"value":"A Studio"}}},"Q501":{"id":"Q501","labels":{"mul":{"value":"platform video game"}}},"Q502":{"id":"Q502","labels":{"en":{"value":"Teen"}}},"Q503":{"id":"Q503","labels":{"en":{"value":"PEGI 12"}}},"Q504":{"id":"Q504","labels":{"en":{"value":"A Magazine"}}}}}"#,
                );
            }
            e.fetch_add(1, Ordering::SeqCst);
            let mut out = serde_json::Map::new();
            for id in ids {
                let n = id.trim_start_matches('Q');
                let n = n.strip_prefix("10").unwrap_or(n);
                out.insert(id.to_string(), json!({"id":id,"labels":{"mul":{"value":"Game Number"}},"sitelinks":{"enwiki":{"title":format!("Game Number {n} (video game)")}},"claims":{
                    "P577":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"time":"+1994-03-00T00:00:00Z"}}}}],
                    "P178":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"id":"Q500"}}}}],
                    "P136":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"id":"Q501"}}}}],
                    "P852":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"id":"Q502"}}}}],
                    "P908":[{"rank":"deprecated","mainsnak":{"datavalue":{"value":{"id":"Q999"}}}},{"rank":"normal","mainsnak":{"datavalue":{"value":{"id":"Q503"}}}}],
                    "P444":[{"rank":"normal","mainsnak":{"datavalue":{"value":"8/10"}},"qualifiers":{"P447":[{"datavalue":{"value":{"id":"Q504"}}}]}},{"rank":"normal","mainsnak":{"datavalue":{"value":"A+"}},"qualifiers":{"P447":[{"datavalue":{"value":{"id":"Q504"}}}]}}],
                    "P404":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"id":"Q208189"}}}}]}}));
            }
            Response::new(200, json!({"entities":out}).to_string())
        }
        "/wiki" => {
            w.fetch_add(1, Ordering::SeqCst);
            let ts = param(req, "titles");
            let titles: Vec<&str> = ts.split('|').collect();
            assert!(titles.len() <= 20, "{} titles in one request", titles.len());
            let pages: Vec<_> = titles.iter().map(|t| json!({"title":t,"extract":format!("<b>Summary</b> of {t}")})).collect();
            Response::new(200, json!({"query":{"pages":pages}}).to_string())
        }
        _ => Response::new(404, ""),
    });
    let dir = tempfile::tempdir().unwrap();
    let mk = || {
        WikidataSource::new(m.clone(), dir.path())
            .with_urls("http://wd.test/sparql", "http://wd.test/api", "http://wd.test/wiki")
            .with_gap(Duration::from_millis(1))
    };
    let src = mk();
    let ctx = Ctx::background();
    let qs: Vec<Query> = (1..=50).map(|i| query("snes", &format!("Game Number {i}"))).collect();
    src.prepare(&ctx, "snes", &qs).unwrap();
    for q in &qs {
        src.lookup(&ctx, q).unwrap_or_else(|e| panic!("{}: {e}", q.title));
    }
    // 50 games, one list, one batch of facts, three of summaries.
    assert_eq!((sparql.load(Ordering::SeqCst), entities.load(Ordering::SeqCst), wiki.load(Ordering::SeqCst)), (1, 1, 3));
    let inf = src.lookup(&ctx, &qs[0]).unwrap();
    assert!(inf.released == "1994-03" && inf.developer == "A Studio" && inf.genres == ["Platform"] && inf.players == 1, "{inf:?}");
    assert!(inf.method == METHOD_NAME && inf.confidence == 92 && inf.description.starts_with("Summary of"), "{inf:?}");
    assert!(inf.ages.len() == 2 && inf.ages[0].value == "T" && inf.ages[1].value == "12", "ages {:?}", inf.ages);
    assert!(inf.scores.len() == 1 && inf.scores[0].value == 80.0 && inf.scores[0].source == "A Magazine", "scores {:?}", inf.scores);
    // A restart uses the list on disk.
    mk().get_list(&ctx, "snes").unwrap();
    assert_eq!(sparql.load(Ordering::SeqCst), 1);
}

#[test]
fn wikidata_busy() {
    let m = mock(|_| Response::new(200, r#"{"error":{"code":"maxlag","info":"Waiting"}}"#));
    let dir = tempfile::tempdir().unwrap();
    let src = WikidataSource::new(m, dir.path()).with_urls("http://x.test", "http://x.test", "http://x.test");
    assert!(matches!(src.search_names(&Ctx::background(), "x"), Err(Error::RateLimited(_))));
}

#[test]
fn parse_review_cases() {
    for (inp, want) in
        [("8/10", 80.0), ("92/100", 92.0), ("37/40", 92.5), ("85%", 85.0), ("A+", 0.0), ("11/10", 0.0), ("4 stars", 0.0), ("", 0.0)]
    {
        assert_eq!(parse_review(inp), want, "{inp}");
    }
}

#[test]
fn every_console_can_be_named() {
    for c in [
        "nes", "snes", "n64", "gc", "wii", "wiiu", "gb", "gba", "nds", "3ds", "vb", "md", "sms", "gg", "segacd", "32x", "saturn", "dc",
        "ps1", "ps2", "psp", "ps3", "xbox", "switch", "pce", "a2600", "a5200", "a7800", "lynx", "jaguar", "ws", "ngp", "neogeo", "arcade",
    ] {
        assert!(crate::libretro::rdb_names(c).is_some(), "{c}");
        assert!(crate::platforms::platform_known(c), "{c} has a list but no platform numbers");
    }
}

fn libdb(recs: Vec<RdbRecord>) -> LibDb {
    let mut d = LibDb::default();
    for r in recs {
        d.add(r, 0);
    }
    d
}

fn preloaded(console: &str, d: LibDb) -> Libretro {
    let m: Arc<MockHttp> = mock(|_| Response::new(404, ""));
    let s = Libretro::new(m, "");
    s.preload(console, d);
    s
}

// A hack of a game keeps that game's code and header. It isn't that game, and shouldn't be named
// after it. An unhelpful file name has nothing to disagree with.
#[test]
fn cartridge_codes_are_checked_against_the_name() {
    let d = libdb(vec![
        RdbRecord { name: "Mega Racer 64 (USA)".into(), serial: "NMRE".into(), crc: 7, has_crc: true, ..Default::default() },
        RdbRecord { name: "Otra Carrera (Japan)".into(), crc: 9, has_crc: true, ..Default::default() },
    ]);
    let s = preloaded("n64", d);
    let ctx = Ctx::background();
    let find = |q: Query| -> (String, i32) {
        let q = Query { console: "n64".into(), ..q };
        match s.find(&ctx, &q) {
            Ok((d, i, _, conf)) => (d.recs[i as usize].name.clone(), conf),
            Err(_) => (String::new(), 0),
        }
    };
    let q = |title: &str, serial: &str, header: &str, alt: &[u32]| Query {
        title: title.into(),
        serial: serial.into(),
        header_title: header.into(),
        alt_crcs: alt.to_vec(),
        ..Default::default()
    };
    assert_eq!(find(q("Mega Racer 64 Fan Remix Deluxe Edition", "NMRE", "MEGA RACER 64", &[])).0, "", "a hack was named after its game");
    assert_eq!(find(q("Mega Racer 64", "NMRE", "", &[])).0, "Mega Racer 64 (USA)", "the code should count when the name agrees");
    assert_eq!(find(q("rom", "NMRE", "", &[])).0, "Mega Racer 64 (USA)", "a name that says nothing shouldn't count against it");
    assert_eq!(
        find(q("rom", "", "MEGA RACER 64", &[])).0,
        "Mega Racer 64 (USA)",
        "the header's name should do when the file's says nothing"
    );
    // Another version in the archive: known, but its name isn't this one's.
    let (got, conf) = find(q("A Racing Game", "", "", &[9]));
    assert!(got == "Otra Carrera (Japan)" && conf < crate::merge::RENAME_CONFIDENCE, "{got} {conf}");
    // The file's own name beats another version's checksum.
    assert_eq!(find(q("Mega Racer 64", "", "", &[9])).0, "Mega Racer 64 (USA)");
}

#[test]
fn clean_name_tidies_what_lists_leave_in() {
    for (inp, title, tags) in [
        ("Mega Game Rev PRG1", "Mega Game", "Rev PRG1"),
        ("Mega Game v1.0", "Mega Game", "v1.0"),
        ("Mega Game 2", "Mega Game 2", ""),
        ("000400000F700100 Mega Game (KTR-P-CAFE) (v2.2.0) (U)", "Mega Game", "v2.2.0, USA"),
        ("Mega Game (J) [!]", "Mega Game", "Japan"),
        ("Mega Game (JU)", "Mega Game", "Japan, USA"),
    ] {
        let (t, g) = clean_name(inp);
        assert_eq!((t.as_str(), g.as_str()), (title, tags), "{inp}");
    }
    assert_eq!(drop_disc_tag("USA, Disc 3, Rev 1"), "USA, Rev 1");
}

// The newer consoles' product codes, as the scan reads them from a file, find the record
// libretro's lists write them as. A disc's code is believed whatever the file is called.
#[test]
fn newer_consoles_match_by_serial() {
    for (console, list, ours) in
        [("ps3", "BLUS30000", "BLUS-30000"), ("xbox", "MS-004", "MS-004"), ("wiiu", "AXXE", "AXXE"), ("gc", "GXXE01", "GXXE01")]
    {
        let d = libdb(vec![RdbRecord { name: "Made Up Game (USA)".into(), serial: list.into(), ..Default::default() }]);
        let s = preloaded(console, d);
        let (d, i, method, _) = s
            .find(&Ctx::background(), &Query { console: console.into(), title: "game".into(), serial: ours.into(), ..Default::default() })
            .unwrap_or_else(|e| panic!("{console} {ours}: {e}"));
        assert!(method == METHOD_SERIAL && d.recs[i as usize].name == "Made Up Game (USA)", "{console} {ours}");
        assert!(crate::platforms::platform_known(console), "{console} has no platform numbers");
    }
}

fn dec<T: serde::de::DeserializeOwned>(raw: &str) -> T {
    serde_json::from_str(raw).unwrap()
}

#[test]
fn screen_scraper_titles() {
    use crate::screenscraper::SsGame;
    let m: Arc<MockHttp> = mock(|_| Response::new(404, ""));
    let ss = ScreenScraper::new(m, ScreenScraperConfig::default());
    for (name, raw, native, english) in [
        (
            "Japanese first",
            r#"{"noms":[{"region":"ss","text":"Mega Geemu"},{"region":"jp","text":"メガゲーム"},{"region":"us","text":"Mega Game"}],"dates":[{"region":"jp","text":"1990-01-02"},{"region":"us","text":"1991-05-01"}]}"#,
            "メガゲーム",
            "Mega Game",
        ),
        // Released in America first: the Japanese name is a translation, not the game's own.
        (
            "American first",
            r#"{"noms":[{"region":"jp","text":"メガゲーム"},{"region":"us","text":"Mega Game"}],"dates":[{"region":"us","text":"1990-01-02"},{"region":"jp","text":"1991-05-01"}]}"#,
            "",
            "Mega Game",
        ),
        ("no dates", r#"{"noms":[{"region":"wor","text":"Mega Geemu"},{"region":"jp","text":"メガゲーム"}]}"#, "メガゲーム", "Mega Geemu"),
        (
            "Japan only, written in Latin letters",
            r#"{"noms":[{"region":"jp","text":"Mega Geemu"}],"dates":[{"region":"jp","text":"1990"}]}"#,
            "",
            "",
        ),
        (
            "Europe's name when America has none",
            r#"{"noms":[{"region":"eu","text":"Mega Game EU"},{"region":"kr","text":"메가 게임"}],"dates":[{"region":"kr","text":"1999"}]}"#,
            "메가 게임",
            "Mega Game EU",
        ),
    ] {
        let inf = ss.info(&dec::<SsGame>(raw));
        assert_eq!((inf.native.as_str(), inf.english.as_str()), (native, english), "{name}");
    }
}

#[test]
fn other_sources_titles() {
    let m: Arc<MockHttp> = mock(|_| Response::new(404, ""));
    let g: crate::igdb::IgdbGame = dec(r#"{"id":1,"name":"Mega Game","alternative_names":[
        {"name":"Mega Geemu","comment":"Japanese title - romanization"},
        {"name":"メガゲーム・トランスレーテッド","comment":"Japanese title - translated"},
        {"name":"メガゲーム","comment":"Japanese title - original"}]}"#);
    let igdb = Igdb::new(m.clone(), "", "");
    let inf = igdb.info(&g);
    assert!(inf.native == "メガゲーム" && inf.english == "Mega Game" && inf.title == "Mega Game", "{inf:?}");
    // An original name in Latin letters isn't a name in another script.
    let g: crate::igdb::IgdbGame =
        dec(r#"{"id":2,"name":"Mega Game","alternative_names":[{"name":"Mega Spiel","comment":"Other Title - Original"}]}"#);
    assert_eq!(igdb.info(&g).native, "");
    // What's asked for includes the names.
    assert!(IGDB_FIELDS.contains("alternative_names.name,alternative_names.comment"));
    let g: crate::tgdb::TgdbGame = dec(r#"{"id":3,"game_title":"Mega Geemu","alternates":["Mega Game","メガゲーム"]}"#);
    let tg = Tgdb::new(m.clone(), "");
    let inf = tg.info(&Ctx::background(), &g, &crate::tgdb::TgdbAnswer::default());
    assert!(inf.native == "メガゲーム" && inf.english.is_empty(), "{inf:?}");
    let g: crate::rawg::RawgGame = dec(r#"{"id":4,"name":"Mega Game","alternative_names":["Mega Geemu","メガゲーム"]}"#);
    let inf = Rawg::new(m.clone(), "").info(&g);
    assert!(inf.native == "メガゲーム" && inf.english == "Mega Game", "{inf:?}");
    let wd = WikidataSource::new(m, "");
    let e: crate::wikidata::WdEntityData = dec(r#"{"id":"Q1","labels":{"en":{"value":"Mega Game"}},"claims":{
        "P1476":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"text":"メガゲーム","language":"ja"}}}}]}}"#);
    let inf = wd.info(&e);
    assert!(inf.native == "メガゲーム" && inf.english == "Mega Game", "{inf:?}");
    // A title in the game's own Latin letters isn't one in another script.
    let e: crate::wikidata::WdEntityData = dec(r#"{"id":"Q2","labels":{"en":{"value":"Mega Game"}},"claims":{
        "P1476":[{"rank":"normal","mainsnak":{"datavalue":{"value":{"text":"Mega Game","language":"en"}}}}]}}"#);
    assert_eq!(wd.info(&e).native, "");
}
