//! Route only an unambiguous active RDP login of the local VPS owner.
pub(super) fn choose(
    console: u32,
    mut active: impl Iterator<Item = u32>,
    eligible: impl FnOnce(u32) -> bool,
) -> u32 {
    match (active.next(), active.next()) {
        (Some(id), None) if id != console && id != 0 && id != u32::MAX && eligible(id) => id,
        _ => console,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rdp_then_disconnect_and_reconnect() {
        for (sessions, expected) in [(vec![2], 2), (vec![], 1), (vec![1], 1), (vec![4], 4)] {
            assert_eq!(choose(1, sessions.into_iter(), |_| true), expected);
        }
    }
    #[test]
    fn no_foreign_or_ambiguous_target() {
        assert_eq!(choose(1, [2].into_iter(), |_| false), 1);
        for ids in [vec![2, 3], vec![0], vec![u32::MAX], vec![1, 2]] {
            assert_eq!(choose(1, ids.into_iter(), |_| true), 1);
        }
    }
}
