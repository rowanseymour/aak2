//! The Save and Load dialogs: a list of the saves in a folder, a preview of
//! the one selected, a box for its name and the buttons that save, load or
//! delete. Built to the Saving and Loading rules of
//! `docs/spec/saved-games.toml`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Activate;
use tgmap::SaveHeader;

use crate::fields::{Entered, Field, Focused, field};
use crate::ui::{self, Font, Ink, SpawnButton, called, label, layer};
use crate::{Data, Orders, Screen, confirm};

pub(crate) mod game_menu;

/// The most characters the name box takes.
const LONGEST: usize = 64;

/// How soon a second click on a save counts as a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// The extension of a skirmish's or any single map's saves
/// ([saved-games#save-folders]).
///
/// [saved-games#save-folders]: ../../../docs/spec/saved-games.toml
pub(crate) const SINGLE_MAP_EXTENSION: &str = "RSG";

pub struct SavesPlugin;

impl Plugin for SavesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LastUsed>()
            .add_systems(OnExit(Screen::Campaign), |mut commands: Commands| {
                commands.remove_resource::<Dialog>()
            })
            .add_systems(OnExit(Screen::Match), |mut commands: Commands| {
                commands.remove_resource::<Dialog>();
                commands.remove_resource::<SavedAs>();
            })
            .add_systems(
                Update,
                // Each asks for the dialog, as one before it can close it;
                // and ahead of the game menu, whose Escape it takes first.
                (
                    escape,
                    hold_keyboard.run_if(resource_exists::<Dialog>),
                    follow_typing.run_if(resource_exists::<Dialog>),
                    show_selection.run_if(resource_exists_and_changed::<Dialog>),
                    grey_delete.run_if(resource_exists_and_changed::<Dialog>),
                )
                    .chain()
                    .before(crate::pause::Toggle),
            );
    }
}

/// A save the dialog lists.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Listed {
    /// What the list calls it: its file name without the extension, with
    /// the whole file name after it where another has the same.
    pub(crate) name: String,
    pub(crate) file: PathBuf,
    pub(crate) header: SaveHeader,
}

/// The saves in `folder` with `extension`, in any case, whose headers can
/// be read, in the order listed.
fn read_folder(folder: &Path, extension: &str) -> Vec<Listed> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let files = entries.filter_map(|e| Some(e.ok()?.path()));
    let read = files
        .filter(|f| f.is_file() && has_extension(f, extension))
        .filter_map(|f| Some((SaveHeader::read(&f).ok()?, f)));
    named(read.map(|(h, f)| (f, h)).collect())
}

