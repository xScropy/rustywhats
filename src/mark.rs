//! The program's own mark: a W that runs on into a speech bubble, in one
//! line. Drawn by calculation, so it is sharp at every size. The build script
//! uses this file too, for the program's icon. `assets/logo.svg` is the same
//! drawing.

/// Where the line starts, on a tile 512 wide.
const START: [f32; 2] = [172.0, 206.0];
/// Each bend: two points that pull it, and its end. Straight parts have the
/// ends themselves there.
const LINE: [[[f32; 2]; 3]; 13] = [
    straight([172.0, 206.0], [214.0, 318.0]),
    straight([214.0, 318.0], [256.0, 222.0]),
    straight([256.0, 222.0], [298.0, 318.0]),
    straight([298.0, 318.0], [346.0, 190.0]),
    [[362.0, 140.0], [316.0, 96.0], [256.0, 96.0]],
    [[164.0, 96.0], [92.0, 160.0], [92.0, 246.0]],
    [[92.0, 292.0], [112.0, 332.0], [146.0, 360.0]],
    straight([146.0, 360.0], [126.0, 420.0]),
    [[122.0, 432.0], [134.0, 442.0], [146.0, 436.0]],
    straight([146.0, 436.0], [212.0, 402.0]),
    [[226.0, 405.0], [241.0, 406.0], [256.0, 406.0]],
    [[348.0, 406.0], [420.0, 338.0], [420.0, 250.0]],
    [[420.0, 214.0], [408.0, 182.0], [388.0, 156.0]],
];

const fn straight(from: [f32; 2], to: [f32; 2]) -> [[f32; 2]; 3] {
    [from, to, to]
}

/// The line as short straight steps, on a tile 1 wide.
fn steps() -> Vec<[f32; 2]> {
    let mut steps = vec![START];
    let mut from = START;
    for [a, b, to] in LINE {
        let count = if a == from { 1 } else { 12 };
        for step in 1..=count {
            let (t, u) = (step as f32 / count as f32, 1.0 - step as f32 / count as f32);
            let at = |axis: usize| {
                u * u * u * from[axis] + 3.0 * u * u * t * a[axis] + 3.0 * u * t * t * b[axis] + t * t * t * to[axis]
            };
            steps.push([at(0), at(1)]);
        }
        from = to;
    }
    steps.into_iter().map(|step| step.map(|part| part / 512.0)).collect()
}

/// Premultiplied blue, green, red and alpha, `side` pixels each way. A dot in
/// the corner tells of unread messages.
pub fn pixels(side: u32, dot: bool) -> Vec<u8> {
    const STEPS: u32 = 4;
    let line = steps();
    // A little bolder where it is small, or the line would fade.
    let half = if side <= 24 { 0.043 } else { 0.0332 };
    let mut data = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0f32; 4];
            for step in 0..STEPS * STEPS {
                let at = |pixel: u32, step: u32| (pixel as f32 + (step as f32 + 0.5) / STEPS as f32) / side as f32;
                let color = sample(at(x, step % STEPS), at(y, step / STEPS), dot, &line, half);
                sum.iter_mut().zip(color).for_each(|(sum, part)| *sum += part);
            }
            data.extend(sum.map(|part| (part * 255.0 / (STEPS * STEPS) as f32).round() as u8));
        }
    }
    data
}

fn sample(x: f32, y: f32, dot: bool, line: &[[f32; 2]], half: f32) -> [f32; 4] {
    if dot {
        let away = ((x - 0.80).powi(2) + (y - 0.20).powi(2)).sqrt();
        if away < 0.19 {
            return [0.93, 0.50, 0.18, 1.0];
        }
        if away < 0.25 {
            return [0.0; 4];
        }
    }
    let radius = 0.2266;
    let outside = |at: f32| (radius - at).max(at - (1.0 - radius)).max(0.0);
    if outside(x).hypot(outside(y)) > radius {
        return [0.0; 4];
    }
    let is_near = |pair: &[[f32; 2]]| {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let along = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
        (x - ax - along * dx).hypot(y - ay - along * dy) < half
    };
    if line.windows(2).any(is_near) {
        return [0.925, 0.965, 1.0, 1.0];
    }
    // From a light orange at the top left to a deep one.
    let part = ((0.6 * x + y) / 1.36).clamp(0.0, 1.0);
    let mix = |from: f32, to: f32| from + (to - from) * part;
    [mix(0.239, 0.071), mix(0.478, 0.227), mix(1.0, 0.788), 1.0]
}
