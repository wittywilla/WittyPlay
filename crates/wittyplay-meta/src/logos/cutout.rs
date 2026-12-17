//! Takes a picture's plain background away.

use std::io::Cursor;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, ImageReader, RgbaImage};

/// A Commons thumbnail is far smaller; anything bigger isn't worth the memory on a small server.
const MAX_CUT_OUT_PIXELS: u64 = 4096 * 4096;
/// How far from the background's colour, at most, on any of red, green and blue (0 to 255), a pixel
/// is still background: strict, so light plastic is never taken. A JPEG's white is within it.
const CUT_BACKGROUND: i32 = 12;
/// How flat a pocket of background the edge can't reach must be: its pixels' average distance, in
/// tenths (an average of 2.5).
const CUT_POCKET_FLAT: usize = 25;
/// How light a speck in the background is, at most, to be taken as background.
const CUT_SPECK: u8 = 48;
/// How alike the edge must be: this share of it within `EDGE_LIMIT` of its middle colour.
const EDGE_SHARE: f64 = 0.82;
const EDGE_LIMIT: i32 = 28;

type Px = [u8; 4];

/// The most either of red, green or blue differs.
fn far(a: Px, b: Px) -> i32 {
    (0..3).map(|i| (a[i] as i32 - b[i] as i32).abs()).max().unwrap_or(0)
}

