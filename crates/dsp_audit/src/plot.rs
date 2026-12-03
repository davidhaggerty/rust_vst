//! Stereo waveform and spectrogram rendering for the offline audio probe.

use std::path::Path;

type Color = [u8; 3];
const BACKGROUND: Color = [9, 15, 25];
const PANEL: Color = [13, 23, 36];
const GRID: Color = [40, 55, 73];
const TEXT: Color = [198, 213, 229];
const LEFT: Color = [57, 213, 255];
const RIGHT: Color = [255, 153, 62];
const EQUAL: Color = [236, 237, 249];
const FLOOR_DB: f32 = -90.0;
const MIN_HZ: f32 = 40.0;

pub struct RgbaImage {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl RgbaImage {
    fn new(width: usize, height: usize) -> Self {
        let pixels = BACKGROUND.into_iter().chain([255]).collect::<Vec<_>>().repeat(width * height);
        Self { width, height, pixels }
    }

    fn put(&mut self, x: usize, y: usize, [r, g, b]: Color) {
        if x < self.width && y < self.height {
            let i = (y * self.width + x) * 4;
            self.pixels[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: Color) {
        for row in y..y + h {
            for col in x..x + w {
                self.put(col, row, color);
            }
        }
    }

    fn text(&mut self, x: usize, y: usize, text: &str, color: Color) {
        for (i, c) in text.bytes().enumerate() {
            for (row, mask) in glyph(c.to_ascii_uppercase()).into_iter().enumerate() {
                for col in 0..5 {
                    if mask & (16 >> col) != 0 {
                        self.rect(x + 12 * i + col * 2, y + row * 2, 2, 2, color);
                    }
                }
            }
        }
    }
}

// A tiny bitmap alphabet keeps plot labels independent of host fonts.
fn glyph(c: u8) -> [u8; 7] {
    match c {
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 2, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 21, 10],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b'.' => [0, 0, 0, 0, 0, 4, 4],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'/' => [1, 1, 2, 4, 8, 16, 16],
        _ => [0; 7],
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| (a[i] as f32 + t * (b[i] as f32 - a[i] as f32)).round() as u8)
}

fn stereo_color(left_db: f32, right_db: f32) -> Color {
    let balance = ((right_db - left_db) / 18.0).clamp(-1.0, 1.0);
    let hue = mix(EQUAL, if balance < 0.0 { LEFT } else { RIGHT }, balance.abs());
    let intensity = ((left_db.max(right_db) - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0);
    mix(BACKGROUND, hue, intensity)
}

/// Center windows on sample 0 and each hop thereafter, zero-padding at the edges.
/// Store squared sinusoidal peak amplitude, calibrated by the Hann coherent gain.
fn power_frames(samples: &[f32], size: usize, hop: usize) -> Vec<Vec<f32>> {
    let window: Vec<_> = (0..size)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos())
        .collect();
    let scale = 1.0 / window.iter().sum::<f32>();
    let (mut re, mut im) = (vec![0.0; size], vec![0.0; size]);
    (0..=samples.len().div_ceil(hop))
        .map(|frame| {
            for (i, (r, weight)) in re.iter_mut().zip(&window).enumerate() {
                let sample = (frame * hop + i)
                    .checked_sub(size / 2)
                    .and_then(|index| samples.get(index).copied())
                    .filter(|value| value.is_finite())
                    .unwrap_or(0.0);
                *r = sample * weight;
            }
            im.fill(0.0);
            fft(&mut re, &mut im);
            (0..=size / 2)
                .map(|k| {
                    let gain = if k == 0 || k == size / 2 { scale } else { 2.0 * scale };
                    (re[k] * gain).powi(2) + (im[k] * gain).powi(2)
                })
                .collect()
        })
        .collect()
}

// Per-row frequency sampling. Preserve narrow peaks when multiple FFT bins fit
// in a row and interpolate in power when zoomed in below one bin per pixel.
struct Band {
    center: f32,
    first: usize,
    last: usize,
}

impl Band {
    fn power(&self, bins: &[f32]) -> f32 {
        if self.last > self.first {
            bins[self.first..=self.last].iter().copied().fold(0.0, f32::max)
        } else {
            let lo = self.center as usize;
            let hi = (lo + 1).min(bins.len() - 1);
            bins[lo] + self.center.fract() * (bins[hi] - bins[lo])
        }
    }
}

fn db(power: f32) -> f32 {
    10.0 * power.max(1e-12).log10()
}

const X: usize = 80;
const WIDTH: usize = 900;
const SPEC_Y: usize = 220;
const SPEC_H: usize = 370;
const KEY_X: usize = 1005;

/// A single time-aligned plot of both channel envelopes and stereo spectral balance.
pub fn stereo_plot(left: &[f32], right: &[f32], rate: f32, label: &str) -> RgbaImage {
    assert_eq!(left.len(), right.len());
    // Nearest power of two to a 43 ms analysis window; keep the time/frequency
    // tradeoff broadly similar across host rates instead of fixing the bin count.
    let size = 1 << (rate * (2048.0 / 48_000.0)).log2().round() as usize;
    let hop = size / 16;
    let duration = left.len() as f32 / rate;
    let mut image = RgbaImage::new(1140, 635);
    image.text(X, 16, label, TEXT);
    image.text(X, 39, &format!("{rate:.0} HZ / FFT {size} / HOP {hop}"), TEXT);
    image.text(X, 190, "STEREO SPECTRUM", TEXT);
    image.text(22, SPEC_Y - 23, "HZ", TEXT);
    waveform(&mut image, left, 68, "L", LEFT);
    waveform(&mut image, right, 125, "R", RIGHT);

    let left_frames = power_frames(left, size, hop);
    let right_frames = power_frames(right, size, hop);
    let nyquist = rate * 0.5;
    let ratio = nyquist / MIN_HZ;
    let bin_at = |row: f32| {
        let hz = nyquist / ratio.powf((row / (SPEC_H - 1) as f32).clamp(0.0, 1.0));
        (hz * size as f32 / rate).min((size / 2) as f32)
    };
    for row in 0..SPEC_H {
        let band = Band {
            center: bin_at(row as f32),
            first: bin_at(row as f32 + 0.5).ceil() as usize,
            last: bin_at(row as f32 - 0.5).floor() as usize,
        };
        for x in 0..WIDTH {
            let frame = x as f32 / (WIDTH - 1) as f32 * left.len() as f32 / hop as f32;
            let lo = frame as usize;
            let hi = (lo + 1).min(left_frames.len() - 1);
            let level = |frames: &[Vec<f32>]| {
                let a = band.power(&frames[lo]);
                db(a + frame.fract() * (band.power(&frames[hi]) - a))
            };
            image.put(X + x, SPEC_Y + row, stereo_color(level(&left_frames), level(&right_frames)));
        }
    }
    axes(&mut image, duration, ratio, nyquist);
    legend(&mut image);
    image
}

fn waveform(image: &mut RgbaImage, samples: &[f32], y: usize, label: &str, color: Color) {
    const H: usize = 48;
    image.rect(X, y, WIDTH, H, PANEL);
    image.rect(X, y + H / 2, WIDTH, 1, GRID);
    image.text(X - 26, y + 17, label, color);
    for x in 0..WIDTH {
        let start = x * samples.len() / WIDTH;
        let end = ((x + 1) * samples.len() / WIDTH).max(start + 1).min(samples.len());
        let (lo, hi) = samples[start..end]
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold((0.0f32, 0.0f32), |(lo, hi), v| (lo.min(v), hi.max(v)));
        if lo == 0.0 && hi == 0.0 {
            continue;
        }
        let row = |v: f32| y + ((0.5 - v.clamp(-1.0, 1.0) * 0.5) * (H - 1) as f32).round() as usize;
        image.rect(X + x, row(hi), 1, row(lo) - row(hi) + 1, color);
    }
}

fn axes(image: &mut RgbaImage, duration: f32, ratio: f32, nyquist: f32) {
    for hz in
        [40.0f32, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0, 50000.0, 100000.0]
    {
        if hz > nyquist {
            break;
        }
        let row = ((nyquist / hz).ln() / ratio.ln() * (SPEC_H - 1) as f32).round() as usize;
        let label = if hz >= 1000.0 { format!("{}K", hz / 1000.0) } else { format!("{hz:.0}") };
        image.text(X - 10 - label.len() * 12, SPEC_Y + row - 7, &label, TEXT);
        image.rect(X - 7, SPEC_Y + row, 7, 1, TEXT);
    }
    for tick in 0..=6 {
        let x = X + tick * (WIDTH - 1) / 6;
        let label = format!("{:.2}", duration * tick as f32 / 6.0);
        image.rect(x, SPEC_Y + SPEC_H, 1, 5, TEXT);
        image.text(x - label.len() * 6, SPEC_Y + SPEC_H + 12, &label, TEXT);
    }
    image.text(KEY_X + 16, SPEC_Y + SPEC_H + 12, "SEC", TEXT);
}

fn legend(image: &mut RgbaImage) {
    image.text(KEY_X, SPEC_Y, "BALANCE", TEXT);
    for (i, (label, color)) in
        [("LEFT", LEFT), ("EQUAL", EQUAL), ("RIGHT", RIGHT)].into_iter().enumerate()
    {
        let y = SPEC_Y + 28 + i * 24;
        image.rect(KEY_X, y, 14, 14, color);
        image.text(KEY_X + 22, y, label, TEXT);
    }
    image.text(KEY_X, SPEC_Y + 120, "DBFS", TEXT);
    let top = SPEC_Y + 152;
    for row in 0..=180 {
        let level = -(row as f32) / 2.0;
        for (i, offset) in [(0.0, -18.0), (0.0, 0.0), (-18.0, 0.0)].into_iter().enumerate() {
            image.rect(
                KEY_X + i * 10,
                top + row,
                10,
                1,
                stereo_color(level + offset.0, level + offset.1),
            );
        }
    }
    for level in [0, -30, -60, -90] {
        let y = top + (-level * 2) as usize;
        image.rect(KEY_X + 30, y, 6, 1, TEXT);
        image.text(KEY_X + 40, y - 7, &level.to_string(), TEXT);
    }
}

/// In-place iterative radix-2 FFT.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two());
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (w_re, w_im) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cur_re, mut cur_im) = (1.0f32, 0.0f32);
            for offset in 0..len / 2 {
                let (u_re, u_im) = (re[start + offset], im[start + offset]);
                let (v_re, v_im) = (
                    re[start + offset + len / 2] * cur_re - im[start + offset + len / 2] * cur_im,
                    re[start + offset + len / 2] * cur_im + im[start + offset + len / 2] * cur_re,
                );
                re[start + offset] = u_re + v_re;
                im[start + offset] = u_im + v_im;
                re[start + offset + len / 2] = u_re - v_re;
                im[start + offset + len / 2] = u_im - v_im;
                let (n_re, n_im) = (cur_re * w_re - cur_im * w_im, cur_re * w_im + cur_im * w_re);
                cur_re = n_re;
                cur_im = n_im;
            }
        }
        len <<= 1;
    }
}

