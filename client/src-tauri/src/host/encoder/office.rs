// Preserve real pixels only for the explicit low-frame-rate, original-size CPU path.
pub fn cpu_size(src: (u32, u32), normal: (u32, u32), short: u16, fps: u8) -> (u32, u32) {
    let (w, h) = src;
    if short == 0 && fps <= 30 && w.min(h) >= 64 && w.max(h) <= 5120 && w.min(h) <= 2880 {
        (w & !1, h & !1)
    } else {
        normal
    }
}
// Slightly steepen existing luma transitions, never create a new local extremum.
pub fn detail(y: &mut [u8], row: &mut Vec<u8>, w: usize) {
    if w < 3 || y.len() < 3 * w {
        return;
    }
    row.resize(w, 0);
    row.copy_from_slice(&y[..w]);
    for i in 1..y.len() / w - 1 {
        let base = i * w;
        let mut left = y[base];
        for j in 1..w - 1 {
            let k = base + j;
            let c = y[k];
            let a = row[j];
            let b = y[k + w];
            let r = y[k + 1];
            row[j] = c;
            let delta = 4 * c as i32 - (a as i32 + b as i32 + left as i32 + r as i32);
            let lo = left.min(a).min(b).min(r).min(c);
            let hi = left.max(a).max(b).max(r).max(c);
            y[k] = (c as i32 + (delta / 10).clamp(-12, 12)).clamp(lo as i32, hi as i32) as u8;
            left = c;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes() {
        let desktop = (5120, 2880);
        let normal = (3840, 2160);
        assert_eq!(cpu_size(desktop, normal, 0, 24), desktop);
        assert_eq!(cpu_size(desktop, normal, 0, 30), desktop);
        assert_eq!(cpu_size(desktop, normal, 2160, 24), normal);
        assert_eq!(cpu_size(desktop, normal, 0, 60), normal);
        assert_eq!(cpu_size((1280, 800), (1280, 800), 0, 15), (1280, 800));
    }
    #[test]
    fn edges() {
        let mut y = [16, 16, 16, 16, 190, 235, 16, 16, 16];
        detail(&mut y, &mut vec![], 3);
        assert_eq!(y[4], 202);
        assert_eq!(y[5], 235);
        let mut flat = [100; 100];
        detail(&mut flat, &mut vec![], 10);
        assert_eq!(flat, [100; 100]);
    }
}
