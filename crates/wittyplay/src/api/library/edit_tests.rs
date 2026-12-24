// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's edit and artwork routes, with a fake server, a fake source and a fake network.

use super::*;
use crate::meta_sources::{Builder, Built};
use crate::testhost::serve;
use crate::worker::Worker;
use std::sync::Mutex;
use witty::host::{GetItemParams, HostApi, ItemFile, ItemPictures, PictureMade};
use wittyplay_meta::http::Response as Fetched;
use wittyplay_meta::http::mock::MockHttp;
use wittyplay_meta::types::{About, Candidate, Info, Query as Asked, Source};
use wittyplay_meta::{Ctx, Error as MetaError};

#[derive(Default)]
struct Told {
    patches: Vec<ItemPatch>,
    images: Vec<(String, usize)>,
}

#[derive(Clone, Default)]
struct Server(Arc<Mutex<Told>>);

fn png() -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    b.extend_from_slice(&[0; 32]);
    b
}

fn game() -> Item {
    let mut it = Item {
        id: "5".into(),
        library: "1".into(),
        kind: "game".into(),
        module: Some("wittyplay".into()),
        module_kind: Some("game".into()),
        title: "Alpha Quest".into(),
        ..Default::default()
    };
    it.files.push(ItemFile { path: "snes/Alpha Quest.sfc".into(), ..Default::default() });
    it.fields.insert(crate::gameitem::FIELD_CONSOLE.into(), "snes".into());
    it.pictures = Some(ItemPictures { poster: Some("p1".into()), ..Default::default() });
    it
}

impl HostApi for Server {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _: GetItemParams) -> Result<Item, Problem> {
        if id == "5" { Ok(game()) } else { Err(Problem::new(404, "WM404", "no", "")) }
    }
    async fn update_item(&self, (): (), _: String, body: ItemPatch) -> Result<Item, Problem> {
        self.0.lock().unwrap().patches.push(body);
        Ok(game())
    }
    async fn put_item_picture(&self, (): (), _: HeaderMap, _: String, kind: String, data: Vec<u8>) -> Result<PictureMade, Problem> {
        self.0.lock().unwrap().images.push((kind, data.len()));
        Ok(PictureMade { id: "p2".into() })
    }
    async fn get_picture(&self, (): (), _: HeaderMap, id: String) -> Result<Response, Problem> {
        assert_eq!(id, "p1");
        Ok(png().into_response())
    }
}

/// A source with a picture for the game, or one that can't answer.
struct Fake {
    down: bool,
}

impl Source for Fake {
    fn about(&self) -> About {
        About {
            id: if self.down { "rawg".into() } else { "igdb".into() },
            name: if self.down { "Down DB".into() } else { "Fake DB".into() },
            ..Default::default()
        }
    }
    fn lookup(&self, _: &Ctx, _: &Asked) -> wittyplay_meta::error::Result<Info> {
        if self.down {
            return Err(MetaError::other("the service is down"));
        }
        Ok(Info {
            id: "42".into(),
            poster: "https://example.org/poster.png".into(),
            more_posters: vec!["https://example.org/other.png".into()],
            backdrop: "https://example.org/back.png".into(),
            ..Default::default()
        })
    }
    fn search(&self, _: &Ctx, _: &str, _: &str) -> wittyplay_meta::error::Result<Vec<Candidate>> {
        Ok(vec![])
    }
    fn fetch(&self, ctx: &Ctx, _: &str, _: &str) -> wittyplay_meta::error::Result<Info> {
        self.lookup(ctx, &Asked::default())
    }
    fn test(&self, _: &Ctx) -> wittyplay_meta::error::Result<String> {
        Ok(String::new())
    }
}

struct Rig {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    app: Arc<App>,
    host: HostClient,
    server: Server,
}

async fn rig() -> Rig {
    let server = Server::default();
    let (dir, host) = serve(server.clone()).await;
    let data = tempfile::tempdir().unwrap();
    let app = Arc::new(App::new(Some(data.path().to_path_buf())));
    let builder: Builder =
        Arc::new(|_| -> Built { (vec![Arc::new(Fake { down: false }) as Arc<dyn Source>, Arc::new(Fake { down: true })], None) });
    let net = Arc::new(MockHttp::new(|_| Fetched { status: 200, headers: vec![], body: png() }));
    let worker = Worker::new(app.clone(), host.clone(), tokio::runtime::Handle::current(), net, Some(builder));
    worker.hold();
    app.worker_slot().set(worker).ok();
    Rig { _dirs: (dir, data), app, host, server }
}

fn admin() -> Who {
    Who { id: 1, admin: true, ..Default::default() }
}