/// Whether `path` has `extension`, in any case.
fn has_extension(path: &Path, extension: &str) -> bool {
    let ext = path.extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// `saves` named as the list shows them, alphabetically.
fn named(saves: Vec<(PathBuf, SaveHeader)>) -> Vec<Listed> {
    let stem = |f: &Path| f.file_stem().map(|s| s.to_string_lossy().into_owned());
    let mut counts = HashMap::<String, usize>::new();
    for (file, _) in &saves {
        *counts.entry(stem(file).unwrap_or_default()).or_default() += 1;
    }
    let mut listed: Vec<Listed> = (saves.into_iter())
        .map(|(file, header)| {
            let mut name = stem(&file).unwrap_or_default();
            if counts[&name] > 1 {
                let whole = file.file_name().unwrap_or_default().to_string_lossy();
                name = format!("{name} [{whole}]");
            }
            Listed { name, file, header }
        })
        .collect();
    listed.sort_by_cached_key(|s| (s.name.to_lowercase(), s.name.clone()));
    listed
}

/// The save selected as the Load dialog opens: the one last saved or
/// loaded in its folder, else the newest, else the first.
fn first_selected(saves: &[Listed], last: Option<&Path>) -> Option<usize> {
    let last = last.and_then(|l| saves.iter().position(|s| s.file == l));
    let dated = saves.iter().enumerate();
    let newest = dated
        .filter_map(|(i, s)| Some((s.header.saved?, i)))
        .max_by_key(|&(saved, _)| saved)
        .map(|(_, i)| i);
    last.or(newest).or((!saves.is_empty()).then_some(0))
}

/// What the dialogs say, from the string tables.
pub(crate) struct Words {
    pub(crate) load: String,
    save: String,
    delete: String,
    cancel: String,
    delete_confirm: String,
    pub(crate) missing: String,
    pub(crate) wrong_kind: String,
    pub(crate) not_loaded: String,
    other_campaign: String,
    not_deleted: String,
    folders: String,
    overwrite: String,
    pub(crate) saved_game: String,
    pub(crate) not_saved: String,
    pub(crate) saved: String,
    source: String,
    file: String,
    time: String,
    unknown: String,
    world_war: String,
}

impl Words {
    pub(crate) fn of(strings: &tgdata::Strings) -> Words {
        let said = ui::said(strings);
        Words {
            load: said("menu_file_dialog_button_load_text", "Load"),
            save: said("menu_file_dialog_button_save_text", "Save"),
            delete: said(
                "menu_file_dialog_FileButtonDelete_Client_View_text",
                "Delete",
            ),
            cancel: said(
                "menu_file_dialog_FileButtonCancel_Client_View_text",
                "Cancel",
            ),
            delete_confirm: said("delete_confirm|s", "Delete %s?"),
            missing: said("load_error_missing_map|s", "File missing: '%s'"),
            wrong_kind: said("load_error_incorrect_map|s", "Incorrect map type: '%s'"),
            not_loaded: said("load_error|ss", "Error loading '%s': %s"),
            other_campaign: said(
                "failed_to_load_campaign_map",
                "Attempted to load a saved game that was for a different campaign",
            ),
            not_deleted: said(
                "ui_file_dialog_file_delete_failed|s",
                "Failed to delete file '%s'",
            ),
            folders: said(
                "ui_file_dialog_file_folders_not_allowed",
                "Folders are not allowed, please enter a valid filename",
            ),
            overwrite: said("ui_file_dialog_file_overwrite|s", "Overwrite file '%s'?"),
            saved_game: said("game_saved|s", "Game Saved: '%s'"),
            not_saved: said("save_error|ss", "Error saving '%s': %s"),
            saved: said("staging_map_preview_append_save|s", "%s (Save)"),
            source: said("staging_map_preview_source_of_a_saved_game", "Source"),
            file: said("staging_map_preview_file_name", "File"),
            time: said("staging_map_preview_time", "Time"),
            unknown: said("staging_map_preview_unknown_original_map", "Unknown"),
            world_war: said("staging_map_preview_source_metagame", "World War II"),
        }
    }

    /// What's said of the save shown as `shown` being for another campaign
    /// than the one it's loaded into, or for none ([saved-games#load-refusals]).
    ///
    /// [saved-games#load-refusals]: ../../../docs/spec/saved-games.toml
    pub(crate) fn other_campaign(&self, shown: &str) -> String {
        crate::actions::fill(&self.not_loaded, &[shown, &self.other_campaign])
    }

    /// What's said of loading the save shown as `shown` outside the
    /// campaigns, if it's one only a campaign loads
    /// ([saved-games#load-refusals]).
    ///
    /// [saved-games#load-refusals]: ../../../docs/spec/saved-games.toml
    pub(crate) fn not_plain(&self, header: &SaveHeader, shown: &str) -> Option<String> {
        if header.world_war() {
            Some(self.wrong_kind.replacen("%s", shown, 1))
        } else if header.campaign.is_some() {
            Some(self.other_campaign(shown))
        } else {
            None
        }
    }
}

/// What the dialog's for.
#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    /// Loading a save, as `load` does with the dialog up.
    Load(fn(&mut World)),
    /// Saving the match, as `save` does with the file to write and how
    /// messages show it.
    Save(fn(&mut World, PathBuf, String)),
}

/// The saves the open dialog lists, and which is selected.
#[derive(Resource)]
pub(crate) struct Dialog {
    pub(crate) folder: PathBuf,
    pub(crate) kind: Kind,
    /// The folder as messages show it, from the user folder.
    pub(crate) shown: String,
    pub(crate) extension: String,
    pub(crate) saves: Vec<Listed>,
    pub(crate) selected: Option<usize>,
    purpose: Purpose,
    /// The screen it's up on.
    pub(crate) screen: Screen,
    /// What a click on a save put in the box, which the selection lasts
    /// while the box holds, as saving goes.
    filled: Option<String>,
    root: Entity,
    pub(crate) field: Entity,
}

impl Dialog {
    /// The save to load, with how messages show it; or, where none is
    /// selected, the refusal saying so, with the name typed as it stands
    /// ([saved-games#load-refusals]).
    ///
    /// [saved-games#load-refusals]: ../../../docs/spec/saved-games.toml
    pub(crate) fn to_load(&self, world: &World, words: &Words) -> Result<(Listed, String), String> {
        let Some(save) = self.selection() else {
            let typed = world
                .get::<Field>(self.field)
                .map_or("", |f| f.text.as_str());
            return Err(words.missing.replacen("%s", typed, 1));
        };
        let name = save.file.file_name().unwrap_or_default().to_string_lossy();
        let shown = format!("{}/{name}", self.shown);
        Ok((save.clone(), shown))
    }

    /// The save selected, if one is.
    pub(crate) fn selection(&self) -> Option<&Listed> {
        self.selected.and_then(|i| self.saves.get(i))
    }
}

/// Which saves a dialog lists, as the save last used is remembered for
/// each ([saved-games#load-dialog]).
///
/// [saved-games#load-dialog]: ../../../docs/spec/saved-games.toml
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    SingleMap,
    /// Any campaign's, whose folders share one.
    Campaign,
}

/// The save of each kind last saved or loaded, kept from run to run.
#[derive(Resource, Default)]
pub(crate) struct LastUsed(pub(crate) crate::saved::SavesKept);

impl LastUsed {
    fn get(&self, kind: Kind) -> Option<&Path> {
        match kind {
            Kind::SingleMap => self.0.single_map.as_deref(),
            Kind::Campaign => self.0.campaign.as_deref(),
        }
    }

