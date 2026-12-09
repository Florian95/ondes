//! The cover's colours, for the playing view when "Tint from the cover"
//! is on: a blurred thumbnail laid behind the top of the view, and one
//! colour of the cover the controls take.

use egui::Color32;

/// What a cover gives the playing view.
pub struct Ambience {
    /// The cover shrunk and blurred, stretched behind the view's top.
    pub backdrop: egui::ColorImage,
    /// The cover's most colourful common hue, as it is in the picture;
    /// none for a grey or nearly black and white cover.
    pub hue: Option<[u8; 3]>,
}

/// Reads a cover's bytes (JPEG, PNG or WebP); none if they do not decode.
pub fn read(bytes: &[u8]) -> Option<Ambience> {
    let image = image::load_from_memory(bytes).ok()?;
    let small = image
        .resize_exact(32, 32, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|p| p.0).collect();
    let blurred = image::imageops::blur(
        &image
            .resize_exact(64, 64, image::imageops::FilterType::Triangle)
            .to_rgba8(),
        6.0,
    );
    let backdrop = image::imageops::resize(&blurred, 16, 16, image::imageops::FilterType::Triangle);
    Some(Ambience {
        backdrop: egui::ColorImage::from_rgba_unmultiplied([16, 16], backdrop.as_raw()),
        hue: hue(&pixels),
    })
}

/// The cover's most colourful common hue: pixels sorted into twelve hue
/// slices, each counted by how colourful it is, the strongest slice's
/// average. Greys, near blacks and near whites count for nothing.
fn hue(pixels: &[[u8; 3]]) -> Option<[u8; 3]> {
    let mut slices = [(0.0f32, [0.0f32; 3]); 12];
    for &pixel in pixels {
        let (h, s, l) = hsl(pixel);
        if s < 0.2 || !(0.12..=0.88).contains(&l) {
            continue;
        }
        // Colour counts twice: a strong hue on a small area beats a
        // large pale one.
        let weight = s * s * (1.0 - (2.0 * l - 1.0).abs());
        let slice = &mut slices[((h * 12.0) as usize).min(11)];
        slice.0 += weight;
        for (sum, channel) in slice.1.iter_mut().zip(pixel) {
            *sum += weight * f32::from(channel);
        }
    }
    let (weight, sums) = slices.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    // A few coloured pixels on a grey cover are not its colour.
    if weight < 0.02 * pixels.len() as f32 {
        return None;
    }
    Some(sums.map(|sum| (sum / weight).round() as u8))
}

/// `hue` made fit for a filled control with `ink` on it: calmed down,
/// then darkened (or lightened, for a light `ink`) until the two read
/// apart at 4.5 to 1, the contrast text needs.
pub fn readable(hue: [u8; 3], ink: Color32) -> Color32 {
    let (h, s, mut l) = hsl(hue);
    // Neither loud nor grey.
    let s = s.clamp(0.35, 0.6);
    let ink_light = luminance(ink) > 0.5;
    for _ in 0..100 {
        let color = from_hsl(h, s, l);
        if contrast(color, ink) >= 4.5 {
            return color;
        }
        l = if ink_light { l - 0.01 } else { l + 0.01 }.clamp(0.0, 1.0);
    }
    from_hsl(h, s, l)
}

/// The WCAG contrast ratio of two colours, from 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(color: Color32) -> f32 {
    let channel = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// Hue from 0 to 1, saturation and lightness.
fn hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    (h, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h * 6.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_cover_has_no_hue() {
        let pixels = vec![[120, 120, 120]; 1024];
        assert_eq!(hue(&pixels), None);
    }

    #[test]
    fn the_strongest_colour_wins_over_the_most_common_grey() {
        // Mostly grey, a quarter of ochre.
        let mut pixels = vec![[110, 110, 110]; 768];
        pixels.extend(vec![[164, 100, 64]; 256]);
        assert_eq!(hue(&pixels), Some([164, 100, 64]));
    }

    #[test]
    fn a_few_coloured_pixels_do_not_colour_a_grey_cover() {
        let mut pixels = vec![[110, 110, 110]; 1020];
        pixels.extend(vec![[200, 30, 30]; 4]);
        assert_eq!(hue(&pixels), None);
    }

    #[test]
    fn the_colour_reads_against_the_ink_in_both_themes() {
        let ochre = [164, 100, 64];
        let light_ink = Color32::from_rgb(0xFF, 0xF8, 0xEC);
        let dark_ink = Color32::from_rgb(0x1C, 0x13, 0x07);
        assert!(contrast(readable(ochre, light_ink), light_ink) >= 4.5);
        assert!(contrast(readable(ochre, dark_ink), dark_ink) >= 4.5);
        // A pale yellow still darkens enough under light ink.
        let pale = [250, 240, 150];
        assert!(contrast(readable(pale, light_ink), light_ink) >= 4.5);
    }

    #[test]
    fn hsl_goes_there_and_back() {
        for color in [[164, 100, 64], [30, 90, 200], [12, 180, 40], [200, 30, 150]] {
            let (h, s, l) = hsl(color);
            let back = from_hsl(h, s, l);
            for (a, b) in [back.r(), back.g(), back.b()].iter().zip(color) {
                assert!((i16::from(*a) - i16::from(b)).abs() <= 1, "{color:?}");
            }
        }
    }

    #[test]
    fn a_cover_reads_into_a_backdrop_and_a_hue() {
        let mut picture = image::RgbImage::from_pixel(40, 40, image::Rgb([164, 100, 64]));
        picture.put_pixel(0, 0, image::Rgb([20, 20, 20]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(picture)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let ambience = read(&bytes).unwrap();
        assert_eq!(ambience.backdrop.resolution(), [16, 16]);
        assert!(ambience.hue.is_some());
        assert!(read(b"not a picture").is_none());
    }
}
