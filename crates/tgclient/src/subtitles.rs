//! The subtitles of the lines of speech the map's triggers play: shown a
//! part at a time in the layouts' subtitle panel, over the bottom
//! letterbox bar, beside the line's portrait where it has one, and as a
//! line in the message log when the letterbox is off.

use bevy::prelude::*;
use bevy::text::Font as Face;
use tgdata::Id;
use tgdata::widgets::{Rect, Widget};
use tgrender::MapAssets;
use tgrender::portrait::{Sitter, Stage};

use crate::hud::original::lettering::Letters;
use crate::messages::MessageLog;
use crate::paused::LayoutFont;
use crate::sound::Sounds;
use crate::{Drawn, Loaded, Orders, Screen, Sim};

/// The layout file the panel's in, the widget that holds it there, and
/// its name; within it, the label without a portrait, and the portrait's
/// slot and the label beside it.
const FILE: &str = "UI/Game/game_interface.tgi";
const HOLDER: &str = "Game";
const PANEL: &str = "Subtitles";
const LABEL: &str = "LabelNoModel";
const MODEL: &str = "Model";
const BESIDE: &str = "Label";

/// How many pixels the portrait is drawn with for each of the layouts'.
const PORTRAIT_DENSITY: f32 = 2.0;

pub(crate) struct SubtitlesPlugin;

/// A subtitle shown only in its own panel, as the message log doesn't
/// post it, at a time in game seconds.
#[derive(Message, Debug, Clone)]
pub(crate) struct PanelOnly {
    pub(crate) at: f32,
    pub(crate) text: String,
}

impl Plugin for SubtitlesPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<Started>()
            .add_message::<PanelOnly>()
            .init_resource::<Subtitles>()
            .add_systems(OnEnter(Screen::Match), spawn)
            .add_systems(
                Update,
                (start, show.in_set(Shown))
                    .chain()
                    .run_if(in_state(Screen::Match))
                    .run_if(resource_exists::<Panel>),
            );
    }
}

/// Whether subtitles are on, where the options say; otherwise the data
/// files do.
#[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
pub(crate) struct Subtitles(pub Option<bool>);

/// Where the subtitle showing is worked out, and so what it has the
/// banner show.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Shown;

/// A line of speech started playing, or would have but for being
/// `played`.
#[derive(Message)]
pub(crate) struct Started {
    pub(crate) audio: Id,
    pub(crate) played: bool,
}

/// The panel's text boxes, and where a line's portrait is drawn.
#[derive(Resource)]
struct Panel {
    /// Across the panel, for a line without a portrait.
    plain: TextBox,
    /// Beside the portrait, for a line with one.
    beside: Option<TextBox>,
    /// The banner's label, which a subtitle is copied to outside the
    /// letterbox, cut to its own size.
    banner: Option<TextBox>,
    letters: Letters,
    showing: Option<Showing>,
    stage: Option<Stage>,
}

/// A label's text box, in the layouts' pixels, and the font it's in.
struct TextBox {
    width: f32,
    height: f32,
    font: String,
}

/// A subtitle on screen: its parts, the one showing, how long that one
/// has left, whether its line is playing rather than unplayed, and
/// whether its portrait sits beside it.
struct Showing {
    parts: Vec<Part>,
    /// Its parts as cut for the banner, and how long it's been showing.
    banner: Vec<Part>,
    elapsed: f32,
    at: usize,
    left: f32,
    played: bool,
    portrait: bool,
}

/// Some of a subtitle's text, shown for its share of the subtitle's time.
#[derive(Debug, PartialEq)]
struct Part {
    text: String,
    seconds: f32,
}

/// The panel's text: across it, or beside the portrait.
#[derive(Component)]
struct Words {
    beside: bool,
}

/// The panel's portrait slot.
#[derive(Component)]
struct Portrait;

type Portraits<'w, 's> = Query<
    'w,
    's,
    (&'static mut ImageNode, &'static mut Visibility),
    (With<Portrait>, Without<Words>),