    /// Remembers `file` as the save of `kind` last used.
    pub(crate) fn used(&mut self, kind: Kind, file: PathBuf) {
        let last = match kind {
            Kind::SingleMap => &mut self.0.single_map,
            Kind::Campaign => &mut self.0.campaign,
        };
        *last = Some(file);
    }
}

/// The save the match being played was last saved to, which stands in
/// for the one it was loaded from.
#[derive(Resource)]
pub(crate) struct SavedAs(pub(crate) PathBuf);

/// The Delete button, greyed while the save selected is the one being
/// played.
#[derive(Component)]
pub(crate) struct DeleteButton;

/// A save in the list, by its place.
#[derive(Component)]
pub(crate) struct Entry(pub(crate) usize);

/// Where the selected save's preview goes.
#[derive(Component)]
struct Preview;

/// A dialog to put up.
pub(crate) struct Opening {
    pub(crate) folder: PathBuf,
    pub(crate) kind: Kind,
    /// The folder as messages show it.
    pub(crate) shown: String,
    pub(crate) extension: String,
    pub(crate) purpose: Purpose,
    pub(crate) screen: Screen,
    /// What the Save dialog's box starts with: the map's title.
    pub(crate) title: String,
}

/// Puts the dialog up over `opening.screen`, listing the saves in its
/// folder.
pub(crate) fn open(world: &mut World, opening: Opening) {
    let Opening {
        folder,
        kind,
        shown,
        extension,
        purpose,
        screen,
        title,
    } = opening;
    let saves = read_folder(&folder, &extension);
    // The Save dialog starts with nothing selected and the map's title.
    let (selected, name) = match purpose {
        Purpose::Load(_) => {
            let last = world
                .resource::<LastUsed>()
                .get(kind)
                .map(Path::to_path_buf);
            let selected = first_selected(&saves, last.as_deref());
            (
                selected,
                selected.map_or(String::new(), |i| saves[i].name.clone()),
            )
        }
        Purpose::Save(_) => (None, title),
    };
    let words = Words::of(&world.resource::<Data>().0.strings());
    let commit = match purpose {
        Purpose::Load(_) => (words.load.clone(), "saves.load"),
        Purpose::Save(_) => (words.save.clone(), "saves.save"),
    };
    let drawn = Drawn {
        saves: &saves,
        selected,
        field: Field {
            // What it starts with is selected, to type over
            // ([file-dialogs#name-box]).
            selected: !name.is_empty(),
            ..Field::new(name, LONGEST)
        },
        commit,
        screen,
    };
    let elsewhere = world.get_resource::<DrawnElsewhere>().copied();
    let (root, field) = match elsewhere.and_then(|draw| (draw.0)(world, &drawn)) {
        Some(drawn) => drawn,
        None => ours(&mut world.commands(), &drawn, &words),
    };
    let mut commands = world.commands();
    commands.entity(field).observe(entered);
    commands.insert_resource(Focused(Some(field)));
    commands.insert_resource(Dialog {
        folder,
        kind,
        shown,
        extension,
        saves,
        selected,
        purpose,
        screen,
        filled: None,
        root,
        field,
    });
    world.flush();
}

/// What either look draws the dialog from.
pub(crate) struct Drawn<'a> {
    pub(crate) saves: &'a [Listed],
    pub(crate) selected: Option<usize>,
    /// The name box, as it starts.
    pub(crate) field: Field,
    /// The words of the button that loads or saves, and its id.
    pub(crate) commit: (String, &'static str),
    /// The screen it's up on.
    pub(crate) screen: Screen,
}

/// Draws the dialog in another interface's look, giving its root and its
/// name box, or `None` to leave it to ours. That interface puts it here
/// while it's up.
#[derive(Resource, Clone, Copy)]
pub(crate) struct DrawnElsewhere(pub(crate) fn(&mut World, &Drawn) -> Option<(Entity, Entity)>);

