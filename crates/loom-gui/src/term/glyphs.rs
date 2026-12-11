#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Move(f32, f32),
    Line(f32, f32),
    Curve {
        to: (f32, f32),
        c1: (f32, f32),
        c2: (f32, f32),
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Rect {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        alpha: f32,
    },
    Fill(Vec<Step>),
    Stroke(Vec<Step>, f32),
}

const KAPPA: f32 = 0.552_284_8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    Light,
    Heavy,
    Double,
}

const BOX: [&str; 128] = [
    ".l.l", ".h.h", "l.l.", "h.h.", "", "", "", "", "", "", "", "", ".ll.", ".hl.", ".lh.", ".hh.",
    "..ll", "..lh", "..hl", "..hh", "ll..", "lh..", "hl..", "hh..", "l..l", "l..h", "h..l", "h..h",
    "lll.", "lhl.", "hll.", "llh.", "hlh.", "hhl.", "lhh.", "hhh.", "l.ll", "l.lh", "h.ll", "l.hl",
    "h.hl", "h.lh", "l.hh", "h.hh", ".lll", ".llh", ".hll", ".hlh", ".lhl", ".lhh", ".hhl", ".hhh",
    "ll.l", "ll.h", "lh.l", "lh.h", "hl.l", "hl.h", "hh.l", "hh.h", "llll", "lllh", "lhll", "lhlh",
    "hlll", "llhl", "hlhl", "hllh", "hhll", "llhh", "lhhl", "hhlh", "lhhh", "hlhh", "hhhl", "hhhh",
    "", "", "", "", ".d.d", "d.d.", ".dl.", ".ld.", ".dd.", "..ld", "..dl", "..dd", "ld..", "dl..",
    "dd..", "l..d", "d..l", "d..d", "ldl.", "dld.", "ddd.", "l.ld", "d.dl", "d.dd", ".dld", ".ldl",
    ".ddd", "ld.d", "dl.l", "dd.d", "ldld", "dldl", "dddd", "", "", "", "", "", "", "", "...l",
    "l...", ".l..", "..l.", "...h", "h...", ".h..", "..h.", ".h.l", "l.h.", ".l.h", "h.l.",
];

pub fn is_drawn(c: char) -> bool {
    matches!(
        c,
        '\u{2500}'..='\u{259f}'
            | '\u{23ba}'..='\u{23bf}'
            | '\u{e0b0}'..='\u{e0b8}'
            | '\u{e0ba}'
            | '\u{e0bc}'
            | '\u{e0be}'
    )
}

pub fn shapes(c: char, cell: CellBox) -> Vec<Shape> {
    let geometry = Geometry::new(cell);
    let code = c as u32;
    match c {
        '\u{2504}'..='\u{250b}' => {
            let index = code - 0x2504;
            let count = if index < 4 { 3 } else { 4 };
            geometry.dashes(dash_weight(index), count, index % 4 >= 2)
        }
        '\u{254c}'..='\u{254f}' => {
            let index = code - 0x254c;
            geometry.dashes(dash_weight(index), 2, index >= 2)
        }
        '\u{256d}' => vec![geometry.arc(1.0, 1.0)],
        '\u{256e}' => vec![geometry.arc(-1.0, 1.0)],
        '\u{256f}' => vec![geometry.arc(-1.0, -1.0)],
        '\u{2570}' => vec![geometry.arc(1.0, -1.0)],
        '\u{2571}' => vec![geometry.diagonal(false)],
        '\u{2572}' => vec![geometry.diagonal(true)],
        '\u{2573}' => vec![geometry.diagonal(false), geometry.diagonal(true)],
        '\u{2500}'..='\u{257f}' => geometry.lines(BOX[(code - 0x2500) as usize]),
        '\u{2580}'..='\u{259f}' => geometry.block(code - 0x2580),
        '\u{23ba}'..='\u{23bd}' => geometry.scan_line(code - 0x23ba),
        '\u{23be}' => geometry.corner(false),
        '\u{23bf}' => geometry.corner(true),
        '\u{e0b0}'..='\u{e0be}' => geometry.powerline(code - 0xe0b0),
        _ => Vec::new(),
    }
}

