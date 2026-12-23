//! How fast a match may be played.

use std::ops::RangeInclusive;

use crate::GameData;

impl GameData {
    /// The speeds a match may be played at, as powers of two: 0 for as
    /// fast as the game's own time, 1 for twice as fast.
    pub fn game_speeds(&self) -> RangeInclusive<f32> {
        let slowest = self.svar_or(|s| s.game_speed_min, -2.0);
        let fastest = self.svar_or(|s| s.game_speed_max, 2.0);
        slowest.min(fastest)..=fastest.max(slowest)
    }

    /// Game seconds a tick lasts, if the data gives a rate a match can be
    /// played at.
    pub fn tick(&self) -> Option<f32> {
        self.svar(|s| s.game_ticks_per_game_second)
            .and_then(lasting)
    }
}

/// The ticks a second a match can be played at: a sim that looks at things
/// once a second needs at least the one.
const RATES: RangeInclusive<f32> = 1.0..=1000.0;

/// How long each of `rate` ticks a second lasts, if it's one of [`RATES`].
fn lasting(rate: f32) -> Option<f32> {
    RATES.contains(&rate).then(|| rate.recip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs;

    #[test]
    fn a_tick_lasts_its_share_of_a_second_if_the_rate_is_one() {
        let svars: defs::SVars = crate::tests::read(
            "[SVars]\n{\n\tfixed GameTicksPerGameSecond = 20\n}\n",
            "SVars",
        );
        assert_eq!(
            svars.game_ticks_per_game_second.and_then(lasting),
            Some(0.05)
        );
        assert_eq!(lasting(16.0), Some(0.0625));
        for rate in [0.0, -16.0, 1e-30, 1e12, f32::NAN] {
            assert_eq!(lasting(rate), None, "{rate}");
        }
    }
}