/// Draws the dialog in our look, giving its root and its name box.
fn ours(commands: &mut Commands, drawn: &Drawn, words: &Words) -> (Entity, Entity) {
    let root = commands
        .spawn((DespawnOnExit(drawn.screen), ui::scrim(layer::FILE_DIALOG)))
        .id();
    let dialog = commands
        .spawn((
            ChildOf(root),
            ui::panel(
                ui::Surface::Panel,
                Node {
                    width: px(760),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(px(24)),
                    row_gap: px(16),
                    border: UiRect::all(px(1)),
                    ..default()
                },
            ),
            ui::Edge::Card,
        ))
        .id();
    let row = commands
        .spawn((
            ChildOf(dialog),
            Node {
                height: px(320),
                column_gap: px(16),
                ..default()
            },
        ))
        .id();
    let list = commands
        .spawn((
            ChildOf(row),
            ui::well(Node {
                width: px(320),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(px(4)),
                row_gap: px(2),
                overflow: Overflow::scroll_y(),
                ..default()
            }),
            ScrollPosition::default(),
        ))
        .id();
    for (i, save) in drawn.saves.iter().enumerate() {
        let node = Node {
            padding: UiRect::axes(px(8), px(4)),
            flex_shrink: 0.0,
            ..default()
        };
        commands
            .spawn((
                ui::list_item(node),
                Entry(i),
                entry_id(save),
                ChildOf(list),
                children![ui::text(save.name.clone(), Font::Body)],
            ))
            .insert(ui::Chosen(drawn.selected == Some(i)))
            .observe(click_entry);
    }
    commands.spawn((
        ChildOf(row),
        Preview,
        Node {
            flex_grow: 1.0,
            flex_direction: FlexDirection::Column,
            row_gap: px(8),
            ..default()
        },
    ));
    let field = commands
        .spawn((
            ChildOf(dialog),
            field(drawn.field.clone(), percent(100)),
            called("saves.name"),
        ))
        .id();
    let buttons = commands
        .spawn((
            ChildOf(dialog),
            Node {
                column_gap: px(16),
                justify_content: JustifyContent::End,
                ..default()
            },
        ))
        .id();
    let (commit_words, commit_id) = drawn.commit.clone();
    commands.spawn_button(
        buttons,
        commit_words,
        Font::Large,
        commit_id,
        pressed_commit,
    );
    let delete = words.delete.clone();
    (commands.spawn_button(buttons, delete, Font::Large, "saves.delete", ask_delete))
        .insert(DeleteButton);
    let cancel = words.cancel.clone();
    commands.spawn_button(buttons, cancel, Font::Large, "saves.cancel", pressed_cancel);
    (root, field)
}

/// What a save in the list is called, as its button's id.
pub(crate) fn entry_id(save: &Listed) -> impl Bundle {
    called(format!("saves.entry.{}", ui::slug(&save.name)))
}

/// Loads or saves, as Load or Save is pressed.
pub(crate) fn pressed_commit(_: On<Activate>, mut commands: Commands) {
    commands.queue(commit);
}

/// Takes the dialog down, as Cancel is pressed.
pub(crate) fn pressed_cancel(_: On<Activate>, mut commands: Commands) {
    commands.queue(close);
}

/// Loads or saves as Enter is pressed in the name box, unless a question
/// over the dialog takes it.
fn entered(_: On<Entered>, mut commands: Commands, asked: Query<(), With<confirm::Question>>) {
    if asked.is_empty() {
        commands.queue(commit);
    }
}

/// Selects the save clicked and puts it in the name box: its name to
/// load, or its title to save over it. A second click on it soon after
/// loads it or saves over it.
pub(crate) fn click_entry(
    activate: On<Activate>,
    mut commands: Commands,
    entries: Query<&Entry>,
    mut dialog: ResMut<Dialog>,
    mut fields: Query<&mut Field>,
    time: Res<Time<Real>>,
    mut last: Local<Option<(usize, Duration)>>,
) {
    let Ok(Entry(i)) = entries.get(activate.entity) else {
        return;
    };
    let Some(save) = dialog.saves.get(*i) else {
        return;
    };
    let now = time.elapsed();
    let again = last.is_some_and(|(at, when)| at == *i && now - when <= DOUBLE_CLICK);
    *last = Some((*i, now));
    let text = match dialog.purpose {
        Purpose::Load(_) => save.name.clone(),
        Purpose::Save(_) => save.header.title.clone(),
    };
    // Selected, to type over, as on opening.
    if let Ok(mut field) = fields.get_mut(dialog.field) {
        field.text.clone_from(&text);
        field.selected = true;
    }
    dialog.selected = Some(*i);
    if let Purpose::Save(_) = dialog.purpose {
        dialog.filled = Some(text);
    }
    if again {
        commands.queue(commit);
    }
}

/// Follows what's typed: in the Load dialog, selects the save whose name
/// is typed exactly, or none; in the Save dialog, typing clears the
/// selection.
fn follow_typing(fields: Query<&Field, Changed<Field>>, mut dialog: ResMut<Dialog>) {
    let Ok(field) = fields.get(dialog.field) else {
        return;
    };
    let selected = match dialog.purpose {
        Purpose::Load(_) => dialog.saves.iter().position(|s| s.name == field.text),
        Purpose::Save(_) if dialog.filled.as_ref() == Some(&field.text) => dialog.selected,
        Purpose::Save(_) => None,
    };
    // Left unchanged where it's so already, so the preview isn't drawn again.
    if dialog.selected != selected {
        dialog.selected = selected;
    }
}