/// The picture in use and the sources' pictures are offered, and a source that is down is named.
#[tokio::test]
async fn artwork_lists_what_there_is_to_choose() {
    let r = rig().await;
    let (s, v) = do_artwork(&r.app, &r.host, &admin(), 5, "poster").await.unwrap();
    assert_eq!(s, 200);
    let list: Vec<(&str, &str)> =
        v["candidates"].as_array().unwrap().iter().map(|c| (c["source"].as_str().unwrap(), c["url"].as_str().unwrap())).collect();
    assert_eq!(list[0], ("current", "/items/5/artwork/file?ref=current%3Aposter"));
    assert_eq!(list[1], ("Fake DB", "/items/5/artwork/file?ref=https%3A%2F%2Fexample.org%2Fposter.png"));
    assert_eq!(list.len(), 3, "{list:?}");
    assert_eq!(v["warning"], "Down DB couldn't answer just now.");
    assert_eq!(do_artwork(&r.app, &r.host, &admin(), 5, "logo").await.unwrap_err().status, 400);
    assert_eq!(do_artwork(&r.app, &r.host, &admin(), 9, "poster").await.unwrap_err().status, 404);
    assert_eq!(do_artwork(&r.app, &r.host, &Who { id: 2, ..Default::default() }, 5, "poster").await.unwrap_err().status, 403);
}

/// A listed picture can be loaded; nobody but an administrator may, and only real pictures are sent.
#[tokio::test]
async fn artwork_file_sends_the_picture() {
    let r = rig().await;
    for reference in ["current:poster", "https://example.org/poster.png"] {
        assert_eq!(do_artwork_file(&r.app, &r.host, &admin(), 5, reference).await.unwrap(), png(), "{reference}");
    }
    for reference in ["current:backdrop", "beside:secret.sfc", "file:///etc/passwd", ""] {
        assert_eq!(do_artwork_file(&r.app, &r.host, &admin(), 5, reference).await.unwrap_err().status, 404, "{reference}");
    }
    let other = Who { id: 2, ..Default::default() };
    assert_eq!(do_artwork_file(&r.app, &r.host, &other, 5, "current:poster").await.unwrap_err().status, 403);
}

/// What an administrator types and picks goes to the server's item and is theirs from then on.
#[tokio::test]
async fn put_item_keeps_an_administrators_choice() {
    let r = rig().await;
    let raw = br#"{"title":"Mine","year":null,"overview":"Words.","genres":["Puzzle"],"contentRating":"E","poster":"/items/5/artwork/file?ref=https%3A%2F%2Fexample.org%2Fposter.png","backdrop":"https://example.org/back.png"}"#;
    let (s, v) = do_put_item(&r.app, &r.host, &r.host, &admin(), 5, raw).await.unwrap();
    assert_eq!((s, v["id"].clone()), (200, json!(5)));
    {
        let told = r.server.0.lock().unwrap();
        let p = &told.patches[0];
        assert_eq!((p.title.as_deref(), p.year), (Some("Mine"), Some(0)));
        assert_eq!(p.fields["wittyplay.overview"], "Words.");
        assert_eq!(p.fields["wittyplay.genres"], json!(["Puzzle"]));
        assert_eq!(p.fields["wittyplay.contentRating"], "E");
        assert_eq!(told.images, vec![("backdrop".to_string(), png().len()), ("poster".to_string(), png().len())]);
    }
    let row = r.app.game_row(5).unwrap().unwrap();
    for f in ["title", "year", "overview", "genres", "contentRating", "poster", "backdrop"] {
        assert!(row.edited.contains(f), "{f} is not marked as theirs: {:?}", row.edited);
    }
    assert_eq!(row.poster_ref, "https://example.org/poster.png");
}

/// Refusals change nothing: not an administrator, a field that isn't one, a picture that isn't one.
#[tokio::test]
async fn put_item_refuses() {
    let r = rig().await;
    let other = Who { id: 2, ..Default::default() };
    assert_eq!(do_put_item(&r.app, &r.host, &r.host, &other, 5, br#"{"title":"x"}"#).await.unwrap_err().status, 403);
    for raw in [r#"{"title":""}"#, r#"{"path":"x"}"#, r#"{"year":"1990"}"#, r#"{"title":"x","poster":"file:///x"}"#, "nope"] {
        assert_eq!(do_put_item(&r.app, &r.host, &r.host, &admin(), 5, raw.as_bytes()).await.unwrap_err().status, 400, "{raw}");
    }
    let told = r.server.0.lock().unwrap();
    assert!(told.patches.is_empty() && told.images.is_empty());
}
