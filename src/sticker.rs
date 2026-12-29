//! Reads and makes WebP stickers.
//!
//! Stickers come from other people, so they are read by a decoder written in
//! safe Rust, with limits. Only our own pictures go through the C encoder.

use std::io::Cursor;

use image_webp::WebPDecoder;

/// Side of a sticker, as WhatsApp expects it.
pub const SIDE: u32 = 512;
/// Larger ones may be refused by other phones.
const LARGEST_FILE: usize = 100_000;
const LARGEST_SIDE: u32 = 4_096;
const MOST_FRAMES: usize = 150;
/// WhatsApp's limit for one that moves.
const LARGEST_MOVING: usize = 500_000;

/// A picture as premultiplied BGRA rows.
#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Frame {
    pub picture: Picture,
    pub milliseconds: u32,
}

pub fn is_webp(data: &[u8]) -> bool {
    data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP"
}

/// Whether a sticker says that it moves.
pub fn moves(data: &[u8]) -> bool {
    is_webp(data) && data.get(12..16) == Some(b"VP8X") && data.get(20).is_some_and(|flags| flags & 0b10 != 0)
}

fn open(data: &[u8]) -> Option<WebPDecoder<Cursor<&[u8]>>> {
    let mut decoder = WebPDecoder::new(Cursor::new(data)).ok()?;
    let (width, height) = decoder.dimensions();
    decoder.set_memory_limit(200 * 1024 * 1024);
    ((1..=LARGEST_SIDE).contains(&width) && (1..=LARGEST_SIDE).contains(&height)).then_some(decoder)
}

/// The picture, or the first one of an animation.
pub fn still(data: &[u8]) -> Option<Picture> {
    let mut decoder = open(data)?;
    let mut raw = vec![0; decoder.output_buffer_size()?];
    if decoder.is_animated() {
        decoder.read_frame(&mut raw).ok()?;
    } else {
        decoder.read_image(&mut raw).ok()?;
    }
    let (width, height) = decoder.dimensions();
    Some(Picture { width, height, data: premultiplied(&raw, decoder.has_alpha()) })
}

/// The frames of an animation, no side longer than `longest`, and together
/// within `memory`: a long one moves in fewer steps. Nothing for a still one.
pub fn frames(data: &[u8], longest: u32, memory: usize) -> Option<Vec<Frame>> {
    let mut decoder = open(data)?;
    if !decoder.is_animated() {
        return None;
    }
    let (width, height) = decoder.dimensions();
    let mut raw = vec![0; decoder.output_buffer_size()?];
    let count = (decoder.num_frames() as usize).min(MOST_FRAMES);
    let scale = |side: u32| (side as usize * longest.min(width.max(height)) as usize).div_ceil(width.max(height) as usize);
    let room = (memory / (scale(width) * scale(height) * 4)).max(2);
    let keep_one_in = count.div_ceil(room);
    let mut frames: Vec<Frame> = Vec::new();
    for index in 0..count {
        let Ok(milliseconds) = decoder.read_frame(&mut raw) else { break };
        // Browsers treat very short times as a mistake too.
        let milliseconds = if milliseconds < 20 { 100 } else { milliseconds.min(5_000) };
        if let Some(last) = frames.last_mut().filter(|_| index % keep_one_in != 0) {
            last.milliseconds += milliseconds;
            continue;
        }
        let full = Picture { width, height, data: premultiplied(&raw, decoder.has_alpha()) };
        let picture = shrink(full, longest);
        frames.push(Frame { picture, milliseconds });
    }
    (frames.len() > 1).then_some(frames)
}

fn premultiplied(raw: &[u8], alpha: bool) -> Vec<u8> {
    let scale = |color: u8, alpha: u8| ((color as u32 * alpha as u32 + 127) / 255) as u8;
    if alpha {
        raw.as_chunks::<4>().0.iter().flat_map(|[r, g, b, a]| [scale(*b, *a), scale(*g, *a), scale(*r, *a), *a]).collect()
    } else {
        raw.as_chunks::<3>().0.iter().flat_map(|[r, g, b]| [*b, *g, *r, 255]).collect()
    }
}

