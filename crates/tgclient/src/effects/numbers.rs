//! Damage and heal numbers: the health each hit takes and each heal gives
//! back, risen from the thing as a text effect while the option's on.

use bevy::prelude::*;
use tgsim::{Dealing, Dealt, ShotAt as Aim, Target};

use super::notice::When;
use super::{Effects, Play, Source};

/// Whether damage and heal numbers show, as the options or Ctrl-D have it.
#[derive(Resource, Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct DamageNumbers(pub bool);

/// What the hotkeys name flipping it.
const FLIP: &str = "ToggleUVar ViewShowDamage";

/// Flips [`DamageNumbers`] when asked.
pub(super) fn flip(
    mut intents: MessageReader<crate::intent::Intent>,
    mut numbers: ResMut<DamageNumbers>,
) {
    if crate::intent::asked(&mut intents, FLIP) {
        numbers.0 = !numbers.0;
    }
}

/// What a number shows in place of its effect's own text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Words {
    pub(super) says: String,
    /// Its colour, where it isn't the effect's own.
    pub(super) colour: Option<[f32; 3]>,
    /// Metres right of its spot, as the screen sees it.
    pub(super) right: f32,
}

/// The row of damage numbers the last one began or joined.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Row {
    time: f32,
    to: Target,
    by: Option<Target>,
    /// How far right of the row's first the last one went.
    right: f32,
    /// How many characters the last one has.
    chars: usize,
}

/// What `d` shows and how far along its row, which it carries on or
/// begins: a damage number joins the row of the one just before it if
/// that was at the same moment on the same spot, a heal never does
/// ([effects](../../../../docs/spec/effects.toml#damage-number-row)).
/// `spacing` is the metres between neighbouring characters' centres.
pub(super) fn lay(row: &mut Option<Row>, d: &Dealt, spacing: f32) -> (String, f32) {
    let whole = (d.amount.trunc() as i64).to_string();
    let Dealing::Damage { additive, .. } = d.what else {
        *row = None;
        return (whole, 0.0);
    };
    let same = |r: &Row| r.time == d.time && r.to == d.to && r.by == d.by;
    let (says, right) = match row.filter(same) {
        Some(r) => {
            let says = if additive { format!("+{whole}") } else { whole };
            let chars = says.chars().count();
            let right = r.right + spacing * (r.chars + chars) as f32 / 2.0;
            (says, right)
        }
        None => (whole, 0.0),
    };
    *row = Some(Row {
        time: d.time,
        to: d.to,
        by: d.by,
        right,
        chars: says.chars().count(),
    });
    (says, right)
}

impl Effects {
    /// Queues the number for `d`, if `on`, keeping its row up to date
    /// either way.
    pub(super) fn deal(&mut self, d: &Dealt, on: bool, at: f64) {
        let (says, right) = lay(&mut self.row, d, self.numbers.spacing);
        let (vfx, colour) = match &d.what {
            Dealing::Damage { kind, .. } => {
                let colour = kind.as_ref().and_then(|k| self.numbers.colours.get(k));
                (
                    &self.numbers.damage,
                    Some(colour.copied().unwrap_or([1.0; 3])),
                )
            }
            Dealing::Heal => (&self.numbers.heal, None),
        };
        let Some(vfx) = vfx.clone().filter(|_| on) else {
            return;
        };
        // From the side facing what dealt it, or the thing itself.
        let (at_spot, source) = match d.by {
            Some(by) => ("TARGET_HIT_POSITION", Source::Thing(by)),
            None => ("SELF", Source::Thing(d.to)),
        };
        let cue = super::bare_cue(vfx, at_spot);
        let when = When {
            at,
            time: d.time,
            weapon: None,
            landed: None,
        };
        let play = Play {
            cue,
            source,
            target: Some(Aim::Thing(d.to)),
            aimed: None,
            time: when.time,
            landed: None,
            weapon: None,
            cause: None,
            passes: false,
            words: Some(Words {
                says,
                colour,
                right,
            }),
        };
        self.queued.push((when.at, play));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tgdata::Id;

    fn hit(number: u64, to: usize, amount: f32, additive: bool) -> Dealt {
        Dealt {
            number,
            time: 7.0,
            to: Target::Unit(to),
            amount,
            by: Some(Target::Unit(0)),
            what: Dealing::Damage {
                kind: Some(Id::from("gunfire")),
                additive,
            },
        }
    }

    fn heal(number: u64, to: usize) -> Dealt {
        Dealt {
            what: Dealing::Heal,
            ..hit(number, to, 3.0, false)
        }
    }

    #[test]
    fn numbers_show_the_whole_health_toward_zero() {
        let mut row = None;
        assert_eq!(lay(&mut row, &hit(1, 1, 12.9, false), 0.8).0, "12");
        let mut row = None;
        assert_eq!(lay(&mut row, &hit(1, 1, 0.6, false), 0.8).0, "0");
    }

    #[test]
    fn hits_together_on_one_spot_go_in_a_row_to_the_right() {
        let mut row = None;
        let laid: Vec<_> = [
            hit(1, 1, 10.0, false),
            hit(2, 1, 250.0, true),
            hit(3, 1, 5.0, false),
        ]
        .iter()
        .map(|d| lay(&mut row, d, 0.8))
        .collect();
        // "10" then "+250", centres 1 + 2 characters apart, then "5" 2 +
        // 0.5 characters further.
        let expected = [("10", 0.0), ("+250", 2.4), ("5", 4.4)];
        for ((says, right), (want, at)) in laid.iter().zip(expected) {
            assert_eq!(says, want);
            assert!((right - at).abs() < 1e-5, "{right} for {at}");
        }
    }

    #[test]
    fn a_number_starts_a_new_row_after_anything_else() {
        let mut row = None;
        lay(&mut row, &hit(1, 1, 10.0, false), 0.8);
        // On another thing.
        assert_eq!(
            lay(&mut row, &hit(2, 2, 10.0, true), 0.8),
            ("10".into(), 0.0)
        );
        // A heal between two hits on one thing.
        lay(&mut row, &heal(3, 2), 0.8);
        assert_eq!(
            lay(&mut row, &hit(4, 2, 10.0, true), 0.8),
            ("10".into(), 0.0)
        );
        // A later moment.
        let later = Dealt {
            time: 8.0,
            ..hit(5, 2, 10.0, false)
        };
        assert_eq!(lay(&mut row, &later, 0.8).1, 0.0);
    }

    #[test]
    fn the_hotkeys_flip_them() {
        let mut app = App::new();
        app.add_message::<crate::intent::Intent>()
            .init_resource::<DamageNumbers>()
            .add_systems(Update, flip);
        app.world_mut()
            .write_message(crate::intent::Intent::from(FLIP));
        app.update();
        assert!(app.world().resource::<DamageNumbers>().0);
        app.update();
        assert!(app.world().resource::<DamageNumbers>().0);
    }

    #[test]
    fn heals_never_join_a_row() {
        let mut row = None;
        lay(&mut row, &hit(1, 1, 10.0, false), 0.8);
        assert_eq!(lay(&mut row, &heal(2, 1), 0.8), ("3".into(), 0.0));
        lay(&mut row, &heal(3, 1), 0.8);
        assert_eq!(lay(&mut row, &heal(4, 1), 0.8).1, 0.0);
    }
}