struct Geometry {
    cell: CellBox,
    light: f32,
}

fn dash_weight(index: u32) -> Weight {
    if index.is_multiple_of(2) {
        Weight::Light
    } else {
        Weight::Heavy
    }
}

fn weight(code: u8) -> Option<Weight> {
    match code {
        b'l' => Some(Weight::Light),
        b'h' => Some(Weight::Heavy),
        b'd' => Some(Weight::Double),
        _ => None,
    }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Shape {
    Shape::Rect {
        x0,
        y0,
        x1,
        y1,
        alpha: 1.0,
    }
}

impl Geometry {
    fn new(cell: CellBox) -> Self {
        let light = ((cell.x1 - cell.x0) / 8.0).round().max(1.0);
        Self { cell, light }
    }

    fn width(&self) -> f32 {
        self.cell.x1 - self.cell.x0
    }

    fn height(&self) -> f32 {
        self.cell.y1 - self.cell.y0
    }

    fn thickness(&self, weight: Weight) -> f32 {
        match weight {
            Weight::Light => self.light,
            Weight::Heavy => self.light * 2.0,
            Weight::Double => self.light * 3.0,
        }
    }

    fn vx(&self, thickness: f32) -> f32 {
        self.cell.x0 + ((self.width() - thickness) / 2.0).floor()
    }

    fn hy(&self, thickness: f32) -> f32 {
        self.cell.y0 + ((self.height() - thickness) / 2.0).floor()
    }

    fn columns(&self, weight: Weight) -> (f32, f32) {
        let thickness = self.thickness(weight);
        let x = self.vx(thickness);
        (x, x + thickness)
    }

    fn rows(&self, weight: Weight) -> (f32, f32) {
        let thickness = self.thickness(weight);
        let y = self.hy(thickness);
        (y, y + thickness)
    }

    fn lines(&self, arms: &str) -> Vec<Shape> {
        let arms = arms.as_bytes();
        let [up, right, down, left] = [0, 1, 2, 3].map(|i| weight(arms[i]));
        let t = self.light;
        let (xa, xb) = {
            let x = self.vx(3.0 * t);
            (x, x + 2.0 * t)
        };
        let (yp, yq) = {
            let y = self.hy(3.0 * t);
            (y, y + 2.0 * t)
        };
        let CellBox { x0, y0, x1, y1 } = self.cell;
        let mut shapes = Vec::new();
        let horizontal = [left, right];
        let vertical = [up, down];
        let crossing = |perps: [Option<Weight>; 2], opposite: Option<Weight>| {
            perps.contains(&Some(Weight::Double))
                && perps.iter().all(Option::is_some)
                && opposite.is_none()
        };
        let bottom = |perps: [Option<Weight>; 2]| {
            perps
                .iter()
                .flatten()
                .map(|w| self.rows(*w).1)
                .fold(f32::MIN, f32::max)
        };
        let top = |perps: [Option<Weight>; 2]| {
            perps
                .iter()
                .flatten()
                .map(|w| self.rows(*w).0)
                .fold(f32::MAX, f32::min)
        };
        let right_edge = |perps: [Option<Weight>; 2]| {
            perps
                .iter()
                .flatten()
                .map(|w| self.columns(*w).1)
                .fold(f32::MIN, f32::max)
        };
        let left_edge = |perps: [Option<Weight>; 2]| {
            perps
                .iter()
                .flatten()
                .map(|w| self.columns(*w).0)
                .fold(f32::MAX, f32::min)
        };
        let empty = |perps: [Option<Weight>; 2]| perps.iter().all(Option::is_none);
        let near_bottom = |side: Option<Weight>| match side {
            Some(Weight::Double) => yp + t,
            Some(w) => self.rows(w).1,
            None => yq + t,
        };
        let far_bottom = |side: Option<Weight>| match side {
            Some(Weight::Double) | None => yq + t,
            Some(w) => self.rows(w).1,
        };
        let near_top = |side: Option<Weight>| match side {
            Some(Weight::Double) => yq,
            Some(w) => self.rows(w).0,
            None => yp,
        };
        let far_top = |side: Option<Weight>| match side {
            Some(Weight::Double) | None => yp,
            Some(w) => self.rows(w).0,
        };
        let near_right = |side: Option<Weight>| match side {
            Some(Weight::Double) => xa + t,
            Some(w) => self.columns(w).1,
            None => xb + t,
        };
        let far_right = |side: Option<Weight>| match side {
            Some(Weight::Double) | None => xb + t,
            Some(w) => self.columns(w).1,
        };
        let near_left = |side: Option<Weight>| match side {
            Some(Weight::Double) => xb,
            Some(w) => self.columns(w).0,
            None => xa,
        };
        let far_left = |side: Option<Weight>| match side {
            Some(Weight::Double) | None => xa,
            Some(w) => self.columns(w).0,
        };

        if let Some(w) = up {
            let (l, r) = self.columns(w);
            if w == Weight::Double {
                let end = |facing: Option<Weight>, other: Option<Weight>| match facing {
                    Some(_) => near_bottom(facing),
                    None if down.is_some() => yq + t,
                    None => far_bottom(other),
                };
                shapes.push(rect(xa, y0, xa + t, end(left, right)));
                shapes.push(rect(xb, y0, xb + t, end(right, left)));
            } else {
                let end = if empty(horizontal) {
                    self.rows(w).1
                } else if crossing(horizontal, down) {
                    yp + t
                } else {
                    bottom(horizontal)
                };
                shapes.push(rect(l, y0, r, end));
            }
        }
        if let Some(w) = down {
            let (l, r) = self.columns(w);
            if w == Weight::Double {
                let start = |facing: Option<Weight>, other: Option<Weight>| match facing {
                    Some(_) => near_top(facing),
                    None if up.is_some() => yp,
                    None => far_top(other),
                };
                shapes.push(rect(xa, start(left, right), xa + t, y1));
                shapes.push(rect(xb, start(right, left), xb + t, y1));
            } else {
                let start = if empty(horizontal) {
                    self.rows(w).0
                } else if crossing(horizontal, up) {
                    yq
                } else {
                    top(horizontal)
                };
                shapes.push(rect(l, start, r, y1));
            }
        }
        if let Some(w) = left {
            let (top_y, bottom_y) = self.rows(w);
            if w == Weight::Double {
                let end = |facing: Option<Weight>, other: Option<Weight>| match facing {
                    Some(_) => near_right(facing),
                    None if right.is_some() => xb + t,
                    None => far_right(other),
                };
                shapes.push(rect(x0, yp, end(up, down), yp + t));
                shapes.push(rect(x0, yq, end(down, up), yq + t));
            } else {
                let end = if empty(vertical) {
                    self.columns(w).1
                } else if crossing(vertical, right) {
                    xa + t
                } else {
                    right_edge(vertical)
                };
                shapes.push(rect(x0, top_y, end, bottom_y));
            }
        }
        if let Some(w) = right {
            let (top_y, bottom_y) = self.rows(w);
            if w == Weight::Double {
                let start = |facing: Option<Weight>, other: Option<Weight>| match facing {
                    Some(_) => near_left(facing),
                    None if left.is_some() => xa,
                    None => far_left(other),
                };
                shapes.push(rect(start(up, down), yp, x1, yp + t));
                shapes.push(rect(start(down, up), yq, x1, yq + t));
            } else {
                let start = if empty(vertical) {
                    self.columns(w).0
                } else if crossing(vertical, left) {
                    xb
                } else {
                    left_edge(vertical)
                };
                shapes.push(rect(start, top_y, x1, bottom_y));
            }
        }
        shapes
    }

    fn dashes(&self, weight: Weight, count: u32, vertical: bool) -> Vec<Shape> {
        let thickness = self.thickness(weight);
        let (start, length) = if vertical {
            (self.cell.y0, self.height())
        } else {
            (self.cell.x0, self.width())
        };
        (0..count)
            .map(|i| {
                let a = start + (length * i as f32 / count as f32).round();
                let b = start + (length * (i + 1) as f32 / count as f32).round();
                let gap = ((b - a) / 3.0).round().max(1.0);
                let (a, b) = (a + (gap / 2.0).floor(), b - (gap / 2.0).ceil());
                if vertical {
                    let x = self.vx(thickness);
                    rect(x, a, x + thickness, b)
                } else {
                    let y = self.hy(thickness);
                    rect(a, y, b, y + thickness)
                }
            })
            .collect()
    }

    fn arc(&self, dx: f32, dy: f32) -> Shape {
        let t = self.light;
        let CellBox { x0, y0, x1, y1 } = self.cell;
        let cx = self.vx(t) + t / 2.0;
        let cy = self.hy(t) + t / 2.0;
        let (ex, ey) = (
            if dx > 0.0 { x1 } else { x0 },
            if dy > 0.0 { y1 } else { y0 },
        );
        let r = (ex - cx).abs().min((ey - cy).abs());
        let k = r * (1.0 - KAPPA);
        Shape::Stroke(
            vec![
                Step::Move(cx, ey),
                Step::Line(cx, cy + dy * r),
                Step::Curve {
                    to: (cx + dx * r, cy),
                    c1: (cx, cy + dy * k),
                    c2: (cx + dx * k, cy),
                },
                Step::Line(ex, cy),
            ],
            t,
        )
    }

    fn diagonal(&self, falling: bool) -> Shape {
        let CellBox { x0, y0, x1, y1 } = self.cell;
        let steps = if falling {
            vec![Step::Move(x0, y0), Step::Line(x1, y1)]
        } else {
            vec![Step::Move(x1, y0), Step::Line(x0, y1)]
        };
        Shape::Stroke(steps, self.light)
    }

    fn block(&self, index: u32) -> Vec<Shape> {
        let CellBox { x0, y0, x1, y1 } = self.cell;
        let fx = |k: u32| x0 + (self.width() * k as f32 / 8.0).round();
        let fy = |k: u32| y0 + (self.height() * k as f32 / 8.0).round();
        let (mx, my) = (fx(4), fy(4));
        let shade = |alpha: f32| Shape::Rect {
            x0,
            y0,
            x1,
            y1,
            alpha,
        };
        let quadrants = |ul: bool, ur: bool, ll: bool, lr: bool| {
            [
                (ul, rect(x0, y0, mx, my)),
                (ur, rect(mx, y0, x1, my)),
                (ll, rect(x0, my, mx, y1)),
                (lr, rect(mx, my, x1, y1)),
            ]
            .into_iter()
            .filter_map(|(on, shape)| on.then_some(shape))
            .collect()
        };
        match index {
            0x00 => vec![rect(x0, y0, x1, my)],
            0x01..=0x08 => vec![rect(x0, fy(8 - index), x1, y1)],
            0x09..=0x0f => vec![rect(x0, y0, fx(0x10 - index), y1)],
            0x10 => vec![rect(mx, y0, x1, y1)],
            0x11 => vec![shade(0.25)],
            0x12 => vec![shade(0.5)],
            0x13 => vec![shade(0.75)],
            0x14 => vec![rect(x0, y0, x1, fy(1))],
            0x15 => vec![rect(fx(7), y0, x1, y1)],
            0x16 => quadrants(false, false, true, false),
            0x17 => quadrants(false, false, false, true),
            0x18 => quadrants(true, false, false, false),
            0x19 => quadrants(true, false, true, true),
            0x1a => quadrants(true, false, false, true),
            0x1b => quadrants(true, true, true, false),
            0x1c => quadrants(true, true, false, true),
            0x1d => quadrants(false, true, false, false),
            0x1e => quadrants(false, true, true, false),
            0x1f => quadrants(false, true, true, true),
            _ => Vec::new(),
        }
    }

    fn scan_line(&self, index: u32) -> Vec<Shape> {
        let t = self.light;
        let step = [0.0, 1.0, 3.0, 4.0][index as usize];
        let y = self.cell.y0 + ((self.height() - t) * step / 4.0).round();
        vec![rect(self.cell.x0, y, self.cell.x1, y + t)]
    }

    fn corner(&self, bottom: bool) -> Vec<Shape> {
        let t = self.light;
        let CellBox { y0, x1, y1, .. } = self.cell;
        let x = self.vx(t);
        let y = if bottom { y1 - t } else { y0 };
        vec![rect(x, y0, x + t, y1), rect(x, y, x1, y + t)]
    }

    fn powerline(&self, index: u32) -> Vec<Shape> {
        let CellBox { x0, y0, x1, y1 } = self.cell;
        let mid = (y0 + y1) / 2.0;
        let half = self.height() / 2.0;
        let polygon = |points: &[(f32, f32)]| {
            let mut steps = vec![Step::Move(points[0].0, points[0].1)];
            steps.extend(points[1..].iter().map(|&(x, y)| Step::Line(x, y)));
            steps
        };
        let half_circle = |from: f32, to: f32| {
            let reach = (to - from) * KAPPA;
            vec![
                Step::Move(from, y0),
                Step::Curve {
                    to: (to, mid),
                    c1: (from + reach, y0),
                    c2: (to, mid - half * KAPPA),
                },
                Step::Curve {
                    to: (from, y1),
                    c1: (to, mid + half * KAPPA),
                    c2: (from + reach, y1),
                },
            ]
        };
        let stroke = |steps| Shape::Stroke(steps, self.light);
        match index {
            0x0 => vec![Shape::Fill(polygon(&[(x0, y0), (x1, mid), (x0, y1)]))],
            0x1 => vec![stroke(polygon(&[(x0, y0), (x1, mid), (x0, y1)]))],
            0x2 => vec![Shape::Fill(polygon(&[(x1, y0), (x0, mid), (x1, y1)]))],
            0x3 => vec![stroke(polygon(&[(x1, y0), (x0, mid), (x1, y1)]))],
            0x4 => vec![Shape::Fill(half_circle(x0, x1))],
            0x5 => vec![stroke(half_circle(x0, x1))],
            0x6 => vec![Shape::Fill(half_circle(x1, x0))],
            0x7 => vec![stroke(half_circle(x1, x0))],
            0x8 => vec![Shape::Fill(polygon(&[(x0, y0), (x1, y1), (x0, y1)]))],
            0xa => vec![Shape::Fill(polygon(&[(x1, y0), (x1, y1), (x0, y1)]))],
            0xc => vec![Shape::Fill(polygon(&[(x0, y0), (x1, y0), (x0, y1)]))],
            0xe => vec![Shape::Fill(polygon(&[(x0, y0), (x1, y0), (x1, y1)]))],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: CellBox = CellBox {
        x0: 0.0,
        y0: 0.0,
        x1: 8.0,
        y1: 16.0,
    };

    fn pixels(c: char) -> Vec<Vec<bool>> {
        let mut grid = vec![vec![false; 8]; 16];
        for shape in shapes(c, CELL) {
            let Shape::Rect { x0, y0, x1, y1, .. } = shape else {
                panic!("{c} is not drawn with rectangles");
            };
            assert!(x0 >= 0.0 && y0 >= 0.0 && x1 <= 8.0 && y1 <= 16.0, "{c}");
            assert!(x0 < x1 && y0 < y1, "{c}: {shape:?}");
            for row in grid.iter_mut().take(y1 as usize).skip(y0 as usize) {
                for pixel in row.iter_mut().take(x1 as usize).skip(x0 as usize) {
                    *pixel = true;
                }
            }
        }
        grid
    }

    fn art(c: char) -> String {
        pixels(c)
            .iter()
            .map(|row| row.iter().map(|&on| if on { '#' } else { '.' }).collect())
            .collect::<Vec<String>>()
            .join("\n")
    }

    #[test]
    fn draws_every_character_it_claims() {
        let claimed = ('\u{2300}'..='\u{25ff}')
            .chain('\u{e000}'..='\u{e0ff}')
            .filter(|&c| is_drawn(c));
        for c in claimed {
            assert!(!shapes(c, CELL).is_empty(), "{c} ({:x})", c as u32);
        }
        assert!(!is_drawn('a') && !is_drawn('⏺') && !is_drawn('\u{e0b9}'));
    }

    #[test]
    fn lines_reach_the_edges_they_point_to() {
        for code in (0x2500..=0x2503)
            .chain(0x250c..=0x254b)
            .chain(0x2550..=0x256c)
        {
            let c = char::from_u32(code).unwrap();
            let arms = BOX[(code - 0x2500) as usize].as_bytes();
            let grid = pixels(c);
            let column = |x: usize| (0..16).any(|y| grid[y][x]);
            let row = |y: usize| grid[y].iter().any(|&on| on);
            assert_eq!(row(0), arms[0] != b'.', "{c} up");
            assert_eq!(column(7), arms[1] != b'.', "{c} right");
            assert_eq!(row(15), arms[2] != b'.', "{c} down");
            assert_eq!(column(0), arms[3] != b'.', "{c} left");
        }
    }

    #[test]
    fn joins_lines_without_gaps() {
        assert_eq!(
            art('┌'),
            "........\n........\n........\n........\n........\n........\n........\n\
             ...#####\n...#....\n...#....\n...#....\n...#....\n...#....\n...#....\n\
             ...#....\n...#...."
        );
        assert_eq!(
            art('╔'),
            "........\n........\n........\n........\n........\n........\n\
             ..######\n..#.....\n..#.####\n..#.#...\n..#.#...\n..#.#...\n..#.#...\n\
             ..#.#...\n..#.#...\n..#.#..."
        );
        assert_eq!(
            art('╬'),
            "..#.#...\n..#.#...\n..#.#...\n..#.#...\n..#.#...\n..#.#...\n\
             ###.####\n........\n###.####\n..#.#...\n..#.#...\n..#.#...\n..#.#...\n\
             ..#.#...\n..#.#...\n..#.#..."
        );
        assert_eq!(
            art('╤'),
            "........\n........\n........\n........\n........\n........\n\
             ########\n........\n########\n...#....\n...#....\n...#....\n...#....\n\
             ...#....\n...#....\n...#...."
        );
        assert_eq!(
            art('┿'),
            "...#....\n...#....\n...#....\n...#....\n...#....\n...#....\n...#....\n\
             ########\n########\n...#....\n...#....\n...#....\n...#....\n...#....\n\
             ...#....\n...#...."
        );
    }

    #[test]
    fn fills_blocks_to_the_edges() {
        assert!(pixels('█').iter().flatten().all(|&on| on));
        assert_eq!(pixels('▀').iter().filter(|row| row[0]).count(), 8);
        assert_eq!(pixels('▁').iter().filter(|row| row[0]).count(), 2);
        assert_eq!(pixels('▏')[0].iter().filter(|&&on| on).count(), 1);
        assert_eq!(
            art('▚'),
            "####....\n####....\n####....\n####....\n####....\n####....\n####....\n####....\n\
             ....####\n....####\n....####\n....####\n....####\n....####\n....####\n....####"
        );
        assert!(matches!(
            shapes('▒', CELL)[..],
            [Shape::Rect { alpha: 0.5, .. }]
        ));
    }

    #[test]
    fn dashes_and_curves() {
        assert_eq!(shapes('┄', CELL).len(), 3);
        assert_eq!(shapes('┋', CELL).len(), 4);
        assert_eq!(shapes('╍', CELL).len(), 2);
        assert_eq!(art('⎿').lines().last(), Some("...#####"));
        let Shape::Stroke(steps, width) = &shapes('╭', CELL)[0] else {
            panic!("an arc is a stroke");
        };
        assert_eq!(*width, 1.0);
        assert_eq!(steps.first(), Some(&Step::Move(3.5, 16.0)));
        assert_eq!(steps.last(), Some(&Step::Line(8.0, 7.5)));
        assert!(matches!(shapes('\u{e0b0}', CELL)[..], [Shape::Fill(_)]));
    }
}
