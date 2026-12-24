//! Where text in the layouts' fonts wraps: at its spaces alone, as the
//! original's does ([interface#wrap-only-at-spaces]), rather than wherever
//! Unicode lets a line break, such as after a hyphen.
//!
//! [interface#wrap-only-at-spaces]: ../../../../../docs/spec/interface.toml

use bevy::prelude::*;
use bevy::ui::UiSystems;
use bevy::ui::widget::measure_text_system;

use super::lettering::Lettered;
use crate::paused::LayoutFont;

/// Keeps the characters either side of it on one line, neither drawn nor
/// taking any room.
const JOINER: char = '\u{2060}';

/// Text in the layouts' fonts.
type InLayoutFonts = Or<(With<Lettered>, With<LayoutFont>)>;

/// Joins up what's between spaces while Bevy finds where lines can break,
/// which it takes no say in otherwise, and at no other time, so that
/// nothing else reads the joiners.
pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (
            join.before(measure_text_system),
            unjoin.after(measure_text_system),
        )
            .in_set(UiSystems::Content),
    );
}

/// `text` with joiners wherever a line could break but at a space, or
/// `None` where there's nowhere. `before` is the character it follows, and
/// is left as its last.
fn joined(text: &str, before: &mut Option<char>) -> Option<String> {
    // Unicode never breaks between two of these, accents among them. Past
    // them are the scripts written without spaces, where it does.
    let letter =
        |c: char| matches!(c, '\u{300}'..='\u{36f}') || c.is_alphanumeric() && c < '\u{e00}';
    let space = |c: char| matches!(c, ' ' | '\n');
    let mut out = String::new();
    let mut done = 0;
    for (i, c) in text.char_indices() {
        if let Some(b) = before.replace(c)
            && !(space(b) || space(c) || letter(b) && letter(c))
        {
            out.push_str(&text[done..i]);
            out.push(JOINER);
            done = i;
        }
    }
    (!out.is_empty()).then(|| out + &text[done..])
}

fn join(
    mut texts: Query<(&mut Text, Option<&Children>), InLayoutFonts>,
    mut spans: Query<&mut TextSpan>,
) {
    for (mut text, children) in &mut texts {
        let mut before = None;
        if let Some(joined) = joined(&text.0, &mut before) {
            text.bypass_change_detection().0 = joined;
        }
        for &child in children.into_iter().flatten() {
            if let Ok(mut span) = spans.get_mut(child)
                && let Some(joined) = joined(&span.0, &mut before)
            {
                span.bypass_change_detection().0 = joined;
            }
        }
    }
}

fn unjoin(
    mut texts: Query<(&mut Text, Option<&Children>), InLayoutFonts>,
    mut spans: Query<&mut TextSpan>,
) {
    let clear = |text: &mut String| {
        if text.contains(JOINER) {
            text.retain(|c| c != JOINER);
        }
    };
    for (mut text, children) in &mut texts {
        clear(&mut text.bypass_change_detection().0);
        for &child in children.into_iter().flatten() {
            if let Ok(mut span) = spans.get_mut(child) {
                clear(&mut span.bypass_change_detection().0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::text::{
        Font as Face, FontCx, FontSource, LayoutCx, LetterSpacing, LineHeight, RemSize,
        TextElement, TextMeasureInfo, TextPipeline, TextPlugin,
    };

    #[test]
    fn what_is_between_spaces_is_joined() {
        let said = |text: &str| joined(text, &mut None).map(|t| t.replace(JOINER, "|"));
        assert_eq!(
            said("by left-clicking it.").unwrap(),
            "by left|-|clicking it|."
        );
        assert_eq!(said("and/or\t(x)\n- y").unwrap(), "and|/|or|\t|(|x|)\n- y");
        assert_eq!(said("two words\nand more"), None);
        assert_eq!(said(""), None);
        // A span is joined to the one before it.
        let mut before = Some('-');
        assert_eq!(joined("click", &mut before).unwrap(), "\u{2060}click");
        assert_eq!(before, Some('k'));
    }

    #[test]
    fn joiners_are_there_only_while_text_is_measured() {
        #[derive(Resource, Default)]
        struct Seen(Vec<String>);
        let mut app = App::new();
        app.init_resource::<Seen>();
        let see = |texts: Query<&Text>, spans: Query<&TextSpan>, mut seen: ResMut<Seen>| {
            seen.0 = texts.iter().map(|t| t.0.clone()).collect();
            seen.0.extend(spans.iter().map(|s| s.0.clone()));
        };
        app.add_systems(Update, (join, see, unjoin).chain());
        let world = app.world_mut();
        let text = world.spawn((Text::new("left-"), LayoutFont(12.0))).id();
        let span = world.spawn((TextSpan::new("click"), ChildOf(text))).id();
        app.update();
        let seen = &app.world().resource::<Seen>().0;
        assert_eq!(*seen, ["left\u{2060}-", "\u{2060}click"]);
        assert_eq!(app.world().get::<Text>(text).unwrap().0, "left-");
        assert_eq!(app.world().get::<TextSpan>(span).unwrap().0, "click");
    }

    /// The narrowest and widest `text` can be laid out.
    fn widths(app: &mut App, font: &TextFont, text: &str) -> (f32, f32) {
        let element = TextElement::Text {
            text,
            font,
            color: Color::WHITE,
            line_height: LineHeight::Px(16.0),
            letter_spacing: LetterSpacing::default(),
        };
        let measured = |world: &mut World| -> TextMeasureInfo {
            world.resource_scope(|world, mut pipeline: Mut<TextPipeline>| {
                world.resource_scope(|world, mut fonts: Mut<FontCx>| {
                    world.resource_scope(|world, mut layouts: Mut<LayoutCx>| {
                        let root = Entity::PLACEHOLDER;
                        let measure = pipeline.create_text_measure(
                            root,
                            world.resource::<Assets<Face>>(),
                            [(root, 0, element)].into_iter(),
                            1.0,
                            &TextLayout::default(),
                            &mut default(),
                            &mut fonts,
                            &mut layouts,
                            Vec2::ONE,
                            RemSize(16.0),
                        );
                        measure.unwrap()
                    })
                })
            })
        };
        let info = measured(app.world_mut());
        (info.min.x, info.max.x)
    }

    #[test]
    fn joined_text_breaks_only_at_spaces_and_is_no_wider() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            ImagePlugin::default(),
            TextPlugin,
        ));
        let file = "../../data/common/Fonts/TrueType/LiberationSans-Bold.ttf";
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let face = Face::from_bytes(std::fs::read(file).unwrap());
        let face = app.world_mut().resource_mut::<Assets<Face>>().add(face);
        app.update();
        let font = TextFont {
            font: FontSource::Handle(face),
            font_size: FontSize::Px(16.0),
            ..default()
        };
        let word = widths(&mut app, &font, "left-clicking");
        assert!(word.0 < word.1, "Bevy breaks it after the hyphen");
        let whole = joined("left-clicking", &mut None).unwrap();
        assert_eq!(widths(&mut app, &font, &whole), (word.1, word.1));
        let line = joined("by left-clicking", &mut None).unwrap();
        assert_eq!(widths(&mut app, &font, &line).0, word.1);
    }
}