>;

/// Which of the panel's text across it, text beside the portrait and the
/// portrait show: only under the letterbox, and only with a part to show.
fn showing_of(part: bool, letterboxed: bool, portrait: bool) -> [bool; 3] {
    let up = part && letterboxed;
    [up && !portrait, up && portrait, up && portrait]
}

/// Splits `text` into the parts shown in turn: as much as fits `lines`
/// lines, each as long as `fits` lets it be, ending after the last full
/// stop within that where there is one. Each part lasts its share of
/// `length` by characters.
fn parts(text: &str, lines: usize, fits: impl Fn(&str) -> bool, length: f32) -> Vec<Part> {
    let total = text.trim().chars().count().max(1) as f32;
    let words: Vec<&str> = text.split_whitespace().collect();
    let stop = |w: &&str| w.trim_end_matches(['"', '\'', ')']).ends_with('.');
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut j = i;
        for _ in 0..lines.max(1) {
            if j == words.len() {
                break;
            }
            // A line holds at least one word, however long.
            let mut k = j + 1;
            while k < words.len() && fits(&words[j..=k].join(" ")) {
                k += 1;
            }
            j = k;
        }
        let end = match j < words.len() {
            true => (words[i..j].iter().rposition(stop)).map_or(j, |p| i + p + 1),
            false => j,
        };
        let part = words[i..end].join(" ");
        let seconds = length * part.chars().count() as f32 / total;
        out.push(Part {
            text: part,
            seconds,
        });
        i = end;
    }
    // The last takes what's left, so the subtitle lasts its whole length.
    let before: f32 = out.iter().rev().skip(1).map(|p| p.seconds).sum();
    if let Some(last) = out.last_mut() {
        last.seconds = (length - before).max(0.0);
    }
    out
}

/// The part of `parts` due `elapsed` seconds in, and how long it has
/// left; the last, with none, once they've all run.
fn at(parts: &[Part], elapsed: f32) -> Option<(&str, f32)> {
    let mut until = 0.0;
    for part in parts {
        until += part.seconds;
        if elapsed < until {
            return Some((&part.text, until - elapsed));
        }
    }
    parts.last().map(|p| (p.text.as_str(), 0.0))
}

/// How long `parts` run past `elapsed` seconds in.
fn beyond(parts: &[Part], elapsed: f32) -> f32 {
    (parts.iter().map(|p| p.seconds).sum::<f32>() - elapsed).max(0.0)
}

/// Puts the panel up, empty, where the layouts have it.
fn spawn(
    mut commands: Commands,
    loaded: Res<Loaded>,
    mut faces: ResMut<Assets<Face>>,
    mut images: ResMut<Assets<Image>>,
) {
    let game = &loaded.game;
    let panel = (game.screen_widget(FILE, HOLDER))
        .and_then(|holder| holder.children.into_iter().find(|w| w.name == PANEL));
    let Some(panel) = panel else {
        warn!("{FILE}: no {PANEL} panel");
        return;
    };
    let bounds = panel.bounds(Rect::SCREEN);
    let mut letters = Letters::default();
    let stage = crate::paused::spawn_stage(&mut commands, crate::ui::layer::SUBTITLES);
    let mut label = |name: &str, beside: bool| {
        let (at, label) = text_box(&panel, name, bounds)?;
        let font = label.font.clone().unwrap_or_default();
        let (text_font, size) = letters.layout_font(game, &mut faces, &font)?;
        let holder = commands
            .spawn((
                Node {
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..crate::hud::original::on_screen(at)
                },
                Pickable::IGNORE,
                ChildOf(stage),
            ))
            .id();
        commands.spawn((
            Words { beside },
            LayoutFont(size),
            Text::default(),
            text_font,
            TextColor(Color::srgb_from_array(label.colour)),
            TextLayout::new(Justify::Center, LineBreak::WordOrCharacter),
            Visibility::Hidden,
            Pickable::IGNORE,
            ChildOf(holder),
        ));
        Some(TextBox {
            width: at.width(),
            height: at.height(),
            font,
        })
    };
    let Some(plain) = label(LABEL, false) else {
        warn!("{FILE}: no {LABEL} in {PANEL}");
        return;
    };
    let beside = label(BESIDE, true);
    let slot = panel.child(MODEL).map(|m| m.bounds(bounds));
    let portraits = slot.filter(|_| beside.is_some()).map(|at| {
        commands.spawn((
            Portrait,
            crate::object_display::picture_node(None),
            crate::hud::original::on_screen(at),
            Visibility::Hidden,
            Pickable::IGNORE,
            ChildOf(stage),
        ));
        let width = (at.width() * PORTRAIT_DENSITY).round().max(1.0) as u32;
        let portraits = Stage::apart(&mut commands, &mut images, width);
        commands
            .entity(portraits.camera())
            .insert(DespawnOnExit(Screen::Match));
        portraits
    });
    let banner = crate::banner::layout(game).map(|(panel, label)| {
        let at = crate::banner::label_bounds(&panel, &label);
        let font = label.font.unwrap_or_default();
        letters.read(game, &mut faces, &font);
        TextBox {
            width: at.width(),
            height: at.height(),
            font,
        }
    });
    commands.insert_resource(Panel {
        plain,
        beside,
        banner,
        letters,
        showing: None,
        stage: portraits,
    });
}

