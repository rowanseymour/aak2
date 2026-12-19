//! The game menu's Save and Load, which save the match into the user
//! folder and carry on one saved there, by the Saving and Loading rules of
//! `docs/spec/saved-games.toml`.

use std::path::PathBuf;
use std::time::SystemTime;

use bevy::prelude::*;
use bevy::ui_widgets::Activate;

use super::{Opening, Purpose, SINGLE_MAP_EXTENSION, Words};
use crate::campaigns::{Campaigns, Playing, Progress};
use crate::messages::MessageLog;
use crate::pause::{self, Role};
use crate::{Data, Loaded, Orders, Raising, Screen, Sim, lobby};

/// The user folder: where the options are kept, which saves go beside.
#[derive(Resource, Default)]
pub(crate) struct UserFolder(pub(crate) Option<PathBuf>);

/// Where the match's saves go, how messages show that folder and their
/// extension: the campaign's own in a campaign mission, else the single
/// maps' folder.
fn folder(world: &World) -> Option<(PathBuf, String, String)> {
    if let Some(playing) = world.get_resource::<Playing>() {
        let campaigns = world.get_resource::<Campaigns>()?;
        let (c, kept) = (
            campaigns.list.get(playing.campaign)?,
            campaigns.folder.as_ref()?,
        );
        let folder = world.get_resource::<Progress>()?.saves(c.id.as_str())?;
        return Some((
            folder,
            format!("{}/{}", kept.folder, c.id),
            kept.extension.clone(),
        ));
    }
    let user = world.get_resource::<UserFolder>()?.0.clone()?;
    let shown = world.get_resource::<Data>()?.0.saved_games_folder()?;
    Some((user.join(&shown), shown, SINGLE_MAP_EXTENSION.to_string()))
}

/// Whether the game menu's Save can be used: by the match's host, where
/// there's somewhere to save to.
pub(crate) fn can_save(world: &World) -> bool {
    let film = world
        .get_resource::<Sim>()
        .is_some_and(|s| s.0.triggers.cutscene);
    world.resource::<Orders>().hosts() && !film && folder(world).is_some()
}

/// Whether the game menu's Load can be used: in a match of the game's
/// own, where there's somewhere to load from.
pub(crate) fn can_load(world: &World) -> bool {
    !world.resource::<Orders>().multiplayer() && folder(world).is_some()
}

/// Adds Load and Save to the game menu on `overlay`, greyed where they
/// can't be used.
pub(crate) fn add_entries(world: &mut World, overlay: Entity) {
    let strings = (world.get_resource::<Data>()).map_or_else(Default::default, |d| d.0.strings());
    let said = crate::ui::said(&strings);
    let load = said("game_menu_ButtonLoad_Client_View_text", "Load");
    let save = said("game_menu_ButtonSave_Client_View_text", "Save");
    let (loadable, savable) = (can_load(world), can_save(world));
    let mut commands = world.commands();
    match loadable {
        true => pause::offer(&mut commands, overlay, Role::Load, load, open_load),
        false => pause::grey(&mut commands, overlay, Role::Load, load),
    }
    match savable {
        true => pause::offer(&mut commands, overlay, Role::Save, save, open_save),
        false => pause::grey(&mut commands, overlay, Role::Save, save),
    }
    world.flush();
}

/// Opens the Save dialog over the game menu.
pub(crate) fn open_save(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| open(world, Purpose::Save(save)));
}

/// Opens the Load dialog over the game menu.
pub(crate) fn open_load(_: On<Activate>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        // A campaign's saves load as from the campaign screen, into the
        // campaign being played.
        let load = match world.get_resource::<Playing>().map(|p| p.campaign) {
            Some(campaign) => {
                world.resource_mut::<crate::campaigns::Picked>().campaign = campaign;
                crate::campaigns::load_save
            }
            None => load,
        };
        open(world, Purpose::Load(load));
    });
}

fn open(world: &mut World, purpose: Purpose) {
    let Some((folder, shown, extension)) = folder(world) else {
        return;
    };
    let title = (world.get_resource::<crate::leaving::Mission>())
        .map(|m| m.title.clone())
        .unwrap_or_default();
    let kind = match world.contains_resource::<Playing>() {
        true => super::Kind::Campaign,
        false => super::Kind::SingleMap,
    };
    let opening = Opening {
        folder,
        kind,
        shown,
        extension,
        purpose,
        screen: Screen::Match,
        title,
    };
    super::open(world, opening);
}