/// Lights the save selected and shows its preview.
fn show_selection(
    mut commands: Commands,
    dialog: Res<Dialog>,
    mut entries: Query<(&Entry, &mut ui::Chosen)>,
    previews: Query<Entity, With<Preview>>,
    data: Res<Data>,
    gem: Res<ui::Gem>,
    mut sources: Local<Sources>,
) {
    for (Entry(i), mut chosen) in &mut entries {
        chosen.set_if_neq(ui::Chosen(dialog.selected == Some(*i)));
    }
    let Ok(shown) = previews.single() else {
        return;
    };
    commands.entity(shown).despawn_related::<Children>();
    let Some(save) = dialog.selection() else {
        return;
    };
    let shown_save = preview(save, &data.0, &mut sources);
    commands.spawn((
        ChildOf(shown),
        label(shown_save.title, Font::Heading, Ink::Body),
    ));
    for (what, value) in shown_save.lines {
        commands.spawn((
            ChildOf(shown),
            Node {
                column_gap: px(12),
                ..default()
            },
            children![
                (
                    Node {
                        width: px(64),
                        ..default()
                    },
                    children![label(what, Font::Body, Ink::Muted)],
                ),
                label(value, Font::Body, Ink::Body),
            ],
        ));
    }
    if shown_save.players.is_empty() {
        return;
    }
    commands.spawn((ChildOf(shown), label("", Font::Body, Ink::Body)));
    for player in shown_save.players {
        let mark = Node {
            width: px(ui::GEM / 2.0),
            height: px(ui::GEM),
            ..default()
        };
        commands.spawn((
            ChildOf(shown),
            Node {
                column_gap: px(6),
                align_items: AlignItems::Center,
                ..default()
            },
            children![
                ui::side_mark(&gem, player.rgb, mark),
                label(player.name, Font::Body, Ink::Body),
            ],
        ));
    }
}

/// Where the maps saves came from are kept, by the map, as their titles.
pub(crate) type Sources = HashMap<String, Option<String>>;

/// What a save's preview shows ([saved-games#save-preview]).
///
/// [saved-games#save-preview]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    pub(crate) title: String,
    /// Each line's label and value, the world rules last.
    pub(crate) lines: Vec<(String, String)>,
    /// After a blank line, a line for each side.
    pub(crate) players: Vec<PlayerLine>,
}

/// A side's line in a save's preview ([saved-games#save-preview-players]).
///
/// [saved-games#save-preview-players]: ../../../docs/spec/saved-games.toml
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlayerLine {
    /// The colour its gem is drawn in.
    pub(crate) rgb: [f32; 3],
    /// Whether a space comes between the gem and the name, as it does
    /// where the side's colour is named rather than written as markup.
    pub(crate) spaced: bool,
    pub(crate) name: String,
}

/// The preview of `save`, what it came from looked up in `game` and kept
/// in `sources`.
pub(crate) fn preview(save: &Listed, game: &tgdata::GameData, sources: &mut Sources) -> Shown {
    let words = Words::of(&game.strings());
    let source = sources.entry(save.header.map.clone()).or_insert_with(|| {
        let found = game.find_map(&save.header.map)?;
        tgmap::Brief::load(game, &found).ok().map(|b| b.name)
    });
    let source = match save.header.world_war() {
        true => words.world_war.clone(),
        false => source.clone().unwrap_or(words.unknown.clone()),
    };
    let mut shown = previewed(save, source, &words);
    if save.header.campaign.is_none() {
        shown
            .lines
            .extend(game.saved_rules_shown(&save.header.rules));
        let colours = game.kingdom_colors();
        let default = game.default_colour();
        shown.players = (save.header.sides.iter())
            .map(|side| {
                let marked = side
                    .markup
                    .as_deref()
                    .and_then(crate::messages::colour_markup);
                let rgb = marked.map(|(rgb, _)| rgb).unwrap_or_else(|| {
                    let named = colours.get(&tgdata::Id::from(side.color.as_str()));
                    named.copied().unwrap_or(default)
                });
                PlayerLine {
                    rgb,
                    spaced: marked.is_none(),
                    name: game.shown(&side.name),
                }
            })
            .collect();
    }
    shown
}

/// A save's preview but its world rules and players, given what it came
/// from.
fn previewed(save: &Listed, source: String, words: &Words) -> Shown {
    let title = match save.header.campaign {
        Some(_) => save.header.title.clone(),
        None => words.saved.replacen("%s", &save.header.title, 1),
    };
    let file = save.file.file_name().unwrap_or_default();
    let time = save.header.saved.map(shown_time).unwrap_or_default();
    let lines = vec![
        (words.source.clone(), source),
        (words.file.clone(), file.to_string_lossy().into_owned()),
        (words.time.clone(), time),
    ];
    Shown {
        title,
        lines,
        players: Vec::new(),
    }
}

/// `time` in the system's time zone.
fn shown_time(time: SystemTime) -> String {
    let Ok(at) = jiff::Timestamp::try_from(time) else {
        return String::new();
    };
    let zoned = at.to_zoned_datetime(jiff::tz::TimeZone::system());
    zoned.strftime("%Y-%m-%d %H:%M").to_string()
}

/// Keeps the keyboard from the name box while a question is asked over
/// the dialog.
fn hold_keyboard(
    dialog: Res<Dialog>,
    questions: Query<(), With<confirm::Question>>,
    mut focused: ResMut<Focused>,
) {
    let wanted = questions.is_empty().then_some(dialog.field);
    if focused.0 != wanted {
        focused.0 = wanted;
    }
}