/// The bounds of the text in `panel`'s label `name`, its panel at `bounds`,
/// and how it's written.
fn text_box(
    panel: &Widget,
    name: &str,
    bounds: Rect,
) -> Option<(Rect, tgdata::widgets::ViewElement)> {
    let label = panel.child(name)?;
    let at = label.bounds(bounds);
    let text = label.label_part()?;
    Some((text.bounds.place(at), text.clone()))
}

/// Starts the subtitle of a line that's started playing, in place of any
/// showing, with its portrait beside it where it has one, and posts its
/// line in the message log outside the letterbox.
#[allow(clippy::too_many_arguments)]
fn start(
    mut commands: Commands,
    mut started: MessageReader<Started>,
    mut panel: ResMut<Panel>,
    loaded: Res<Loaded>,
    mut drawn: ResMut<Drawn>,
    mut assets: MapAssets,
    mut sounds: ResMut<Sounds>,
    mut log: ResMut<MessageLog>,
    chosen: Res<Subtitles>,
    sim: Option<Res<Sim>>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time>,
    mut panel_only: MessageWriter<PanelOnly>,
) {
    let Some(Started { audio, played }) = started.read().last() else {
        return;
    };
    // A line that names no audio does nothing, leaving the one playing.
    let Some(audio) = sounds.audio(audio) else {
        return;
    };
    panel.showing = None;
    if !shown(&log, *chosen) {
        return;
    }
    let Some(subtitle) = audio.subtitle.as_ref() else {
        return;
    };
    let game = &loaded.game;
    let text = game.strings().localized(&subtitle.text);
    let length = match (*played, subtitle.duration > 0.0) {
        // One that can't be played shows for its noted length, at once.
        (false, _) => subtitle.noted,
        (true, true) => Some(subtitle.duration),
        (true, false) => (audio.files.first()).and_then(|f| game.audio_seconds(f)),
    };
    let Some(length) = length.filter(|l| *l > 0.0) else {
        warn!("{}: no length for its subtitle", audio.files.join(", "));
        return;
    };
    let panel = &mut *panel;
    let portrait = match (&mut panel.stage, &subtitle.portrait) {
        (Some(stage), Some(id)) if panel.beside.is_some() => {
            let sun = &loaded.map.sun;
            stage.sun(&mut commands, sun.diffuse, sun.ambient);
            let towards = Dir3::new(tgrender::space::in_world(sun.direction));
            let sitter = Sitter::Face(id.clone());
            let (models, assets) = (&mut drawn.0, &mut assets.models());
            let sat = models.sit(
                &mut commands,
                assets,
                stage,
                &sitter,
                false,
                towards.unwrap_or(Dir3::NEG_Y),
            );
            if !sat {
                warn!("{}: no portrait {id} to show", audio.files.join(", "));
            }
            for spawned in stage.spawned() {
                commands
                    .entity(spawned)
                    .insert(DespawnOnExit(Screen::Match));
            }
            sat
        }
        _ => false,
    };
    let cut = |b: &TextBox| {
        let (_, line) = panel.letters.measure(&b.font, "");
        let lines = ((b.height / line.max(1.0)) as usize).max(1);
        let fits = |words: &str| panel.letters.measure(&b.font, words).0 <= b.width;
        parts(&text, lines, fits, length)
    };
    let shown = match (portrait, &panel.beside) {
        (true, Some(beside)) => cut(beside),
        _ => cut(&panel.plain),
    };
    let banner = panel.banner.as_ref().map_or_else(Vec::new, cut);
    if let Some(first) = shown.first() {
        let left = first.seconds;
        let played = *played;
        panel.showing = Some(Showing {
            parts: shown,
            banner,
            elapsed: 0.0,
            at: 0,
            left,
            played,
            portrait,
        });
    }
    let at = sim.as_ref().map_or(0.0, |s| s.0.time);
    if !crate::curtains::interface_up(sim, fixed) {
        panel_only.write(PanelOnly { at, text });
    } else if log.post(crate::messages::TUTORIAL, text, None, time.elapsed_secs()) {
        log.sound(&time, &mut sounds);
    }
}

