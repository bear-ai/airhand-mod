// Limit only software AV1. Capture and encoder use the same nominal rate.
pub(super) fn budget(cpus: usize, short: u16, fps: u8) -> (u16, u8) {
    let (limit, rate) = match cpus {
        0..=2 => (720, 15),
        3..=4 => (1080, 24),
        5..=8 => (1440, 30),
        _ => (short, 60),
    };
    (if short == 0 { limit } else { short.min(limit) }, fps.clamp(1, rate))
}

pub(super) fn limits(short: u16, fps: u8) -> (u16, u8) {
    budget(std::thread::available_parallelism().map_or(1, |n| n.get()), short, fps)
}

#[test]
fn budgets_respect_user_caps() {
    assert_eq!(budget(2, 0, 60), (720, 15));
    assert_eq!(budget(4, 2160, 30), (1080, 24));
    assert_eq!(budget(6, 0, 60), (1440, 30));
    assert_eq!(budget(12, 0, 120), (0, 60));
    for n in 1..32 {
        assert_eq!(budget(n, 450, 10), (450, 10));
    }
}