/// Saves the match as `file`, saying so, or why not, in the message log as
/// `shown`.
fn save(world: &mut World, file: PathBuf, shown: String) {
    let words = Words::of(&world.resource::<Data>().0.strings());
    let title = file.file_stem().unwrap_or_default().to_string_lossy();
    let written = saved(world, &title).and_then(|bytes| crate::saved::write_whole(&file, bytes));
    let (kind, said) = match written {
        Ok(()) => {
            world.insert_resource(super::SavedAs(file.clone()));
            ("GENERIC_EVENT", words.saved_game.replacen("%s", &shown, 1))
        }
        Err(e) => {
            error!("saving {}: {e}", file.display());
            (
                "GENERIC_ERROR",
                crate::actions::fill(&words.not_saved, &[&shown, &e]),
            )
        }
    };
    let now = world.resource::<Time>().elapsed_secs();
    if let Some(mut log) = world.get_resource_mut::<MessageLog>() {
        log.post(kind, said, None, now);
    }
}

/// Saves the match as `file`, titled by its name, for the driver.
pub(crate) fn save_as(world: &World, file: &std::path::Path) -> Result<(), String> {
    let title = file.file_stem().unwrap_or_default().to_string_lossy();
    saved(world, &title).and_then(|bytes| crate::saved::write_whole(file, bytes))
}

/// The match as a saved game titled `title`.
fn saved(world: &World, title: &str) -> Result<Vec<u8>, String> {
    let missing = || "the match isn't loaded".to_string();
    let loaded = world.get_resource::<Loaded>().ok_or_else(missing)?;
    let sim = world.get_resource::<Sim>().ok_or_else(missing)?;
    let raising = world.get_resource::<Raising>().ok_or_else(missing)?;
    let computers = world.get_resource::<lobby::Computers>();
    let campaign = world.get_resource::<Playing>().and_then(|p| {
        let campaigns = world.resource::<Campaigns>();
        let c = campaigns.list.get(p.campaign)?;
        Some((c.id.to_string(), p.mission as i32))
    });
    let saving = tghost::save::Saving {
        game: &loaded.game,
        setup: world.resource::<Orders>().setup(),
        map: &loaded.map,
        raising: &raising.0,
        world: &sim.0,
        computers: &computers.map(|c| c.0.clone()).unwrap_or_default(),
        person: (world.get_resource::<crate::Leaders>())
            .and_then(|l| l.1.as_ref())
            .and_then(|(players, name)| Some((*players.first()?, name.as_str()))),
        campaign,
        at: SystemTime::now(),
        title,
    };
    saving.to_bytes()
}

/// Carries on the save the dialog names, outside a campaign.
fn load(world: &mut World) {
    let Some(dialog) = world.get_resource::<super::Dialog>() else {
        return;
    };
    let game = world.resource::<Data>().0.clone();
    let words = Words::of(&game.strings());
    let (save, shown) = match dialog.to_load(world, &words) {
        Ok(chosen) => chosen,
        Err(said) => return super::tell(world, said),
    };
    let kind = dialog.kind;
    if let Some(said) = words.not_plain(&save.header, &shown) {
        return super::tell(world, said);
    }
    let file = save.file;
    let brief = match tgmap::Brief::load_saved(&game, &file) {
        Ok(brief) => brief,
        Err(e) => {
            error!("{e}");
            return super::tell(
                world,
                crate::actions::fill(&words.not_loaded, &[&shown, &e]),
            );
        }
    };
    (world.resource_mut::<super::LastUsed>()).used(kind, file.clone());
    super::close(world);
    // The person goes back to the side they played, the computer
    // players to the rest.
    let person = lobby::saved_person(&brief, &world.resource::<crate::Nickname>().0);
    let setup = tghost::Setup {
        map: file.display().to_string(),
        saved: Some(file),
        seed: world.resource::<crate::Seed>().get(),
        computers: lobby::computer_sides(&brief.players, person),
        ..Default::default()
    };
    world.insert_resource(crate::loading::Pending {
        title: brief.name,
        description: brief.description,
        pictures: None,
        person,
        from_menu: true,
        mission: false,
        back: Some(Screen::MainMenu),
        joined: None,
        setup,
    });
    (world.resource_mut::<NextState<Screen>>()).set(Screen::Loading);
}