/// The user setting that turns subtitles on and off.
pub(crate) const SETTING: &str = "ViewShowSubtitles";

/// Whether subtitles are on.
fn shown(log: &MessageLog, chosen: Subtitles) -> bool {
    chosen
        .0
        .unwrap_or_else(|| log.look.vars.flag(SETTING, true))
}

/// Steps the subtitle on through its parts in real time, standing still
/// while the match is paused, and shows the part it's at, and its portrait,
/// while the letterbox is up.
#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    mut panel: ResMut<Panel>,
    mut copied: ResMut<crate::banner::Copied>,
    log: Res<MessageLog>,
    chosen: Res<Subtitles>,
    orders: Option<Res<Orders>>,
    sim: Option<Res<Sim>>,
    fixed: Res<Time<Fixed>>,
    real: Res<Time<Real>>,
    mut words: Query<(&Words, &mut Text, &mut Visibility)>,
    mut portraits: Portraits,
) {
    let paused = orders.as_ref().is_some_and(|o| o.paused());
    let skipping = orders.is_some_and(|o| o.skipping());
    let letterboxed = !crate::curtains::interface_up(sim, fixed);
    // Hurrying a scene on under the letterbox stops the line playing,
    // and its subtitle goes with it.
    let hushed = skipping && letterboxed && panel.showing.as_ref().is_some_and(|s| s.played);
    if !shown(&log, *chosen) || hushed {
        panel.showing = None;
    }
    if let Some(showing) = &mut panel.showing
        && !paused
    {
        showing.left -= real.delta_secs();
        showing.elapsed += real.delta_secs();
        while showing.left <= 0.0 {
            showing.at += 1;
            match showing.parts.get(showing.at) {
                Some(part) => showing.left += part.seconds,
                None => break,
            }
        }
    }
    let ended = (panel.showing.as_ref())
        .filter(|s| s.at >= s.parts.len())
        .map(|s| beyond(&s.banner, s.elapsed));
    if ended.is_some() {
        panel.showing = None;
    }
    let part = panel.showing.as_ref().map(|s| s.parts[s.at].text.as_str());
    let showing = panel.showing.as_ref();
    let copy = match (ended, showing.and_then(|s| at(&s.banner, s.elapsed))) {
        _ if letterboxed => crate::banner::Copied::Held,
        (Some(left), _) => crate::banner::Copied::Ended { left },
        (None, Some((text, left))) => crate::banner::Copied::Part {
            text: text.to_string(),
            left,
        },
        (None, None) => crate::banner::Copied::None,
    };
    if *copied != copy {
        *copied = copy;
    }
    let portrait = showing.is_some_and(|s| s.portrait);
    let [plain, beside, sitter] = showing_of(part.is_some(), letterboxed, portrait);
    for (words, mut text, mut visibility) in &mut words {
        let says = part.unwrap_or_default();
        if text.0 != says {
            text.0 = says.to_string();
        }
        let shown = if words.beside { beside } else { plain };
        visibility.set_if_neq(crate::ui::visible(shown));
    }
    let panel = &mut *panel;
    if let Some(stage) = &mut panel.stage {
        if !portrait {
            stage.clear(&mut commands);
        }
        let picture = stage.picture().map(|(image, _)| image);
        for (mut node, mut visibility) in &mut portraits {
            if let Some(image) = &picture
                && node.image != *image
            {
                node.image = image.clone();
            }
            visibility.set_if_neq(crate::ui::visible(sitter && picture.is_some()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `words` fit a line of `width` characters.
    fn within(width: usize) -> impl Fn(&str) -> bool {
        move |words| words.chars().count() <= width
    }

    fn texts(parts: &[Part]) -> Vec<&str> {
        parts.iter().map(|p| p.text.as_str()).collect()
    }

    #[test]
    fn a_subtitle_is_split_into_parts_that_fill_the_box() {
        let text = "one two three four five six";
        // Two lines of nine characters: "one two" "three" then "four five" "six".
        let parts = parts(text, 2, within(9), 27.0);
        assert_eq!(texts(&parts), ["one two three", "four five six"]);
        assert_eq!(parts[0].seconds, 13.0);
        assert_eq!(parts[1].seconds, 14.0, "the rest of the length");
    }

    #[test]
    fn a_part_ends_after_the_last_full_stop_that_fits() {
        // "Go now. The" and "rest follows" would fill two lines; then
        // "The rest" and "follows here".
        let parts = parts("Go now. The rest follows here soon", 2, within(12), 10.0);
        assert_eq!(texts(&parts), ["Go now.", "The rest follows here", "soon"]);
    }

    #[test]
    fn a_short_subtitle_is_one_part_for_its_whole_length() {
        let parts = parts("Hold the line.", 3, within(40), 4.0);
        assert_eq!(texts(&parts), ["Hold the line."]);
        assert!((parts[0].seconds - 4.0).abs() < 1e-6);
    }

    #[test]
    fn the_banners_copy_shows_the_part_due_then_the_last() {
        let cut = parts("one two three four", 1, within(7), 4.0);
        assert_eq!(texts(&cut), ["one two", "three", "four"]);
        let first = cut[0].seconds;
        assert_eq!(at(&cut, 0.0), Some(("one two", first)));
        let (text, left) = at(&cut, first + 0.5).unwrap();
        assert_eq!(text, "three");
        assert!((left - (cut[1].seconds - 0.5)).abs() < 1e-5);
        assert_eq!(at(&cut, 99.0), Some(("four", 0.0)));
        assert_eq!(at(&[], 0.0), None);
        assert!((beyond(&cut, 3.5) - 0.5).abs() < 1e-5);
        assert_eq!(beyond(&cut, 99.0), 0.0);
    }

    #[test]
    fn a_portrait_shows_beside_the_text_in_place_of_the_text_across() {
        assert_eq!(showing_of(true, true, false), [true, false, false]);
        assert_eq!(showing_of(true, true, true), [false, true, true]);
        // Only under the letterbox, and only with something to say.
        assert_eq!(showing_of(true, false, true), [false; 3]);
        assert_eq!(showing_of(false, true, true), [false; 3]);
    }

    #[test]
    fn a_word_too_long_for_a_line_has_one_to_itself() {
        let parts = parts("a enormousword b", 1, within(4), 1.0);
        assert_eq!(texts(&parts), ["a", "enormousword", "b"]);
    }
}