/// Closes the dialog on Escape, unless a question over it takes it.
fn escape(
    mut commands: Commands,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    questions: Query<(), With<confirm::Question>>,
    dialog: Option<Res<Dialog>>,
) {
    if dialog.is_some() && questions.is_empty() && keys.just_pressed(KeyCode::Escape) {
        keys.clear_just_pressed(KeyCode::Escape);
        commands.queue(close);
    }
}

/// Takes the dialog down.
pub(crate) fn close(world: &mut World) {
    let Some(dialog) = world.remove_resource::<Dialog>() else {
        return;
    };
    if let Ok(root) = world.get_entity_mut(dialog.root) {
        root.despawn();
    }
    world.resource_mut::<Focused>().0 = None;
}

/// Puts `message` up over the dialog, answered Ok.
pub(crate) fn tell(world: &mut World, message: String) {
    let screen = world
        .get_resource::<Dialog>()
        .map_or(Screen::Match, |d| d.screen);
    let ok = world.resource::<confirm::Words>().ok.clone();
    let mut commands = world.commands();
    let asked = confirm::ask(&mut commands, screen, message);
    confirm::offer(
        &mut commands,
        asked,
        ok,
        "saves.refused.ok",
        confirm::nothing,
    );
    world.flush();
}

/// The save of the game being played, where the dialog is up over one:
/// the file it was last saved to, else the one it was loaded from.
fn being_played(
    dialog: &Dialog,
    saved_as: Option<&SavedAs>,
    orders: Option<&Orders>,
) -> Option<PathBuf> {
    if dialog.screen != Screen::Match {
        return None;
    }
    match saved_as {
        Some(saved_as) => Some(saved_as.0.clone()),
        None => orders.and_then(|o| o.setup().saved.clone()),
    }
}

/// Whether `save` can be deleted: anything but the save of the game being
/// played ([saved-games#load-dialog]).
///
/// [saved-games#load-dialog]: ../../../docs/spec/saved-games.toml
fn deletable(save: &Listed, played: Option<&Path>) -> bool {
    let Some(played) = played else {
        return true;
    };
    if save.file == played {
        return false;
    }
    match (
        std::fs::canonicalize(&save.file),
        std::fs::canonicalize(played),
    ) {
        (Ok(save), Ok(played)) => save != played,
        _ => true,
    }
}

