// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `sheet` lays pictures out in pairs, for comparing what the core made with what the browser showed
//! by eye: `wittyplay-probe sheet out.png a.png b.png c.png d.png`. `cia` copies the program out of
//! a 3DS install package, as the server does when one is played.

use std::path::Path;

use image::{ImageFormat, Rgba, RgbaImage};
use wittyplay_core::threeds::inspect_3ds;

const CELL_W: u32 = 640;
const CELL_H: u32 = 480;
const GAP: u32 = 8;
const PER_ROW: u32 = 2;
const BACKGROUND: Rgba<u8> = Rgba([40, 40, 40, 255]);

/// Where one picture goes on the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// The cell's left edge.
    pub x0: u32,
    /// The cell's top edge.
    pub y0: u32,
    /// The picture's width as drawn.
    pub w: u32,
    /// The picture's height as drawn.
    pub h: u32,
    /// How many times larger it's drawn.
    pub scale: f64,
}

/// The size of the whole sheet for this many pictures.
pub fn sheet_size(n: u32) -> (u32, u32) {
    let rows = n.div_ceil(PER_ROW);
    (PER_ROW * CELL_W + (PER_ROW + 1) * GAP, rows * CELL_H + (rows + 1) * GAP)
}

/// Where the `i`th picture of this size goes. It's a whole number of times larger, or smaller to
/// fit: nearest, so nothing is hidden.
pub fn place(i: u32, width: u32, height: u32) -> Cell {
    let x0 = GAP + (i % PER_ROW) * (CELL_W + GAP);
    let y0 = GAP + (i / PER_ROW) * (CELL_H + GAP);
    let mut scale = (f64::from(CELL_W) / f64::from(width)).min(f64::from(CELL_H) / f64::from(height));
    if scale >= 1.0 {
        scale = scale.floor();
    }
    Cell { x0, y0, w: (f64::from(width) * scale) as u32, h: (f64::from(height) * scale) as u32, scale }
}

/// Lays pictures out in a PNG file.
pub fn sheet(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: sheet out.png picture...".into());
    }
    let n = u32::try_from(args.len() - 1).map_err(|_| "too many pictures".to_string())?;
    let (w, h) = sheet_size(n);
    let mut out = RgbaImage::from_pixel(w, h, BACKGROUND);
    for (i, name) in args[1..].iter().enumerate() {
        let img = image::open(name).map_err(|e| format!("{name}: {e}"))?.to_rgba8();
        if img.width() == 0 || img.height() == 0 {
            return Err(format!("{name}: the picture is empty"));
        }
        let c = place(i as u32, img.width(), img.height());
        for y in 0..c.h {
            for x in 0..c.w {
                let (sx, sy) = ((f64::from(x) / c.scale) as u32, (f64::from(y) / c.scale) as u32);
                out.put_pixel(c.x0 + x, c.y0 + y, *img.get_pixel(sx.min(img.width() - 1), sy.min(img.height() - 1)));
            }
        }
    }
    let mut f = std::fs::File::create(&args[0]).map_err(|e| format!("{}: {e}", args[0]))?;
    out.write_to(&mut f, ImageFormat::Png).map_err(|e| e.to_string())
}