/// Averages blocks of pixels, which is smooth and quick enough here.
pub fn shrink(picture: Picture, longest: u32) -> Picture {
    let largest = picture.width.max(picture.height);
    if largest <= longest {
        return picture;
    }
    let side = |length: u32| (length as u64 * longest as u64 / largest as u64).max(1) as u32;
    let (width, height) = (side(picture.width), side(picture.height));
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let rows = y * picture.height / height..((y + 1) * picture.height / height).max(y * picture.height / height + 1);
        for x in 0..width {
            let columns = x * picture.width / width..((x + 1) * picture.width / width).max(x * picture.width / width + 1);
            let mut sum = [0u32; 4];
            for row in rows.clone() {
                for column in columns.clone() {
                    let at = ((row * picture.width + column) * 4) as usize;
                    for (total, value) in sum.iter_mut().zip(&picture.data[at..at + 4]) {
                        *total += *value as u32;
                    }
                }
            }
            let count = rows.len() as u32 * columns.len() as u32;
            data.extend(sum.map(|total| (total / count) as u8));
        }
    }
    Picture { width, height, data }
}

/// Makes a sticker file from a picture: centred on a clear square.
pub fn make(picture: Picture) -> Option<Vec<u8>> {
    let square = centred(picture);
    [85.0, 70.0, 50.0, 30.0, 15.0].into_iter().find_map(|quality| {
        let file = encode(&square, quality)?;
        (file.len() <= LARGEST_FILE).then_some(file)
    })
}

/// Makes a moving sticker, each picture shown for so long. A long one loses
/// first quality, then every other picture, until it is small enough.
pub fn make_moving(pictures: Vec<Picture>, milliseconds: u32) -> Option<Vec<u8>> {
    let mut squares: Vec<Vec<u8>> = pictures.into_iter().map(centred).collect();
    let mut milliseconds = milliseconds;
    while squares.len() > 1 {
        for quality in [60.0, 35.0, 15.0] {
            let stills = squares.iter().map(|square| encode(square, quality)).collect::<Option<Vec<_>>>()?;
            let file = animate(&stills, milliseconds);
            if file.len() <= LARGEST_MOVING {
                return Some(file);
            }
        }
        squares = squares.into_iter().step_by(2).collect();
        milliseconds *= 2;
    }
    None
}

/// In the middle of a clear square, with colours not multiplied by alpha, as
/// the encoder wants them.
fn centred(picture: Picture) -> Vec<u8> {
    let picture = shrink(picture, SIDE);
    let (left, top) = ((SIDE - picture.width) / 2, (SIDE - picture.height) / 2);
    let mut square = vec![0u8; (SIDE * SIDE * 4) as usize];
    for y in 0..picture.height {
        for x in 0..picture.width {
            let from = ((y * picture.width + x) * 4) as usize;
            let to = (((y + top) * SIDE + x + left) * 4) as usize;
            let alpha = picture.data[from + 3];
            let whole = |color: u8| match alpha {
                0 => 0,
                alpha => (color as u32 * 255 / alpha as u32).min(255) as u8,
            };
            // The encoder wants colours that are not multiplied by alpha.
            for channel in 0..3 {
                square[to + channel] = whole(picture.data[from + channel]);
            }
            square[to + 3] = alpha;
        }
    }
    square
}

fn encode(square: &[u8], quality: f32) -> Option<Vec<u8>> {
    let mut output = std::ptr::null_mut();
    let side = SIDE as i32;
    unsafe {
        let size = libwebp_sys::WebPEncodeBGRA(square.as_ptr(), side, side, side * 4, quality, &mut output);
        if size == 0 || output.is_null() {
            return None;
        }
        let file = std::slice::from_raw_parts(output, size).to_vec();
        libwebp_sys::WebPFree(output.cast());
        Some(file)
    }
}