/// Write 8-bit RGBA as a PNG: filter-0 rows, zlib-deflate, CRC'd chunks.
pub fn write_png(path: &Path, image: &RgbaImage) -> std::io::Result<()> {
    use std::io::Write as _;

    let stride = image.width * 4;
    let mut filtered = Vec::with_capacity(image.height * (stride + 1));
    for row in image.pixels.chunks_exact(stride) {
        filtered.push(0u8);
        filtered.extend_from_slice(row);
    }
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 6);

    let mut out = Vec::with_capacity(compressed.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(image.width as u32).to_be_bytes());
    header.extend_from_slice(&(image.height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, deflate, no interlace
    write_chunk(&mut out, b"IHDR", &header);
    write_chunk(&mut out, b"IDAT", &compressed);
    write_chunk(&mut out, b"IEND", &[]);

    let mut file = std::fs::File::create(path)?;
    file.write_all(&out)
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = Crc32::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finish().to_be_bytes());
}

struct Crc32(u32);

impl Crc32 {
    fn new() -> Self {
        Self(0xFFFF_FFFF)
    }

    fn update(&mut self, data: &[u8]) {
        for &byte in data {
            let mut c = (self.0 ^ byte as u32) & 0xFF;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            self.0 = c ^ (self.0 >> 8);
        }
    }

