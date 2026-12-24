//! The interface's look, and the pieces screens are built from. Screens say
//! what part each colour plays, as a [`Surface`], [`Ink`] or [`Edge`], and
//! [`Theme`] says what that looks like, so changing the theme restyles the
//! whole interface, even while it's up. [`Shade`] and [`Meter`] do the same
//! for pictures and bars.

mod buttons;
mod controls;
mod fonts;
mod hints;
mod images;
mod panels;
mod theme;

use bevy::prelude::*;

pub use buttons::{
    ButtonId, CLICKS, Card, Chosen, Click, SpawnButton, button, called, card, choice_called,
    clickable, disabled, inert, padded, shaped_button, slug, switch, toggle,
};
use buttons::{click, highlight};
pub use controls::{
    CHECKBOX_PAD, Dropdown, Meter, Shown, arrow, checkbox, dropdown, dropdown_opener, list_item,
    meter, rise, slider,
};
use controls::{fill, place_thumbs, tick};
use fonts::faces;
pub use fonts::{Faces, Font, HUD, Marked, coloured, font, label, marked, said, text};
#[cfg(test)]
pub use hints::Docked;
pub use hints::{
    Docks, Hint, HintBeneath, Hinted, Piece, Tooltips, glyph, hint_box, pieces, stretches, tinted,
    tooltip,
};
use hints::{hint, spawn_hint};
pub(crate) use hints::{hinted_words, tooltip_words};
pub use images::{GEM, Gem, ImageCache, load_gem, read_image, side_mark};
pub(crate) use images::{GLYPH_DIR, clear, glyphs, resource_icons, rgba8};
pub use panels::{
    Blocks, CORNER, Covers, OfMap, Panels, WELL_CORNER, backed, dialog, display, framed, hanging,
    layer, ledge, panel, pointer_away, scrim, shelf, show, visible, well,
};
pub use theme::{Choice, Edge, Gauge, Ink, Shade, Surface, Theme, choice};
use theme::{edge, ink, paint, shade};

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Theme>()
            .init_resource::<Hinted>()
            .init_resource::<Tooltips>()
            .add_systems(Startup, (faces, spawn_hint))
            .add_systems(Update, hint)
            // Before layout, which a meter's fill width and a slider's
            // thumb feed, so that what's spawned in Update is drawn right
            // from its first frame.
            .add_systems(
                PostUpdate,
                (
                    // After Update, where switches are set, so a box is
                    // ticked from the frame its switch is.
                    tick.before(paint).before(ink).before(edge),
                    // So a button laid out again is drawn as chosen from
                    // its first frame, not as idle for one.
                    highlight.before(tick).before(paint).before(edge),
                    paint,
                    ink,
                    edge,
                    shade,
                    fill,
                    place_thumbs,
                )
                    .before(bevy::ui::UiSystems::Prepare),
            )
            .add_observer(click);
    }
}
