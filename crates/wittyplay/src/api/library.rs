// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The library and metadata routes: what a person keeps about a game, brand logos, console photos,
//! game pictures, what is found out about games and how, and putting a games library right (Go's
//! api/gamemeta.go, gamelogos.go, consolephotos.go, gamepictures.go, gamedetails.go, gamesources.go,
//! gamerefresh.go and games_review.go).

pub mod details;
pub mod edit;
pub mod logos;
pub mod meta;
pub mod photos;
pub mod pictures;
pub mod regions;
pub mod review;

use crate::app::App;
use std::sync::Arc;
use witty::web::{Response, Router, StatusCode, header};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .merge(meta::routes())
        .merge(logos::routes())
        .merge(pictures::routes())
        .merge(details::routes())
        .merge(edit::routes())
        .merge(review::routes())
        .merge(regions::routes())
        .merge(photos::routes())
}

/// What a picture's own bytes say it is, for the kinds a browser shows.
pub fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Sends a picture from the module's own folder as what its bytes say it is, or 404 (Go's
/// servePicture). Anything that isn't a picture is not sent.
pub fn serve_picture(file: &std::path::Path, cache: &str) -> Response {
    let no = || crate::web::Fail::not_found("no such picture").into_response_();
    let Ok(b) = std::fs::read(file) else { return no() };
    serve_bytes(b, cache)
}

/// [`serve_picture`] for a picture already read.
pub fn serve_bytes(b: Vec<u8>, cache: &str) -> Response {
    let Some(ct) = image_type(&b) else { return crate::web::Fail::not_found("no such picture").into_response_() };
    let len = b.len().to_string();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, ct.to_string()),
            (header::CACHE_CONTROL, cache.to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CONTENT_LENGTH, len),
        ],
        b,
    )
        .into_response_()
}

trait Respond {
    fn into_response_(self) -> Response;
}

impl<T: witty::web::IntoResponse> Respond for T {
    fn into_response_(self) -> Response {
        witty::web::IntoResponse::into_response(self)
    }
}

#[cfg(test)]
mod tests {
    use super::image_type;

    /// Pictures are known by their bytes, not their names.
    #[test]
    fn pictures_by_their_bytes() {
        assert_eq!(image_type(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0]), Some("image/png"));
        assert_eq!(image_type(b"<svg>"), None);
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
    }
}
