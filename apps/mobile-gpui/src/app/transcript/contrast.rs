type Channels = [f64; 3];

const BLACK: Channels = [0.; 3];
const WHITE: Channels = [255.; 3];

fn channels(color: u32) -> Channels {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue].map(f64::from)
}

fn packed([red, green, blue]: Channels) -> u32 {
    let byte = |channel: f64| channel.round().clamp(0., 255.) as u32;
    byte(red) << 16 | byte(green) << 8 | byte(blue)
}

fn linear(channel: f64) -> f64 {
    let value = channel / 255.;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn encoded(value: f64) -> f64 {
    let value = value.clamp(0., 1.);
    let value = if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    };
    (value * 255.).round()
}

fn luminance(color: Channels) -> f64 {
    let [red, green, blue] = color.map(linear);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

pub(super) fn dark(color: u32) -> bool {
    luminance(channels(color)) < 0.18
}

fn lowest(color: Channels, surfaces: &[Channels]) -> f64 {
    let own = luminance(color);
    surfaces
        .iter()
        .map(|surface| {
            let other = luminance(*surface);
            (own.max(other) + 0.05) / (own.min(other) + 0.05)
        })
        .fold(f64::INFINITY, f64::min)
}

fn oklab(color: Channels) -> Channels {
    let [r, g, b] = color.map(linear);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}

fn linear_rgb(lightness: f64, a: f64, b: f64) -> Channels {
    let l = (lightness + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (lightness - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (lightness - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

/// Moves only the lightness, at the most chroma the screen shows, until the accent reads.
pub(super) fn accent(color: u32, surfaces: &[u32], minimum: f64) -> u32 {
    let surfaces: Vec<_> = surfaces.iter().copied().map(channels).collect();
    let start = channels(color);
    if surfaces.is_empty() || lowest(start, &surfaces) >= minimum {
        return color;
    }
    let [lightness, a, b] = oklab(start);
    let (sin, cos) = b.atan2(a).sin_cos();
    let vivid = |lightness: f64| {
        let mut lower = 0.;
        let mut upper = a.hypot(b).max(0.2);
        for _ in 0..20 {
            let chroma = (lower + upper) / 2.;
            let shown = linear_rgb(lightness, chroma * cos, chroma * sin)
                .iter()
                .all(|channel| (-1e-4..=1. + 1e-4).contains(channel));
            if shown {
                lower = chroma;
            } else {
                upper = chroma;
            }
        }
        linear_rgb(lightness, lower * cos, lower * sin).map(encoded)
    };
    let lighten = lowest(WHITE, &surfaces) >= lowest(BLACK, &surfaces);
    let step = if lighten { 0.002 } else { -0.002 };
    let mut next = lightness;
    while (0. ..=1.).contains(&next) {
        let candidate = vivid(next);
        if lowest(candidate, &surfaces) >= minimum {
            return packed(candidate);
        }
        next += step;
    }
    packed(if lighten { WHITE } else { BLACK })
}

/// Blends toward black or white until the color reads on the surface.
pub(super) fn readable(color: u32, surface: u32) -> u32 {
    let surface = [channels(surface)];
    let start = channels(color);
    if lowest(start, &surface) >= 4.5 {
        return color;
    }
    let target = if lowest(BLACK, &surface) >= lowest(WHITE, &surface) {
        BLACK
    } else {
        WHITE
    };
    let mut readable = target;
    let (mut lower, mut upper) = (0., 1.);
    for _ in 0..12 {
        let amount = (lower + upper) / 2.;
        let mut candidate = start;
        for (channel, target) in candidate.iter_mut().zip(target) {
            *channel = (*channel + (target - *channel) * amount).round();
        }
        if lowest(candidate, &surface) >= 4.5 {
            readable = candidate;
            upper = amount;
        } else {
            lower = amount;
        }
    }
    packed(readable)
}

#[cfg(test)]
#[test]
fn colors_reach_the_asked_contrast_and_keep_their_side() {
    for surface in [0x0a0a0a, 0x27272a, 0xffffff, 0xf4f4f5] {
        let color = accent(0x0096af, &[surface], 5.);
        assert!(lowest(channels(color), &[channels(surface)]) >= 5.);
        let link = readable(0x0ea5e9, surface);
        assert!(lowest(channels(link), &[channels(surface)]) >= 4.5);
    }
    assert_eq!(accent(0xffffff, &[0], 5.), 0xffffff);
    assert_eq!(accent(0x0096af, &[], 5.), 0x0096af);
}