/// Copies the program out of a 3DS install package.
pub fn cia(args: &[String]) -> Result<(), String> {
    if args.len() != 2 {
        return Err("usage: cia from.cia to.cxi".into());
    }
    inspect_3ds(Path::new(&args[0]))?.copy_program(&args[0], &args[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testcia::{TEST_PROGRAM_ID, build_cia, build_ncch};

    #[test]
    fn the_sheet_has_room_for_two_a_row_with_a_gap_all_round() {
        assert_eq!(sheet_size(1), (2 * 640 + 3 * 8, 480 + 2 * 8));
        assert_eq!(sheet_size(2), sheet_size(1));
        assert_eq!(sheet_size(3), (1304, 2 * 480 + 3 * 8));
        assert_eq!(sheet_size(4), sheet_size(3));
        assert_eq!(sheet_size(5).1, 3 * 480 + 4 * 8);
    }

    #[test]
    fn pictures_go_left_to_right_then_down() {
        assert_eq!((place(0, 640, 480).x0, place(0, 640, 480).y0), (8, 8));
        assert_eq!((place(1, 640, 480).x0, place(1, 640, 480).y0), (656, 8));
        assert_eq!((place(2, 640, 480).x0, place(2, 640, 480).y0), (8, 496));
        assert_eq!((place(3, 640, 480).x0, place(3, 640, 480).y0), (656, 496));
    }

    #[test]
    fn a_small_picture_is_a_whole_number_of_times_larger() {
        let c = place(0, 256, 224);
        assert_eq!(c.scale, 2.0, "640/256 is 2.5 and 480/224 is 2.14: two");
        assert_eq!((c.w, c.h), (512, 448));
        let c = place(0, 320, 240);
        assert_eq!((c.scale, c.w, c.h), (2.0, 640, 480));
        let c = place(0, 160, 144);
        assert_eq!(c.scale, 3.0);
        assert_eq!((c.w, c.h), (480, 432));
    }

    #[test]
    fn a_large_picture_is_made_smaller_to_fit_and_a_fitting_one_is_left_alone() {
        let c = place(0, 1280, 960);
        assert_eq!((c.scale, c.w, c.h), (0.5, 640, 480));
        let c = place(0, 1920, 1080);
        assert!(c.w <= 640 && c.h <= 480 && c.w >= 639);
        let c = place(0, 640, 480);
        assert_eq!((c.scale, c.w, c.h), (1.0, 640, 480));
    }

    fn save(dir: &tempfile::TempDir, name: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> String {
        let img = RgbaImage::from_fn(w, h, |x, y| Rgba(f(x, y)));
        let p = dir.path().join(name);
        img.save_with_format(&p, ImageFormat::Png).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn a_sheet_holds_each_picture_in_its_cell_on_the_dark_background() {
        let dir = tempfile::tempdir().unwrap();
        let a = save(&dir, "a.png", 320, 240, |x, _| if x < 160 { [255, 0, 0, 255] } else { [0, 255, 0, 255] });
        let b = save(&dir, "b.png", 1280, 960, |_, y| if y < 480 { [0, 0, 255, 255] } else { [255, 255, 0, 255] });
        let c = save(&dir, "c.png", 2, 2, |x, y| [(x * 100) as u8, (y * 100) as u8, 7, 255]);
        let out = dir.path().join("sheet.png").to_string_lossy().into_owned();
        sheet(&[out.clone(), a, b, c]).unwrap();
        let s = image::open(&out).unwrap().to_rgba8();
        assert_eq!((s.width(), s.height()), sheet_size(3));
        assert_eq!(*s.get_pixel(0, 0), BACKGROUND);
        // The first: doubled, so the colour change falls at 320 in from its cell's edge.
        assert_eq!(*s.get_pixel(8 + 319, 8 + 10), Rgba([255, 0, 0, 255]));
        assert_eq!(*s.get_pixel(8 + 320, 8 + 10), Rgba([0, 255, 0, 255]));
        // The second: halved, from the second cell.
        assert_eq!(*s.get_pixel(656 + 5, 8 + 239), Rgba([0, 0, 255, 255]));
        assert_eq!(*s.get_pixel(656 + 5, 8 + 240), Rgba([255, 255, 0, 255]));
        // The third: 2x2 made 240 times larger would be 480 wide: a whole-number scale of 240 gives 480x480.
        assert_eq!(*s.get_pixel(8, 496), Rgba([0, 0, 7, 255]));
        assert_eq!(*s.get_pixel(8 + 479, 496 + 479), Rgba([100, 100, 7, 255]));
        assert_eq!(*s.get_pixel(8 + 480, 496), BACKGROUND, "nothing is drawn past the picture");
    }

    #[test]
    fn a_sheet_needs_pictures_it_can_read() {
        assert_eq!(sheet(&["out.png".into()]).unwrap_err(), "usage: sheet out.png picture...");
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        let err = sheet(&[dir.path().join("o.png").to_string_lossy().into_owned(), bad.to_string_lossy().into_owned()]).unwrap_err();
        assert!(err.contains("bad.png"), "{err}");
    }

    #[test]
    fn a_package_has_its_program_copied_out_and_anything_else_is_refused() {
        assert_eq!(cia(&["a".into()]).unwrap_err(), "usage: cia from.cia to.cxi");
        let dir = tempfile::tempdir().unwrap();
        let ncch = build_ncch(TEST_PROGRAM_ID);
        let from = dir.path().join("a.cia");
        std::fs::write(&from, build_cia(&ncch, TEST_PROGRAM_ID, None)).unwrap();
        let to = dir.path().join("a.cxi");
        cia(&[from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(&std::fs::read(&to).unwrap()[0x100..0x104], b"NCCH");
        // A program that is already a file of its own has nothing to copy out.
        assert!(cia(&[to.to_string_lossy().into_owned(), dir.path().join("b.cxi").to_string_lossy().into_owned()]).is_err());
    }
}