/// Joins stickers into an animation.
pub fn animate(stills: &[Vec<u8>], milliseconds: u32) -> Vec<u8> {
    let mut chunks = Vec::new();
    let mut add = |name: &[u8; 4], data: &[u8]| {
        chunks.extend(name);
        chunks.extend((data.len() as u32).to_le_bytes());
        chunks.extend(data);
        chunks.extend(std::iter::repeat_n(0, data.len() % 2));
    };
    let edge = (SIDE - 1).to_le_bytes();
    let mut head = vec![0b0001_0010, 0, 0, 0];
    head.extend(&edge[..3]);
    head.extend(&edge[..3]);
    add(b"VP8X", &head);
    add(b"ANIM", &[0; 6]);
    for still in stills {
        let mut frame = vec![0; 6];
        frame.extend(&edge[..3]);
        frame.extend(&edge[..3]);
        frame.extend(&milliseconds.to_le_bytes()[..3]);
        frame.push(0b10);
        // Everything but the file and VP8X headers belongs to the frame.
        let mut at = 12;
        while at + 8 <= still.len() {
            let size = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap_or_default()) as usize;
            let end = (at + 8 + size + size % 2).min(still.len());
            if &still[at..at + 4] != b"VP8X" {
                frame.extend(&still[at..end]);
            }
            at = end;
        }
        add(b"ANMF", &frame);
    }
    let mut file = b"RIFF".to_vec();
    file.extend((chunks.len() as u32 + 4).to_le_bytes());
    file.extend(b"WEBP");
    file.extend(chunks);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(width: u32, height: u32, color: [u8; 4]) -> Picture {
        Picture { width, height, data: color.repeat((width * height) as usize) }
    }

    fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * picture.width + x) * 4) as usize;
        picture.data[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_picture_becomes_a_small_clear_edged_sticker() {
        let file = make(plain(1_000, 500, [200, 40, 20, 255])).unwrap();
        assert!(is_webp(&file) && file.len() <= LARGEST_FILE);
        let sticker = still(&file).unwrap();
        assert_eq!((sticker.width, sticker.height), (SIDE, SIDE));
        assert_eq!(pixel(&sticker, 256, 10)[3], 0, "clear above the picture");
        let [blue, green, red, alpha] = pixel(&sticker, 256, 256);
        assert!(alpha == 255 && blue.abs_diff(200) < 8 && green.abs_diff(40) < 8 && red.abs_diff(20) < 8);
        assert!(frames(&file, 100, 1 << 20).is_none(), "a still one does not move");
    }

    #[test]
    fn a_noisy_photo_still_fits_the_limit() {
        let mut seed = 7u32;
        let data = (0..SIDE * SIDE)
            .flat_map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255]
            })
            .collect();
        let made = make(Picture { width: SIDE, height: SIDE, data });
        assert!(made.is_none_or(|file| file.len() <= LARGEST_FILE));
    }

    #[test]
    fn an_animation_gives_its_frames_in_order_and_small() {
        let colors = [[0, 0, 200, 255], [0, 200, 0, 255], [200, 0, 0, 255]];
        let stills: Vec<_> = colors.iter().map(|color| make(plain(SIDE, SIDE, *color)).unwrap()).collect();
        let found = frames(&animate(&stills, 80), 150, 1 << 20).unwrap();
        assert_eq!(found.len(), 3);
        for (frame, color) in found.iter().zip(colors) {
            assert_eq!((frame.picture.width, frame.picture.height, frame.milliseconds), (150, 150, 80));
            let shown = pixel(&frame.picture, 75, 75);
            assert!(shown.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12), "{shown:?} for {color:?}");
        }
    }

    #[test]
    fn many_noisy_pictures_become_one_moving_sticker_that_fits() {
        let mut seed = 9u32;
        let mut noise = || {
            let data = (0..200 * 200).flat_map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                [(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255]
            });
            Picture { width: 200, height: 200, data: data.collect() }
        };
        let file = make_moving((0..8).map(|_| noise()).collect(), 100).unwrap();
        assert!(file.len() <= LARGEST_MOVING);
        let length: u32 = frames(&file, 60, 1 << 24).unwrap().iter().map(|frame| frame.milliseconds).sum();
        assert_eq!(length, 800);
        assert!(moves(&file) && !moves(&make(plain(9, 9, [1, 1, 1, 255])).unwrap()));
    }

    #[test]
    fn damaged_stickers_are_refused() {
        let good = make(plain(100, 100, [9, 9, 9, 255])).unwrap();
        for cut in [0, 5, 20, good.len() / 2] {
            assert!(still(&good[..cut]).is_none(), "cut at {cut}");
        }
        let mut huge = b"RIFF\x16\0\0\0WEBPVP8X\x0A\0\0\0\0\0\0\0".to_vec();
        huge.extend([0xFF; 6]);
        assert!(still(&huge).is_none() && frames(&huge, 100, 1 << 20).is_none());
    }

    #[test]
    fn a_long_one_keeps_its_length_in_less_memory() {
        let shade = |value: u8| make(Picture { width: 64, height: 64, data: [value, value, value, 255].repeat(64 * 64) }).unwrap();
        let stills: Vec<Vec<u8>> = (0..24).map(|at| shade(at * 10)).collect();
        let file = animate(&stills, 50);
        let whole = frames(&file, 100, 100 << 20).unwrap();
        let short = frames(&file, 100, 8 * 100 * 100 * 4).unwrap();
        let length = |frames: &[Frame]| frames.iter().map(|frame| frame.milliseconds).sum::<u32>();
        assert_eq!((whole.len(), short.len()), (24, 8));
        assert_eq!((length(&whole), length(&short)), (1_200, 1_200));
    }
}