/// Takes the background's share out of a colour that is `a` of the picture and the rest of it
/// background: c = a*picture + (1-a)*background.
fn unmix(c: u8, bg: u8, a: f64) -> u8 {
    let v = (c as f64 - (1.0 - a) * bg as f64) / a;
    if v < 0.0 {
        0
    } else if v > 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

/// The colour round the picture's edge, if nearly all of the edge is that one colour and it isn't
/// see-through already.
fn plain_edge(p: &RgbaImage) -> (Px, bool) {
    let (w, h) = (p.width(), p.height());
    let mut edge: Vec<Px> = Vec::with_capacity((w * 2 + h * 2) as usize);
    for x in 0..w {
        edge.push(p.get_pixel(x, 0).0);
        edge.push(p.get_pixel(x, h - 1).0);
    }
    for y in 1..h.saturating_sub(1) {
        edge.push(p.get_pixel(0, y).0);
        edge.push(p.get_pixel(w - 1, y).0);
    }
    let mid = |k: usize| {
        let mut v: Vec<u8> = edge.iter().map(|c| c[k]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    };
    let bg = [mid(0), mid(1), mid(2), mid(3)];
    if bg[3] < 250 {
        return (bg, false);
    }
    let near = edge.iter().filter(|c| far(**c, bg) <= EDGE_LIMIT).count();
    (bg, near as f64 >= EDGE_SHARE * edge.len() as f64)
}

/// Takes a picture's plain background away: most photos of a console's hardware on Wikimedia
/// Commons are shot on white, which reads as a white box on WittyPlay's dark pages. It looks at the
/// colour all round the picture's edge, and only when nearly all of it is one plain colour does it
/// fill inward from the edge through pixels nearly exactly that colour, making them transparent,
/// and take big flat pockets of it the edge can't reach (inside a cord's loop). The limit is strict,
/// so it stops at a light grey or cream console rather than seeping into it. The picture's own edge
/// pixels get the share of opacity their colour says they have, against the picture's colour just
/// inside, with the background's colour taken out, so the edge is soft and has no white fringe.
///
/// `Ok(None)` when the picture is left as it is: its edge isn't one plain colour (a photo taken in
/// a room), it's already transparent there, or nearly all of it would go. An error when it isn't a
/// picture that can be read.
pub fn cut_out(src: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let rd = || ImageReader::new(Cursor::new(src)).with_guessed_format().map_err(|e| e.to_string());
    let (cw, ch) = rd()?.into_dimensions().map_err(|e| e.to_string())?;
    if cw < 8 || ch < 8 || cw as u64 * ch as u64 > MAX_CUT_OUT_PIXELS {
        return Ok(None);
    }
    let img = rd()?.decode().map_err(|e| e.to_string())?;
    let mut pix = img.to_rgba8();
    let (w, h) = (pix.width() as usize, pix.height() as usize);
    let (bg, plain) = plain_edge(&pix);
    if !plain {
        return Ok(None);
    }
    let n = w * h;
    let at = |pix: &RgbaImage, i: usize| -> Px {
        let o = i * 4;
        let p = pix.as_raw();
        [p[o], p[o + 1], p[o + 2], p[o + 3]]
    };
    let dist: Vec<u8> = (0..n).map(|i| far(at(&pix, i), bg) as u8).collect();
    let near4 = |i: usize, out: &mut [usize; 4]| -> usize {
        let (x, y) = (i % w, i / w);
        let mut k = 0;
        if x > 0 {
            out[k] = i - 1;
            k += 1;
        }
        if x < w - 1 {
            out[k] = i + 1;
            k += 1;
        }
        if y > 0 {
            out[k] = i - w;
            k += 1;
        }
        if y < h - 1 {
            out[k] = i + w;
            k += 1;
        }
        k
    };
    let is_bg = |i: usize| dist[i] as i32 <= CUT_BACKGROUND;

    // The background: from every edge pixel that is it, inward through pixels that are nearly
    // exactly its colour. A strict limit, so light plastic (a cream console, a grey one) is never
    // taken, however close to white it is.
    let mut gone = vec![false; n];
    let mut seeds: Vec<usize> = Vec::new();
    let mut add_seed = |i: usize, gone: &mut Vec<bool>| {
        if is_bg(i) && !gone[i] {
            gone[i] = true;
            seeds.push(i);
        }
    };
    for x in 0..w {
        add_seed(x, &mut gone);
        add_seed((h - 1) * w + x, &mut gone);
    }
    for y in 0..h {
        add_seed(y * w, &mut gone);
        add_seed(y * w + w - 1, &mut gone);
    }
    let mut stack = seeds;
    let mut nb = [0usize; 4];
    while let Some(i) = stack.pop() {
        let k = near4(i, &mut nb);
        for &j in &nb[..k] {
            if !gone[j] && is_bg(j) {
                gone[j] = true;
                stack.push(j);
            }
        }
    }

    // Pockets of background the edge can't reach: inside a loop or arch of a controller's cord,
    // between a controller and the console. Only ones as flat as a studio's backdrop (on average
    // within 2.5 of its colour: a white label or button has shading of its own) and not tiny.
    let mut seen = vec![false; n];
    let min_pocket = 48.max(n / 4000);
    for i in 0..n {
        if gone[i] || seen[i] || !is_bg(i) {
            continue;
        }
        let mut members: Vec<usize> = Vec::new();
        let mut q = vec![i];
        seen[i] = true;
        let mut sum = 0usize;
        while let Some(k) = q.pop() {
            members.push(k);
            sum += dist[k] as usize;
            let c = near4(k, &mut nb);
            for &j in &nb[..c] {
                if !seen[j] && !gone[j] && is_bg(j) {
                    seen[j] = true;
                    q.push(j);
                }
            }
        }
        if members.len() >= min_pocket && sum * 10 <= members.len() * CUT_POCKET_FLAT {
            for k in members {
                gone[k] = true;
            }
        }
    }

    // Specks: a few light pixels left in the background where a JPEG's noise went just past the
    // limit. A small island of light pixels with background all round it is background too.
    let mut seen = vec![false; n];
    let max_speck = 6.max(n / 40000);
    for i in 0..n {
        if gone[i] || seen[i] {
            continue;
        }
        let mut members: Vec<usize> = Vec::new();
        let mut q = vec![i];
        seen[i] = true;
        let mut light = true;
        while !q.is_empty() && members.len() <= max_speck {
            let k = q.pop().unwrap_or(0);
            members.push(k);
            light = light && dist[k] <= CUT_SPECK;
            let c = near4(k, &mut nb);
            for &j in &nb[..c] {
                if !seen[j] && !gone[j] {
                    seen[j] = true;
                    q.push(j);
                }
            }
        }
        if q.is_empty() && members.len() <= max_speck && light {
            for k in members {
                gone[k] = true;
            }
        }
    }

    let count = gone.iter().filter(|g| **g).count();
    // Nothing to take, or nearly everything: either way the picture is better as it is.
    if count * 100 < n * 2 || count * 100 > n * 96 {
        return Ok(None);
    }

    // The edge: each pixel of the picture beside the background is partly background (a photo's
    // edge blends the two). How much is read from its colour against the picture's own colour just
    // inside it: a mid-grey pixel beside a black controller is half see-through, with the white
    // taken out, so there's no white fringe; a light pixel beside light plastic stays as it is.
    let edge = |i: usize| -> bool {
        if gone[i] {
            return false;
        }
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                let (xx, yy) = (x + dx, y + dy);
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h && gone[yy as usize * w + xx as usize] {
                    return true;
                }
            }
        }
        false
    };
    let mut alpha: Vec<f64> = gone.iter().map(|g| if *g { 0.0 } else { 1.0 }).collect();
    for i in 0..n {
        if !edge(i) {
            continue;
        }
        // The picture's own colour here: the farthest from the background within two pixels.
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        let mut inside = 0i32;
        for dy in -2i64..=2 {
            for dx in -2i64..=2 {
                let (xx, yy) = (x + dx, y + dy);
                if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h && !gone[yy as usize * w + xx as usize] {
                    inside = inside.max(dist[yy as usize * w + xx as usize] as i32);
                }
            }
        }
        if inside <= CUT_BACKGROUND {
            continue;
        }
        let a = (dist[i] as i32 - CUT_BACKGROUND) as f64 / (inside - CUT_BACKGROUND) as f64;
        if a < 1.0 {
            alpha[i] = a.max(0.0);
        }
    }
    let original = pix.clone();
    let raw: &mut [u8] = &mut pix;
    for (i, &a) in alpha.iter().enumerate() {
        let o = i * 4;
        if a <= 0.02 {
            raw[o + 3] = 0;
        } else if a < 0.98 {
            let c = at(&original, i);
            raw[o] = unmix(c[0], bg[0], a);
            raw[o + 1] = unmix(c[1], bg[1], a);
            raw[o + 2] = unmix(c[2], bg[2], a);
            raw[o + 3] = (a * c[3] as f64) as u8;
        }
    }
    let mut buf = Vec::new();
    PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Adaptive)
        .write_image(pix.as_raw(), w as u32, h as u32, ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(Some(buf))
}