/// Greys Delete while the save selected is the one being played; with
/// nothing selected it stays usable ([file-dialogs#buttons]).
///
/// [file-dialogs#buttons]: ../../../docs/spec/file-dialogs.toml
fn grey_delete(
    mut commands: Commands,
    dialog: Res<Dialog>,
    saved_as: Option<Res<SavedAs>>,
    orders: Option<Res<Orders>>,
    buttons: Query<(Entity, Has<InteractionDisabled>), With<DeleteButton>>,
) {
    let played = being_played(&dialog, saved_as.as_deref(), orders.as_deref());
    let held = (dialog.selection()).is_some_and(|s| !deletable(s, played.as_deref()));
    for (button, greyed) in &buttons {
        match (held, greyed) {
            (true, false) => _ = commands.entity(button).insert(InteractionDisabled),
            (false, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
            _ => {}
        }
    }
}

/// Asks whether to delete the save selected, unless it's the one being
/// played.
pub(crate) fn ask_delete(
    _: On<Activate>,
    mut commands: Commands,
    dialog: Res<Dialog>,
    data: Res<Data>,
    confirm_words: Res<confirm::Words>,
    (saved_as, orders): (Option<Res<SavedAs>>, Option<Res<Orders>>),
) {
    let Some(save) = dialog.selection() else {
        return;
    };
    let played = being_played(&dialog, saved_as.as_deref(), orders.as_deref());
    if !deletable(save, played.as_deref()) {
        return;
    }
    let words = Words::of(&data.0.strings());
    let question = words.delete_confirm.replacen("%s", &save.name, 1);
    let file = save.file.clone();
    let yes = move |_: On<Activate>, mut commands: Commands| {
        let file = file.clone();
        commands.queue(move |world: &mut World| delete(world, &file));
    };
    confirm::confirm(&mut commands, &confirm_words, dialog.screen, question, yes);
}

/// Deletes the save in `file`, and lists the saves again.
fn delete(world: &mut World, file: &Path) {
    if let Err(e) = std::fs::remove_file(file) {
        warn!("{}: {e}", file.display());
        let words = Words::of(&world.resource::<Data>().0.strings());
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        tell(world, words.not_deleted.replacen("%s", &name, 1));
        return;
    }
    reopen(world);
}

/// Puts the dialog up again as it was opened, listing the saves afresh.
pub(crate) fn reopen(world: &mut World) {
    let Some(dialog) = world.get_resource::<Dialog>() else {
        return;
    };
    let typed = (world.get::<Field>(dialog.field)).map_or(String::new(), |f| f.text.clone());
    let opening = Opening {
        folder: dialog.folder.clone(),
        kind: dialog.kind,
        shown: dialog.shown.clone(),
        extension: dialog.extension.clone(),
        purpose: dialog.purpose,
        screen: dialog.screen,
        title: typed,
    };
    close(world);
    open(world, opening);
}

/// Saves or loads, as the dialog's for.
pub(crate) fn commit(world: &mut World) {
    let Some(dialog) = world.get_resource::<Dialog>() else {
        return;
    };
    match dialog.purpose {
        Purpose::Load(load) => load(world),
        Purpose::Save(save) => ask_save(world, save),
    }
}

/// Where a name typed to save as is to be written, or why it can't be.
#[derive(Debug, PartialEq)]
enum Named {
    /// Nothing's typed, and nothing happens.
    Nothing,
    /// It names a folder.
    Folder,
    /// The file name to write.
    File(String),
}

/// What the name `typed` saves as in `folder` with `extension`
/// ([saved-games#save-commit]): trimmed, with each character a file
/// name mustn't have made `_`, and the extension added unless it's there.
///
/// [saved-games#save-commit]: ../../../docs/spec/saved-games.toml
fn save_name(typed: &str, folder: &Path, extension: &str) -> Named {
    let allowed = |c: char| c.is_alphanumeric() || c == ' ' || "!#$%&'()+,-.;=@^_`~".contains(c);
    let cleaned: String = (typed.trim().chars())
        .map(|c| if allowed(c) { c } else { '_' })
        .collect();
    if cleaned.is_empty() {
        return Named::Nothing;
    }
    if cleaned == ".." || cleaned == "." || folder.join(&cleaned).is_dir() {
        return Named::Folder;
    }
    let dotted = format!(".{extension}");
    let ends = (cleaned.len().checked_sub(dotted.len()))
        .and_then(|at| cleaned.get(at..))
        .is_some_and(|end| end.eq_ignore_ascii_case(&dotted));
    match ends {
        true => Named::File(cleaned),
        false => Named::File(format!("{cleaned}{dotted}")),
    }
}

/// Saves as the box or the selection names, asking first where that
/// overwrites a save.
fn ask_save(world: &mut World, save: fn(&mut World, PathBuf, String)) {
    let Some(dialog) = world.get_resource::<Dialog>() else {
        return;
    };
    let typed = (world.get::<Field>(dialog.field)).map_or(String::new(), |f| f.text.clone());
    let words = Words::of(&world.resource::<Data>().0.strings());
    // A save selected is the one overwritten, whatever the box says.
    let name = match dialog.selection() {
        Some(listed) => {
            let name = listed.file.file_name().unwrap_or_default();
            Named::File(name.to_string_lossy().into_owned())
        }
        None => save_name(&typed, &dialog.folder, &dialog.extension),
    };
    let name = match name {
        Named::Nothing => return,
        Named::Folder => return tell(world, words.folders),
        Named::File(name) => name,
    };
    let file = dialog.folder.join(&name);
    let shown = format!("{}/{name}", dialog.shown);
    if dialog.selection().is_none() && !file.exists() {
        return finish_save(world, save, file, shown);
    }
    let question = words.overwrite.replacen("%s", &name, 1);
    let confirm_words = world.resource::<confirm::Words>().clone();
    let screen = dialog.screen;
    let yes = move |_: On<Activate>, mut commands: Commands| {
        let (file, shown) = (file.clone(), shown.clone());
        commands.queue(move |world: &mut World| finish_save(world, save, file, shown));
    };
    let mut commands = world.commands();
    confirm::confirm(&mut commands, &confirm_words, screen, question, yes);
    world.flush();
}

/// Takes the dialog down and saves to `file`, shown as `shown`.
fn finish_save(
    world: &mut World,
    save: fn(&mut World, PathBuf, String),
    file: PathBuf,
    shown: String,
) {
    let kind = world.get_resource::<Dialog>().map(|d| d.kind);
    close(world);
    if let Some(kind) = kind {
        world.resource_mut::<LastUsed>().used(kind, file.clone());
    }
    save(world, file, shown);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(campaign: Option<&str>, mission: Option<usize>, kind: u32) -> SaveHeader {
        SaveHeader {
            title: "Battle of El Alamein".into(),
            map: "Maps/Campaign/allies01_el_alamein.RMP".into(),
            kind,
            campaign: campaign.map(str::to_string),
            mission,
            saved: None,
            rules: Vec::new(),
            sides: Vec::new(),
        }
    }

    fn saved_at(seconds: u64) -> SaveHeader {
        SaveHeader {
            saved: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
            ..header(Some("allies"), Some(1), 6)
        }
    }

    #[test]
    fn saves_are_listed_by_name_alphabetically_and_alike_names_tell_their_files() {
        let saves = ["b.RCG", "a.rcg", "a.RCG", "c.RCG"]
            .map(|f| (PathBuf::from("saves").join(f), saved_at(0)));
        let names: Vec<_> = named(saves.into()).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["a [a.RCG]", "a [a.rcg]", "b", "c"]);
    }

    #[test]
    fn the_last_used_is_selected_else_the_newest_else_the_first() {
        let saves = named(vec![
            (PathBuf::from("a.RCG"), saved_at(10)),
            (PathBuf::from("b.RCG"), saved_at(30)),
            (PathBuf::from("c.RCG"), saved_at(20)),
        ]);
        assert_eq!(first_selected(&saves, Some(Path::new("c.RCG"))), Some(2));
        assert_eq!(first_selected(&saves, Some(Path::new("gone.RCG"))), Some(1));
        assert_eq!(first_selected(&saves, None), Some(1));
        let undated = named(vec![
            (PathBuf::from("b.RCG"), header(None, None, 6)),
            (PathBuf::from("a.RCG"), header(None, None, 6)),
        ]);
        assert_eq!(first_selected(&undated, None), Some(0));
        assert_eq!(first_selected(&[], None), None);
    }

    #[test]
    fn a_name_typed_that_matches_no_save_is_missing_as_typed() {
        let mut world = World::new();
        let field = world.spawn(Field::new("nosuchsave", LONGEST)).id();
        let saves = named(vec![(PathBuf::from("saves/mine.RSG"), saved_at(0))]);
        let mut dialog = Dialog {
            folder: PathBuf::from("saves"),
            kind: Kind::SingleMap,
            shown: "Save".into(),
            extension: "RSG".into(),
            saves,
            selected: None,
            purpose: Purpose::Load(|_| {}),
            screen: Screen::Match,
            filled: None,
            root: Entity::PLACEHOLDER,
            field,
        };
        let words = Words::of(&tgdata::Strings::default());
        let said = dialog
            .to_load(&world, &words)
            .map(|(s, shown)| (s.name, shown));
        assert_eq!(said, Err("File missing: 'nosuchsave'".into()));
        dialog.selected = Some(0);
        let chosen = dialog
            .to_load(&world, &words)
            .map(|(s, shown)| (s.name, shown));
        assert_eq!(chosen, Ok(("mine".into(), "Save/mine.RSG".into())));
    }

    #[test]
    fn the_save_last_used_is_remembered_for_each_kind() {
        let mut last = LastUsed::default();
        last.used(Kind::Campaign, PathBuf::from("CampaignSave/allies/a.RCG"));
        last.used(Kind::SingleMap, PathBuf::from("Save/b.RSG"));
        // Every campaign's folder shares one.
        last.used(Kind::Campaign, PathBuf::from("CampaignSave/axis/c.RCG"));
        assert_eq!(last.get(Kind::SingleMap), Some(Path::new("Save/b.RSG")));
        assert_eq!(
            last.get(Kind::Campaign),
            Some(Path::new("CampaignSave/axis/c.RCG"))
        );
    }

    #[test]
    fn a_campaign_saves_preview_is_its_title_source_file_and_time() {
        let words = Words::of(&tgdata::Strings::default());
        let save = Listed {
            name: "mine".into(),
            file: PathBuf::from("saves/mine.RCG"),
            header: saved_at(0),
        };
        let Shown { title, lines, .. } = previewed(&save, "El Alamein".into(), &words);
        assert_eq!(title, "Battle of El Alamein");
        let labels: Vec<_> = lines.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["Source", "File", "Time"]);
        assert_eq!(lines[1].1, "mine.RCG");
        assert!(!lines[2].1.is_empty());
        let skirmish = Listed {
            header: header(None, None, 2),
            ..save
        };
        assert_eq!(
            previewed(&skirmish, String::new(), &words).title,
            "Battle of El Alamein (Save)"
        );
    }

    #[test]
    fn the_save_being_played_alone_cant_be_deleted() {
        let folder = std::env::temp_dir().join(format!("deletable-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let listed = |name: &str| Listed {
            name: name.into(),
            file: folder.join(format!("{name}.RSG")),
            header: header(None, None, 0),
        };
        let (played, other) = (listed("played"), listed("other"));
        std::fs::write(&played.file, b"").unwrap();
        std::fs::write(&other.file, b"").unwrap();
        let same = folder.join(".").join("played.RSG");
        assert!(deletable(&played, None));
        assert!(!deletable(&played, Some(&played.file)));
        assert!(
            !deletable(&played, Some(&same)),
            "the same file by another path"
        );
        assert!(deletable(&other, Some(&played.file)));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_name_to_save_as_is_trimmed_cleaned_and_given_the_extension() {
        let folder = std::env::temp_dir().join("saves-names-test");
        std::fs::create_dir_all(folder.join("kept")).unwrap();
        let name = |typed| save_name(typed, &folder, "RSG");
        assert_eq!(name("   "), Named::Nothing);
        assert_eq!(name(""), Named::Nothing);
        assert_eq!(name(".."), Named::Folder);
        assert_eq!(name("kept"), Named::Folder);
        assert_eq!(
            name("  Fall of Berlin "),
            Named::File("Fall of Berlin.RSG".into())
        );
        assert_eq!(name("a/b:c*d?"), Named::File("a_b_c_d_.RSG".into()));
        assert_eq!(
            name("(2v2) #1 ~ok~.rsg"),
            Named::File("(2v2) #1 ~ok~.rsg".into())
        );
        assert_eq!(name("x.RSG.bak"), Named::File("x.RSG.bak.RSG".into()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