    fn finish(self) -> u32 {
        self.0 ^ 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_centered_sine_has_calibrated_peak_at_multiple_fft_sizes() {
        for size in [1024, 2048, 4096] {
            let bin = 32;
            let sine: Vec<_> = (0..size)
                .map(|i| 0.5 * (std::f32::consts::TAU * (i * bin) as f32 / size as f32).sin())
                .collect();
            let frames = power_frames(&sine, size, size / 16);
            let frame = &frames[8];
            assert!((db(frame[bin]) - 20.0 * 0.5f32.log10()).abs() < 0.01);
            assert!(frame[bin] > frame[bin + 1]);
        }
    }

    #[test]
    fn color_separates_channel_balance_from_level() {
        assert_eq!(stereo_color(0.0, -90.0), LEFT);
        assert_eq!(stereo_color(-90.0, 0.0), RIGHT);
        assert_eq!(stereo_color(0.0, 0.0), EQUAL);
        assert_eq!(stereo_color(-120.0, -90.0), BACKGROUND);
        assert_eq!(stereo_color(-45.0, -45.0), mix(BACKGROUND, EQUAL, 0.5));
    }

    #[test]
    fn plot_preserves_right_only_energy_at_the_start_and_end() {
        let rate = 48_000.0;
        let size = 2048;
        let bin = 64;
        let left = vec![0.0; size * 4];
        let mut right = left.clone();
        for (i, sample) in right.iter_mut().enumerate() {
            // Leave more than a full window of silence for the center assertion.
            if !(size..size * 3).contains(&i) {
                *sample = (std::f32::consts::TAU * (i * bin) as f32 / size as f32).cos();
            }
        }
        let plot = stereo_plot(&left, &right, rate, "test");
        let row = ((size as f32 / (2 * bin) as f32).ln() / (rate / (2.0 * MIN_HZ)).ln()
            * (SPEC_H - 1) as f32)
            .round() as usize;
        let pixel = |x| {
            let i = ((SPEC_Y + row) * plot.width + x) * 4;
            &plot.pixels[i..i + 4]
        };
        for x in [X, X + WIDTH - 1] {
            let p = pixel(x);
            assert!(p[0] > p[1] && p[1] > p[2]);
        }
        assert_eq!(pixel(X + WIDTH / 2), &[BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], 255]);
    }
}
