//! Pictures of the map for one that reads them to tell where things are,
//! such as a model playtesting: the minimap's, and an
//! [overhead](super::overhead) one, square, with x running right and y up,
//! under a grid labelled in the metres orders take, along the top and
//! left in a margin of their own.

/// The picture's map, in pixels each way.
pub(super) const SIDE: usize = 512;
/// The margin the labels take above and left of the map.
const MARGIN: usize = 36;

/// `map`, RGBA pixels [`SIDE`] each way of a square `across` metres wide
/// whose bottom left is at `origin`, under a grid, in a picture
/// [`MARGIN`] wider and taller, with the grid's step in metres.
pub(super) fn grid(map: &[u8], origin: [f32; 2], across: f32) -> (Vec<u8>, f32) {
    let side = MARGIN + SIDE;
    let mut pixels = vec![0; side * side * 4];
    for px in pixels.chunks_mut(4) {
        px[3] = 255;
    }
    for j in 0..SIDE {
        let to = ((MARGIN + j) * side + MARGIN) * 4;
        pixels[to..to + SIDE * 4].copy_from_slice(&map[j * SIDE * 4..(j + 1) * SIDE * 4]);
    }
    let step = step(across);
    let px = |metres: f32| (metres / across * SIDE as f32) as usize;
    let [x0, y0] = origin;
    let lines = |from: f32| {
        let first = (from / step).ceil() * step;
        (0..)
            .map(move |k| first + k as f32 * step)
            .take_while(move |&m| m < from + across)
    };
    for x in lines(x0) {
        let col = MARGIN + px(x - x0);
        for row in MARGIN..side {
            lighten(&mut pixels, (row * side + col) * 4);
        }
        write(&mut pixels, side, col + 2, 4, &format!("{x:.0}"));
    }
    for y in lines(y0) {
        let row = (side - 1).saturating_sub(px(y - y0));
        for col in MARGIN..side {
            lighten(&mut pixels, (row * side + col) * 4);
        }
        write(
            &mut pixels,
            side,
            1,
            row.saturating_sub(12),
            &format!("{y:.0}"),
        );
    }
    (pixels, step)
}

/// A pixel of a gridded picture's map, from its top left.
#[cfg(test)]
pub(super) fn at(pixels: &[u8], i: usize, j: usize) -> [u8; 4] {
    let p = ((MARGIN + j) * (MARGIN + SIDE) + MARGIN + i) * 4;
    pixels[p..p + 4].try_into().expect("four channels")
}

/// Saves a gridded picture to a PNG file.
pub(super) fn save(pixels: &[u8], file: &std::path::Path) -> Result<(), String> {
    use bevy::asset::RenderAssetUsages;
    use bevy::prelude::Image;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    let side = (MARGIN + SIDE) as u32;
    let image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels.to_vec(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    tgrender::shot::save(&image, file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Lightens a pixel, so the map shows through a grid line.
fn lighten(pixels: &mut [u8], at: usize) {
    for c in &mut pixels[at..at + 3] {
        *c = (*c as u16 + 255).div_ceil(2) as u8;
    }
}

/// A round number of metres between grid lines, giving about eight across.
pub(super) fn step(across: f32) -> f32 {
    let rough = across / 8.0;
    let ten = 10f32.powf(rough.log10().floor());
    let steps = [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * ten);
    steps
        .min_by(|a, b| (a - rough).abs().total_cmp(&(b - rough).abs()))
        .unwrap_or(rough)
}

/// Writes a number in white, two pixels to each of a 3x5 font's dots, from
/// `x`, `y` at its top left.
fn write(pixels: &mut [u8], side: usize, x: usize, y: usize, number: &str) {
    const FONT: [u16; 10] = [
        0o75557, 0o22222, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717,
    ];
    const MINUS: u16 = 0o00700;
    for (n, c) in number.bytes().enumerate() {
        let dots = match c {
            b'0'..=b'9' => FONT[(c - b'0') as usize],
            b'-' => MINUS,
            _ => continue,
        };
        for row in 0..5 {
            for col in 0..3 {
                if dots >> ((4 - row) * 3 + (2 - col)) & 1 == 0 {
                    continue;
                }
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (px, py) = (x + n * 8 + col * 2 + dx, y + row * 2 + dy);
                    if px < side && py < side {
                        let i = (py * side + px) * 4;
                        pixels[i..i + 4].copy_from_slice(&[255; 4]);
                    }
                }
            }
        }
    }
}

/// How big [`label`] draws `text`, in pixels across and down.
pub(super) fn label_size(text: &str) -> [i32; 2] {
    [text.len() as i32 * 8 + 2, 14]
}

/// Writes `text` in a dark box whose top left is `x`, `y` on the map, in
/// pixels from its top left.
pub(super) fn label(pixels: &mut [u8], x: usize, y: usize, text: &str) {
    let side = MARGIN + SIDE;
    let [w, h] = label_size(text);
    for row in 0..h as usize {
        for col in 0..w as usize {
            let i = ((MARGIN + y + row) * side + MARGIN + x + col) * 4;
            pixels[i..i + 3].copy_from_slice(&[0; 3]);
        }
    }
    write(pixels, side, MARGIN + x + 2, MARGIN + y + 2, text);
}

/// Saves the minimap as the player sees it as a gridded picture, answering
/// with its grid's step.
pub(super) fn save_minimap(
    world: &bevy::prelude::World,
    file: &std::path::Path,
) -> Result<f32, String> {
    let minimap =
        (world.get_resource::<crate::minimap::Minimap>()).ok_or("the match has no minimap")?;
    let images = world.resource::<bevy::prelude::Assets<bevy::prelude::Image>>();
    let (map, size) = minimap
        .upright(images, SIDE)
        .ok_or("the minimap isn't drawn")?;
    let (pixels, step) = grid(&map, [0.0, 0.0], size);
    save(&pixels, file)?;
    Ok(step)
}

#[cfg(test)]
mod tests {
    #[test]
    fn steps_are_round_and_about_an_eighth() {
        assert_eq!(super::step(1024.0), 100.0);
        assert_eq!(super::step(300.0), 50.0);
        assert_eq!(super::step(200.0), 20.0);
    }

    #[test]
    fn lines_fall_on_round_metres_from_any_origin() {
        let map = vec![0; super::SIDE * super::SIDE * 4];
        let (pixels, step) = super::grid(&map, [110.0, 30.0], 200.0);
        assert_eq!(step, 20.0);
        // x 120 is 10 m in, y 40 is 10 m up from the bottom.
        let col = (10.0 / 200.0 * super::SIDE as f32) as usize;
        assert_eq!(super::at(&pixels, col, 100)[0], 128);
        assert_eq!(super::at(&pixels, col + 3, 100)[0], 0);
        let row = super::SIDE - 1 - col;
        assert_eq!(super::at(&pixels, 300, row)[0], 128);
    }
}
