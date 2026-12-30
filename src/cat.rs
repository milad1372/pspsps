//! The Terminal cat, drawn on a 16 by 16 grid so that it stays sharp in a menu bar or taskbar.
use crate::core::Status;

pub type Rgb = [u8; 3];

/// Straight (not premultiplied) red, green, blue and alpha, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: usize,
    pub rgba: Vec<u8>,
}

/// How the icon looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub status: Status,
    /// Stopped by an error.
    pub failed: bool,
    pub cat: bool,
    pub strength: f32,
    /// Whether the prompt's cursor shows.
    pub cursor: bool,
}

const HEAD: [&[u8; 16]; 15] = [
    b"..#..........#..", b"..##........##..", b"..###......###..", b"..############..", b".##############.",
    b".##############.", b".##############.", b".##############.", b".##############.", b".##############.",
    b".##############.", b".##############.", b".##############.", b"..############..", b"...##########...",
];
type Marks = &'static [(usize, usize)];
const PROMPT: Marks = &[(4, 5), (5, 6), (6, 7), (5, 8), (4, 9)];
const CURSOR: Marks = &[(8, 9), (9, 9), (10, 9), (11, 9)];
const NEEDS: Marks = &[(3, 6), (4, 6), (5, 6), (3, 7), (5, 7), (3, 8), (4, 8), (5, 8), (10, 6), (11, 6), (12, 6), (10, 7), (12, 7), (10, 8), (11, 8), (12, 8), (7, 11), (8, 11)];
const DONE: Marks = &[(3, 8), (4, 7), (5, 8), (10, 8), (11, 7), (12, 8), (7, 10), (8, 10)];
const IDLE: Marks = &[(3, 8), (4, 8), (5, 8), (10, 8), (11, 8), (12, 8)];
const ERROR: Marks = &[(3, 6), (5, 6), (4, 7), (3, 8), (5, 8), (10, 6), (12, 6), (11, 7), (10, 8), (12, 8), (6, 11), (7, 11), (8, 11), (9, 11)];
const INK: Rgb = [29, 23, 102];

pub fn color(status: Status) -> Rgb {
    match status {
        Status::Needs => [255, 66, 69],
        Status::Done => [48, 209, 88],
        Status::Working => [255, 146, 48],
        Status::Idle => [163, 163, 171],
    }
}

impl Look {
    pub fn still(status: Status, cat: bool) -> Look {
        Look { status, failed: false, cat, strength: 1.0, cursor: true }
    }

    /// While working, the colour fades a little and comes back in two seconds, and the cursor blinks.
    pub fn pulsing(cat: bool, part: f32) -> Look {
        let wave = ((part * std::f32::consts::TAU).cos() + 1.0) / 2.0;
        Look { strength: 0.55 + 0.45 * wave, cursor: part < 0.5, ..Look::still(Status::Working, cat) }
    }

    /// Works out every pixel itself: exact at multiples of 16, and evenly blended in between.
    pub fn draw(&self, size: usize) -> Picture {
        let body = color(self.status);
        let mut grid = [[0u8; 16]; 16]; // 0 empty, 1 body, 2 face
        for (y, row) in HEAD.iter().enumerate() {
            for (x, c) in row.iter().enumerate() {
                grid[y][x] = u8::from(*c == b'#');
            }
        }
        let faces: &[Marks] = match self.status {
            Status::Needs if self.failed => &[ERROR],
            Status::Needs => &[NEEDS],
            Status::Done => &[DONE],
            Status::Idle => &[IDLE],
            Status::Working if self.cursor => &[PROMPT, CURSOR],
            Status::Working => &[PROMPT],
        };
        for (x, y) in faces.iter().copied().flatten() {
            grid[*y][*x] = 2;
        }
        // The colour and strength at a point, counted in sixteenths of the picture.
        let at = |x: f32, y: f32| -> Option<(Rgb, f32)> {
            if self.cat {
                return match grid[y as usize][x as usize] {
                    0 => None,
                    1 => Some((body, self.strength)),
                    _ => Some((INK, 1.0)),
                };
            }
            // A thin light edge keeps the circle visible on any background.
            match (x - 8.0).hypot(y - 8.0) {
                r if r < 6.0 => Some((body, self.strength)),
                r if r < 7.0 => Some(([255; 3], 0.85)),
                _ => None,
            }
        };
        const N: usize = 8;
        let mut rgba = Vec::with_capacity(size * size * 4);
        for py in 0..size {
            for px in 0..size {
                let (mut alpha, mut sum) = (0.0, [0.0f32; 3]);
                for j in 0..N {
                    for i in 0..N {
                        let spot = |p: usize, k: usize| (p as f32 + (k as f32 + 0.5) / N as f32) * 16.0 / size as f32;
                        if let Some((c, part)) = at(spot(px, i), spot(py, j)) {
                            alpha += part;
                            for (s, c) in sum.iter_mut().zip(c) {
                                *s += f32::from(c) * part;
                            }
                        }
                    }
                }
                rgba.extend(sum.map(|s| if alpha > 0.0 { (s / alpha).round() as u8 } else { 0 }));
                rgba.push((alpha / (N * N) as f32 * 255.0).round() as u8);
            }
        }
        Picture { size, rgba }
    }
}
