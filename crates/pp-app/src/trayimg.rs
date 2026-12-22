//! Tray icon pixels per state (generated; no image assets). 44x44 RGBA for a 22pt menu-bar slot.
use pp_daemon::notify::TrayState;

pub const SIZE: u32 = 44;

const BG: [u8; 4] = [32, 38, 56, 255];
const DOT: [u8; 4] = [120, 200, 160, 255];
pub const ARMED: [u8; 4] = [80, 210, 120, 255];
pub const ATTENTION: [u8; 4] = [255, 160, 0, 255];
pub const NEEDS_YOU: [u8; 4] = [235, 70, 70, 255];

fn put(buf: &mut [u8], x: i32, y: i32, c: [u8; 4]) {
    if x >= 0 && y >= 0 && (x as u32) < SIZE && (y as u32) < SIZE {
        let i = ((y as u32 * SIZE + x as u32) * 4) as usize;
        buf[i..i + 4].copy_from_slice(&c);
    }
}

fn disc(buf: &mut [u8], cx: f32, cy: f32, r: f32, c: [u8; 4]) {
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            if dx * dx + dy * dy <= r * r {
                put(buf, x, y, c);
            }
        }
    }
}

/// Centre of the status dot (bottom-right).
pub const STATUS_CENTRE: (i32, i32) = (34, 34);

pub fn render(state: TrayState) -> Vec<u8> {
    let mut buf = vec![0u8; (SIZE * SIZE * 4) as usize];
    // rounded square
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let (ex, ey) = (
                (x.min(SIZE as i32 - 1 - x)) as f32,
                (y.min(SIZE as i32 - 1 - y)) as f32,
            );
            let r = 9.0f32;
            let inside = if ex < r && ey < r {
                (r - ex - 0.5).powi(2) + (r - ey - 0.5).powi(2) <= r * r
            } else {
                true
            };
            if inside && ex >= 2.0 && ey >= 2.0 {
                put(&mut buf, x, y, BG);
            }
        }
    }
    // parliament arc: five dots on a semicircle
    for i in 0..5 {
        let a = std::f32::consts::PI * (0.1 + 0.8 * i as f32 / 4.0);
        let (cx, cy) = (
            22.0 + (a + std::f32::consts::PI).cos() * 12.0,
            26.0 + (a + std::f32::consts::PI).sin() * 12.0,
        );
        disc(&mut buf, cx, cy, 2.6, DOT);
    }
    let colour = match state {
        TrayState::Idle => None,
        TrayState::Armed(_) => Some(ARMED),
        TrayState::Attention(_) => Some(ATTENTION),
        TrayState::NeedsYou(_) => Some(NEEDS_YOU),
    };
    if let Some(c) = colour {
        disc(
            &mut buf,
            STATUS_CENTRE.0 as f32,
            STATUS_CENTRE.1 as f32,
            8.0,
            [255, 255, 255, 255],
        );
        disc(
            &mut buf,
            STATUS_CENTRE.0 as f32,
            STATUS_CENTRE.1 as f32,
            6.0,
            c,
        );
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(b: &[u8], x: i32, y: i32) -> [u8; 4] {
        let i = ((y as u32 * SIZE + x as u32) * 4) as usize;
        [b[i], b[i + 1], b[i + 2], b[i + 3]]
    }

    #[test]
    fn buffer_has_the_right_size_and_a_visible_glyph() {
        let b = render(TrayState::Idle);
        assert_eq!(b.len(), (SIZE * SIZE * 4) as usize);
        assert_eq!(px(&b, 22, 22)[3], 255, "centre is opaque");
        assert_eq!(px(&b, 0, 0)[3], 0, "corner is transparent");
    }

    #[test]
    fn the_status_dot_colour_reflects_the_state() {
        let (x, y) = STATUS_CENTRE;
        assert_eq!(px(&render(TrayState::Armed(2)), x, y), ARMED);
        assert_eq!(px(&render(TrayState::Attention(1)), x, y), ATTENTION);
        assert_eq!(px(&render(TrayState::Idle), x, y), BG, "idle has no dot");
        assert_ne!(render(TrayState::Armed(1)), render(TrayState::Attention(1)));
    }
}
