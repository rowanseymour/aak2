//! Plays the audio the game data gives objects as things happen to them,
//! and the interface's own. What sets off which [`Cue`] lives with what
//! notices it happening; this queues the cues and plays them, read from the
//! archives the first time each file is needed.

use std::collections::HashMap;
use std::sync::Arc;

use std::f32::consts::PI;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::audio::{AddAudioSource, ChannelCount, Decodable, Sample, SampleRate, Source, Volume};
use bevy::prelude::*;
use tgdata::{Audio, AudioCategory, AudioWho, Cue, GameData, Id, ObjectAudio, SoundSwitches};
use tgrender::camera::RtsCamera;
use tgrender::space::map_point;
use tgsim::{Relation, ShotAt, Target};

use crate::music::Music;
use crate::random::Random;
use crate::{Data, Loaded, Local, Orders, Sim};

#[derive(Resource)]
pub struct Sounds {
    audio: Arc<HashMap<Id, Audio>>,
    objects: HashMap<Id, ObjectAudio>,
    /// By archive path; `None` for files that couldn't be read.
    sources: HashMap<String, Option<Handle<AudioSource>>>,
    /// Files read ahead, by archive path, to play even while no game data
    /// is at hand.
    read: HashMap<String, Arc<[u8]>>,
    /// Each sequential audio's next file.
    next: HashMap<Id, usize>,
    /// Cues waiting to play, with when.
    queued: Vec<(f64, Request)>,
    /// The middle of the match's map, where its `MAP_CENTER` cues are
    /// heard from.
    centre: Option<[f32; 2]>,
    /// How far over the ground the camera looks at sounds are heard.
    microphone: f32,
    rng: Random,
    /// Which sounds the options have on.
    pub switches: SoundSwitches,
}

struct Request {
    audio: Id,
    /// Where in the world it plays, for audio heard from a place.
    at: Option<Spot>,
    /// The player whose object set it off; none for the interface's.
    owner: Option<u32>,
    /// A game event's, which, like an object's, is dropped while as many
    /// copies as may play are playing, rather than cutting one off.
    event: bool,
}

/// How loud each kind of audio plays, as the options set it.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Volumes {
    levels: tgdata::Volumes,
    /// Nothing is heard whatever the levels, which stay as the options show
    /// them.
    /// What would play is still picked, so that it can be logged.
    muted: bool,
}

impl From<tgdata::Volumes> for Volumes {
    fn from(levels: tgdata::Volumes) -> Volumes {
        Volumes {
            levels,
            muted: false,
        }
    }
}

/// One of the [`Volumes`] the options set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Channel {
    Main,
    Fx,
    Speech,
    Music,
}

impl Channel {
    pub const ALL: [Channel; 4] = [Channel::Main, Channel::Fx, Channel::Speech, Channel::Music];
}

impl Volumes {
    /// As these, heard or not.
    pub fn muted(self, muted: bool) -> Volumes {
        Volumes { muted, ..self }
    }

    pub fn get(&self, channel: Channel) -> f32 {
        let v = &self.levels;
        match channel {
            Channel::Main => v.main,
            Channel::Fx => v.fx,
            Channel::Speech => v.speech,
            Channel::Music => v.music,
        }
    }

    pub fn set(&mut self, channel: Channel, to: f32) {
        *self.level_mut(channel) = to.clamp(0.0, 1.0);
    }

    fn level_mut(&mut self, channel: Channel) -> &mut f32 {
        let v = &mut self.levels;
        match channel {
            Channel::Main => &mut v.main,
            Channel::Fx => &mut v.fx,
            Channel::Speech => &mut v.speech,
            Channel::Music => &mut v.music,
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// How loud audio of a category is set to play, all its volumes taken
    /// together.
    pub fn set_for(&self, category: AudioCategory) -> f32 {
        let channel = match category {
            AudioCategory::Sound => Channel::Fx,
            AudioCategory::Speech => Channel::Speech,
            AudioCategory::Music => Channel::Music,
        };
        self.levels.main * self.get(channel)
    }

    /// How loud audio of a category is heard.
    pub fn of(&self, category: AudioCategory) -> f32 {
        match self.muted {
            true => 0.0,
            false => self.set_for(category),
        }
    }
}

/// A play of audio that ducks the music while it lasts.
#[derive(Component)]
pub struct Fades;

/// Paused while a full-screen video plays, to go on from where it was once
/// it ends: nothing else pauses or resumes it meanwhile.
#[derive(Component)]
pub(crate) struct Held;

/// One play of an [`Audio`].
#[derive(Component)]
pub(crate) struct Playing {
    audio: Id,
    /// When it started, to know which of an audio's plays is oldest.
    started: f64,
    category: AudioCategory,
    /// How loud it plays before the [`Volumes`] and, for one heard from a
    /// place, the camera's distance from it, which can change while it
    /// does.
    loudness: f32,
    /// Where it's heard from, for one placed on the map.
    place: Option<Place>,
    /// How loud it was last set to play.
    level: f32,
}

/// Where in the world a sound is heard from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    /// On the ground there, however high that is.
    Ground([f32; 2]),
    /// There, at that height: up in the air for what flies, or on the
    /// water for what floats.
    At([f32; 3]),
}

impl From<[f32; 2]> for Spot {
    fn from(at: [f32; 2]) -> Spot {
        Spot::Ground(at)
    }
}

impl Spot {
    /// Where `t` is heard from: where it is, up in the air for one there
    /// and on the water for one that floats.
    pub(crate) fn of(sim: &tgsim::World, ground: &tgmap::Ground, t: Target) -> Spot {
        let at = sim.position(t);
        match t {
            Target::Unit(u) => Spot::unit(sim, ground, u, at),
            Target::Building(_) => Spot::Ground(at),
        }
    }

    /// Where the regiment at `r` is heard from: its middle, as high as its
    /// first survivor is.
    pub(crate) fn regiment(sim: &tgsim::World, ground: &tgmap::Ground, r: usize) -> Spot {
        let at = sim.centre(r);
        match sim.survivors(r).next() {
            Some(u) => Spot::unit(sim, ground, u, at),
            None => Spot::Ground(at),
        }
    }

    /// `at`, as high as the unit at `u` is heard.
    fn unit(sim: &tgsim::World, ground: &tgmap::Ground, u: usize, [x, y]: [f32; 2]) -> Spot {
        let height = crate::deliveries::height_aloft(sim, ground, u, 1.0).or_else(|| {
            let template = &sim.units[u].template;
            let floats = sim.rules().bodies.get(template).is_some_and(|b| b.water);
            floats.then(|| ground.float_at([x, y]))
        });
        match height {
            Some(height) => Spot::At([x, y, height]),
            None => Spot::Ground([x, y]),
        }
    }

    /// Where a shot aimed at `aimed` is heard landing: on what it was
    /// aimed at, or on the spot.
    pub(crate) fn aimed(sim: &tgsim::World, ground: &tgmap::Ground, aimed: ShotAt) -> Spot {
        match aimed {
            ShotAt::Thing(t) => Spot::of(sim, ground, t),
            ShotAt::Ground(at) => Spot::Ground(at),
        }
    }

    /// Its three coordinates, on `ground` for one on the ground.
    pub(crate) fn in_world(self, ground: Option<&tgmap::Ground>) -> [f32; 3] {
        match self {
            Spot::Ground([x, y]) => [x, y, ground.map_or(0.0, |g| g.height_at([x, y]))],
            Spot::At(at) => at,
        }
    }
}

/// Where sounds are heard from, and which way is to its right.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Ear {
    at: [f32; 3],
    /// On the ground, of length 1.
    right: [f32; 2],
}

/// Where sounds are heard: `microphone` over the height map where the
/// camera looks, wherever its eye is, with the camera's right. Mountains
/// don't raise it, and water doesn't sink it to the bed.
fn listener(
    camera: Option<&RtsCamera>,
    ground: Option<&tgmap::Ground>,
    microphone: f32,
) -> Option<Ear> {
    let camera = camera?;
    let focus = camera.focus;
    let [x, y] = map_point(focus);
    let under = ground.map_or(focus.y, |g| g.map_height_at([x, y]));
    let right = Vec2::from(map_point(*camera.transform().right())).normalize_or(Vec2::X);
    Some(Ear {
        at: [x, y, under + microphone],
        right: right.into(),
    })
}

/// How much quieter a placed sound is behind the listener.
const BEHIND: f32 = 0.75;

/// How much of a placed sound each speaker plays, left then right, shared
/// between a play's sink and the ECS so turning the camera moves a sound
/// already playing.
#[derive(Default)]
pub(crate) struct Shares([AtomicU32; 2]);

impl Shares {
    fn new(shares: [f32; 2]) -> Arc<Shares> {
        let s = Arc::new(Shares::default());
        s.set(shares);
        s
    }

    fn get(&self) -> [f32; 2] {
        self.0
            .each_ref()
            .map(|s| f32::from_bits(s.load(Ordering::Relaxed)))
    }

    fn set(&self, shares: [f32; 2]) {
        for (s, v) in self.0.iter().zip(shares) {
            s.store(v.to_bits(), Ordering::Relaxed);
        }
    }
}

/// A placed sound's file, played in stereo at its [`Shares`].
#[derive(Asset, TypePath)]
pub(crate) struct Panned {
    source: AudioSource,
    shares: Arc<Shares>,
}

impl Decodable for Panned {
    type Decoder = Panning<<AudioSource as Decodable>::Decoder>;

    fn decoder(&self) -> Self::Decoder {
        Panning {
            input: self.source.decoder(),
            shares: self.shares.clone(),
            frame: [0.0; 2],
            next: 2,
        }
    }
}

/// A sound made mono, each speaker playing its share of it.
pub(crate) struct Panning<I> {
    input: I,
    shares: Arc<Shares>,
    frame: [Sample; 2],
    /// Which of `frame`'s speakers is next, 2 once both are played.
    next: usize,
}

impl<I: Source> Iterator for Panning<I> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.next == 2 {
            let channels = self.input.channels().get();
            let mut sum = 0.0;
            for _ in 0..channels {
                sum += self.input.next()?;
            }
            let mono = sum / Sample::from(channels);
            self.frame = self.shares.get().map(|s| mono * s);
            self.next = 0;
        }
        self.next += 1;
        Some(self.frame[self.next - 1])
    }
}

impl<I: Source> Source for Panning<I> {
    fn current_span_len(&self) -> Option<usize> {
        let channels = usize::from(self.input.channels().get());
        (self.input.current_span_len()).map(|n| n / channels * 2)
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(2).unwrap()
    }

    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        self.input.total_duration()
    }
}

/// Where a placed sound stays for as long as it plays, and how its
/// loudness falls off with the camera's distance from there.
#[derive(Clone, Copy)]
struct Place {
    at: [f32; 3],
    falloff: f32,
    range: f32,
}

impl Place {
    fn distance(&self, ear: Ear) -> f32 {
        Vec3::from(self.at).distance(Vec3::from(ear.at))
    }

    /// Whether it's near enough to `ear` to be heard at all.
    fn in_earshot(&self, ear: Ear) -> bool {
        self.distance(ear) < self.range
    }

    /// How much of it the left and right speakers play for `ear`: by the
    /// angle from the ear's right to it, height included, and a quarter
    /// less for one behind.
    fn shares(&self, ear: Ear) -> [f32; 2] {
        let off = Vec3::from(self.at) - Vec3::from(ear.at);
        let Some(off) = off.try_normalize() else {
            return [0.5; 2];
        };
        let [x, y] = ear.right;
        let angle = off.dot(Vec3::new(x, y, 0.0)).clamp(-1.0, 1.0).acos();
        let right = 1.0 - angle / PI;
        // The way it faces, a quarter turn left of its right.
        let behind = off.truncate().dot(Vec2::new(-y, x)) < 0.0;
        let cut = if behind { BEHIND } else { 1.0 };
        [(1.0 - right) * cut, right * cut]
    }
}

impl Playing {
    pub(crate) fn category(&self) -> AudioCategory {
        self.category
    }

    /// How loud it's heard by a `listener`, its category's volume at `set`
    /// and sounds ducked to `duck`.
    fn level(&self, listener: Option<Ear>, set: f32, duck: f32) -> f32 {
        let near = match (self.place, listener) {
            (None, _) => 1.0,
            (Some(p), Some(l)) => gain(p.distance(l), p.falloff, p.range),
            (Some(_), None) => 0.0,
        };
        self.loudness * near * set * ducked(self.category, duck)
    }

    fn volume(&self) -> Volume {
        Volume::Linear(self.level)
    }
}

impl Sounds {
    /// With the files of the `ready` audio read ahead. Objects' audio is
    /// left to [`Sounds::load_objects`], for a match.
    pub fn new(game: &GameData, ready: &[&str]) -> Sounds {
        let audio = game.audio();
        debug!("{} audio", audio.len());
        let read = ready
            .iter()
            .filter_map(|id| audio.get(&Id::from(*id)))
            .flat_map(|a| a.leadin.iter().chain(&a.files))
            .filter_map(|path| Some((path.clone(), Arc::from(game.read(path)?))))
            .collect();
        Sounds {
            audio,
            objects: HashMap::new(),
            sources: HashMap::new(),
            read,
            next: HashMap::new(),
            queued: Vec::new(),
            centre: None,
            microphone: game.audio_microphone_height(),
            rng: Random::of_launch(),
            switches: game.sound_switches(),
        }
    }

    /// With `audio` and the files given read ahead, and nothing else.
    #[cfg(test)]
    pub fn of(audio: Arc<HashMap<Id, Audio>>, read: &[&str]) -> Sounds {
        Sounds {
            audio,
            objects: HashMap::new(),
            sources: HashMap::new(),
            read: read
                .iter()
                .map(|p| (p.to_string(), Arc::from(&[][..])))
                .collect(),
            next: HashMap::new(),
            queued: Vec::new(),
            centre: None,
            microphone: 5.0,
            rng: Random::of_launch(),
            switches: SoundSwitches {
                replies: true,
                chat: true,
            },
        }
    }

    /// Where each queued cue is heard from.
    #[cfg(test)]
    pub(crate) fn heard_from(&self) -> Vec<Option<Spot>> {
        self.queued.iter().map(|(_, r)| r.at).collect()
    }

    /// Reads the audio object templates play, on the map `ground` is of.
    pub fn load_objects(&mut self, game: &GameData, ground: &tgmap::Ground) {
        let middle = ground.size() / 2.0;
        self.centre = Some([middle, middle]);
        self.objects = game.object_audio();
        debug!("audio played by {} object templates", self.objects.len());
    }

    /// Queues the cues `owner`'s object of a template plays for an event,
    /// at `at` for any heard from where they play.
    pub fn cue(
        &mut self,
        time: &Time,
        template: &str,
        event: fn(&ObjectAudio) -> &Vec<Cue>,
        at: impl Into<Spot>,
        owner: u32,
    ) {
        let at = at.into();
        let cues = match self.objects.get(&Id::from(template)) {
            Some(o) => event(o).clone(),
            None => return,
        };
        self.play(time, &cues, |_| Some(at), owner);
    }

    /// Queues `owner`'s object's reply to being selected or ordered, unless
    /// the options have replies off.
    pub fn reply(
        &mut self,
        time: &Time,
        template: &str,
        event: fn(&ObjectAudio) -> &Vec<Cue>,
        at: impl Into<Spot>,
        owner: u32,
    ) {
        if self.switches.replies {
            self.cue(time, template, event, at, owner);
        }
    }

    /// Queues what a portrait says as its `ids` animation starts, unless
    /// the options have replies off. It's `player`'s own, so it's held to
    /// its limit like any object's audio rather than cutting off a copy
    /// still playing.
    pub fn greeted(&mut self, time: &Time, portrait: &Id, ids: &str, player: u32) {
        if !self.switches.replies {
            return;
        }
        let Some(object) = self.objects.get(portrait) else {
            return;
        };
        let lines = (object.animations.iter())
            .filter(|a| {
                a.ids
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(ids))
            })
            .map(|a| Request {
                audio: a.audio.clone(),
                at: None,
                owner: Some(player),
                event: false,
            })
            .collect::<Vec<_>>();
        let now = time.elapsed_secs_f64();
        self.queued.extend(lines.into_iter().map(|r| (now, r)));
    }

    /// Queues the cues of `owner`'s projectile of a template landing at
    /// `at`, on a target at `to`: each where it says, the projectile's own
    /// where it landed.
    pub fn landed(
        &mut self,
        time: &Time,
        template: &Id,
        at: impl Into<Spot>,
        to: impl Into<Spot>,
        owner: u32,
    ) {
        let cues = match self.objects.get(template) {
            Some(o) => o.destroyed.clone(),
            None => return,
        };
        self.shot(time, &cues, at, to, owner);
    }

    /// Queues the cues of a shot from `from` at `to`, each where it says.
    pub fn shot(
        &mut self,
        time: &Time,
        cues: &[Cue],
        from: impl Into<Spot>,
        to: impl Into<Spot>,
        owner: u32,
    ) {
        let (from, to) = (from.into(), to.into());
        let at = |c: &Cue| match c.at.starts_with("TARGET") {
            true => to,
            false => from,
        };
        self.play(time, cues, |c| Some(at(c)), owner);
    }

    /// Queues cues set off by `owner` nowhere on the map, heard only if
    /// they're heard from anywhere.
    pub fn unplaced(&mut self, time: &Time, cues: &[Cue], owner: u32) {
        self.play(time, cues, |_| None, owner);
    }

    /// Queues cues set off by `owner`'s object, each played where `at` says;
    /// those that play only some of the times they're set off may not.
    fn play(&mut self, time: &Time, cues: &[Cue], at: impl Fn(&Cue) -> Option<Spot>, owner: u32) {
        for cue in cues {
            if self.random() * cue.every as f32 >= 1.0 {
                continue;
            }
            let request = Request {
                audio: cue.audio.clone(),
                at: match cue.at.as_str() {
                    "MAP_CENTER" => self.centre.map(Spot::Ground),
                    _ => at(cue),
                },
                owner: Some(owner),
                event: false,
            };
            let due = time.elapsed_secs_f64() + f64::from(cue.delay);
            self.queued.push((due, request));
        }
    }

    /// Queues a line of speech for every player to hear.
    pub fn speak(&mut self, time: &Time, audio: &Id) {
        let request = Request {
            audio: audio.clone(),
            at: None,
            owner: None,
            event: false,
        };
        self.queued.push((time.elapsed_secs_f64(), request));
    }

    /// Queues a sound a trigger plays, which belongs to no side: at a place
    /// on the map, or heard as if from anywhere.
    pub fn scripted(&mut self, time: &Time, audio: &Id, at: Option<[f32; 2]>) {
        let request = Request {
            audio: audio.clone(),
            at: at.map(Spot::Ground),
            owner: None,
            event: false,
        };
        self.queued.push((time.elapsed_secs_f64(), request));
    }

    /// Queues the sound a game event plays.
    pub fn event(&mut self, time: &Time, audio: &str) {
        let request = Request {
            audio: Id::from(audio),
            at: None,
            owner: None,
            event: true,
        };
        self.queued.push((time.elapsed_secs_f64(), request));
    }

    /// Queues an interface audio, such as a button's click.
    pub fn interface(&mut self, time: &Time, audio: &str) {
        let request = Request {
            audio: Id::from(audio),
            at: None,
            owner: None,
            event: false,
        };
        self.queued.push((time.elapsed_secs_f64(), request));
    }

    /// The audio of an id.
    pub fn audio(&self, id: &Id) -> Option<&Audio> {
        self.audio.get(id)
    }

    /// A number in `0..1`.
    pub fn random(&mut self) -> f32 {
        self.rng.next()
    }

    fn between(&mut self, [a, b]: [f32; 2]) -> f32 {
        a + (b - a) * self.random()
    }

    /// The file a play of `audio` plays: the next in turn for sequential
    /// audio, else any.
    fn pick(&mut self, id: &Id, audio: &Audio) -> Option<String> {
        let files = match audio.files.is_empty() {
            true => &audio.leadin,
            false => &audio.files,
        };
        if files.is_empty() {
            return None;
        }
        let i = match audio.control.sequential {
            true => {
                let next = self.next.entry(id.clone()).or_default();
                let i = *next % files.len();
                *next = i + 1;
                i
            }
            false => ((self.random() * files.len() as f32) as usize).min(files.len() - 1),
        };
        Some(files[i].clone())
    }

    fn source(
        &mut self,
        game: Option<&GameData>,
        assets: &mut Assets<AudioSource>,
        path: &str,
    ) -> Option<Handle<AudioSource>> {
        if let Some(source) = self.sources.get(path) {
            return source.clone();
        }
        let ahead = self.read.remove(path);
        if ahead.is_none() && game.is_none() {
            return None;
        }
        self.sources
            .entry(path.to_string())
            .or_insert_with(|| {
                let bytes = ahead.or_else(|| game?.read(path).map(Arc::from));
                if bytes.is_none() {
                    warn!("{path}: can't be read");
                }
                Some(assets.add(AudioSource { bytes: bytes? }))
            })
            .clone()
    }
}

/// Whether the local player hears audio for `who` set off by an object of a
/// player it stands toward as `relation`; the interface's, which no object
/// set off, always.
fn hears(who: AudioWho, relation: Option<Relation>) -> bool {
    match relation {
        None => true,
        Some(Relation::Itself) => who.local || who.player,
        Some(Relation::Ally) => who.allies,
        Some(_) => who.enemies,
    }
}

/// How loud audio heard from a place is `distance` away: falling off more
/// steeply the lower `falloff` is, to silence at `range`. The game's own
/// curve isn't known; this keeps to what its data says of it.
fn gain(distance: f32, falloff: f32, range: f32) -> f32 {
    if distance >= range {
        return 0.0;
    }
    let falloff = falloff.max(f32::EPSILON);
    falloff / (falloff + distance) * (1.0 - distance / range)
}

pub struct SoundPlugin;

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        // Without the audio plugin nothing's heard, but plays are still
        // kept track of.
        if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
            app.add_audio_source::<Panned>();
        } else if app.is_plugin_added::<AssetPlugin>() {
            app.init_asset::<Panned>();
        } else {
            app.init_resource::<Assets<Panned>>();
        }
        app.add_message::<tgrender::portrait::Greeted>()
            .add_systems(
                Update,
                (
                    greet.before(play),
                    play.after(crate::music::Ducked),
                    (follow_volumes, pause_speech).after(play),
                ),
            );
    }
}

/// Queues the lines portraits say as they greet.
fn greet(
    mut greetings: MessageReader<tgrender::portrait::Greeted>,
    mut sounds: ResMut<Sounds>,
    local: Option<Res<Local>>,
    time: Res<Time>,
) {
    let Some(player) = local.and_then(|l| l.0) else {
        greetings.clear();
        return;
    };
    for g in greetings.read() {
        sounds.greeted(&time, &g.portrait, &g.ids, player);
    }
}

/// Plays the queued cues that are due, to whoever hears them where the
/// camera looks. Files are read from the game data wherever it is, the
/// menus' or the match's; one not read before can't be while a match loads.
#[allow(clippy::too_many_arguments)]
fn play(
    mut commands: Commands,
    mut sounds: ResMut<Sounds>,
    loaded: Option<Res<Loaded>>,
    data: Option<Res<Data>>,
    mut assets: ResMut<Assets<AudioSource>>,
    mut panned: ResMut<Assets<Panned>>,
    sim: Option<Res<Sim>>,
    local: Option<Res<Local>>,
    volumes: Res<Volumes>,
    music: Option<Res<Music>>,
    orders: Option<Res<Orders>>,
    time: Res<Time>,
    cameras: Query<&RtsCamera>,
    playing: Query<(Entity, &Playing)>,
) {
    let duck = music.map_or(1.0, |m| m.duck());
    let paused = orders.is_some_and(|o| o.paused());
    let now = time.elapsed_secs_f64();
    let due = take_due(&mut sounds.queued, now);
    if due.is_empty() {
        return;
    }
    let ground = loaded.as_deref().map(|l| &l.map.ground);
    let listener = listener(cameras.single().ok(), ground, sounds.microphone);
    let mut counts: HashMap<Id, Vec<(f64, Entity)>> = HashMap::new();
    for (e, p) in &playing {
        counts
            .entry(p.audio.clone())
            .or_default()
            .push((p.started, e));
    }
    for (_, request) in due {
        let Some(audio) = sounds.audio.get(&request.audio).cloned() else {
            continue;
        };
        let relation = request
            .owner
            .map(|o| match (&sim, local.as_ref().and_then(|l| l.0)) {
                (Some(sim), Some(p)) => sim.0.sides.relation(p, o),
                _ => Relation::Neutral,
            });
        if !hears(audio.who, relation) {
            continue;
        }
        let place = match audio.control.world && !audio.world.global {
            true => match (request.at, listener) {
                (Some(at), Some(l)) => {
                    let place = Place {
                        at: at.in_world(ground),
                        falloff: audio.falloff,
                        range: audio.range,
                    };
                    // Out of earshot as it starts, it's never heard however
                    // the camera moves after, and isn't held to its limit.
                    if !place.in_earshot(l) {
                        continue;
                    }
                    Some(place)
                }
                _ => continue,
            },
            false => None,
        };
        let mut play = Playing {
            audio: request.audio.clone(),
            started: now,
            category: audio.category,
            loudness: audio.volume * (1.0 + sounds.between([audio.volume_adjust, 0.0])),
            place,
            level: 0.0,
        };
        // Nothing heard isn't played, so not read or decoded either.
        play.level = play.level(listener, volumes.set_for(audio.category), duck);
        if play.level <= 0.0 {
            continue;
        }
        // Always at its limit, with no copy to take the place of.
        if audio.limit == 0 {
            continue;
        }
        let plays = counts.entry(request.audio.clone()).or_default();
        if plays.len() >= audio.limit as usize {
            // The interface's own cut off its oldest, as the game's
            // interface audio template has them do.
            if !audio.control.interrupt && (request.owner.is_some() || request.event) {
                continue;
            }
            plays.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (_, oldest) = plays.remove(0);
            commands.entity(oldest).despawn();
        }
        let Some(file) = sounds.pick(&request.audio, &audio) else {
            continue;
        };
        let game = game_data(loaded.as_deref(), data.as_deref());
        let speed = 1.0 + sounds.between(audio.pitch_adjust);
        debug!("{}: {file} at {:.2}", request.audio, play.level);
        if volumes.is_muted() {
            continue;
        }
        let Some(source) = sounds.source(game, &mut assets, &file) else {
            continue;
        };
        // A line of speech that interrupts cuts off any playing, so only
        // one is heard at a time.
        if audio.category == AudioCategory::Speech && audio.control.interrupt {
            for (e, p) in &playing {
                if p.category == AudioCategory::Speech {
                    commands.entity(e).try_despawn();
                }
            }
        }
        let settings = PlaybackSettings {
            // Speech waits out a pause from its start.
            paused: paused && audio.category == AudioCategory::Speech,
            ..PlaybackSettings::DESPAWN
        }
        .with_volume(play.volume())
        .with_speed(speed);
        // Placed sounds are spread between the speakers; the rest play
        // centred.
        let shares = play
            .place
            .zip(listener)
            .map(|(p, l)| Shares::new(p.shares(l)));
        let mut e = commands.spawn((settings, play));
        match (shares, assets.get(&source)) {
            (Some(shares), Some(file)) => {
                let source = file.clone();
                let file = panned.add(Panned {
                    source,
                    shares: shares.clone(),
                });
                e.insert((AudioPlayer(file), Spread(shares)))
            }
            _ => e.insert(AudioPlayer::new(source)),
        };
        let e = e.id();
        if audio.control.cause_fade {
            commands.entity(e).insert(Fades);
        }
        plays.push((now, e));
    }
}

/// How much of its level a sound of `category` keeps while ducking has
/// other sounds at `duck`: sounds are ducked, and speech and music, which
/// [`music`](crate::music) ducks itself, aren't.
fn ducked(category: AudioCategory, duck: f32) -> f32 {
    match category {
        AudioCategory::Sound => duck,
        AudioCategory::Speech | AudioCategory::Music => 1.0,
    }
}

/// How a placed sound playing is spread between the speakers.
#[derive(Component)]
struct Spread(Arc<Shares>);

/// Keeps what's playing as loud as the [`Volumes`] and ducking say, and
/// each placed sound as loud as the camera's distance from it says, as
/// they change.
fn follow_volumes(
    volumes: Res<Volumes>,
    music: Option<Res<Music>>,
    sounds: Option<Res<Sounds>>,
    loaded: Option<Res<Loaded>>,
    cameras: Query<&RtsCamera>,
    mut playing: Query<(&mut Playing, Option<&mut AudioSink>, Option<&Spread>)>,
) {
    let duck = music.map_or(1.0, |m| m.duck());
    let ground = loaded.as_deref().map(|l| &l.map.ground);
    let microphone = sounds.map_or(0.0, |s| s.microphone);
    let listener = listener(cameras.single().ok(), ground, microphone);
    for (mut p, sink, spread) in &mut playing {
        let level = p.level(listener, volumes.of(p.category), duck);
        let changed = level != p.level;
        p.level = level;
        // A sink made since started at the level it was queued at.
        if let Some(mut sink) = sink
            && (changed || sink.is_added())
        {
            sink.set_volume(p.volume());
        }
        // Turning the camera turns which way it leans.
        if let (Some(place), Some(ear), Some(spread)) = (p.place, listener, spread) {
            spread.0.set(place.shares(ear));
        }
    }
}

/// Stops every line of speech playing.
pub(crate) fn hush_speech(mut commands: Commands, playing: Query<(Entity, &Playing)>) {
    for (e, p) in &playing {
        if p.category == AudioCategory::Speech {
            commands.entity(e).try_despawn();
        }
    }
}

/// Holds speech still while the match is paused, to go on from where it
/// was.
fn pause_speech(
    orders: Option<Res<Orders>>,
    playing: Query<(&Playing, &AudioSink), Without<Held>>,
) {
    let paused = orders.is_some_and(|o| o.paused());
    for (p, sink) in &playing {
        if p.category != AudioCategory::Speech || sink.is_paused() == paused {
            continue;
        }
        match paused {
            true => sink.pause(),
            false => sink.play(),
        }
    }
}

/// The game data audio's files are read from: the match's while one's
/// loaded, else the menus'.
pub(crate) fn game_data<'a>(
    loaded: Option<&'a Loaded>,
    data: Option<&'a Data>,
) -> Option<&'a GameData> {
    match (loaded, data) {
        (Some(loaded), _) => Some(&loaded.game),
        (None, Some(data)) => Some(&data.0),
        (None, None) => None,
    }
}

/// Takes what of `queued` is due by `now` out of it, leaving the rest in
/// their order.
pub(crate) fn take_due<T>(queued: &mut Vec<(f64, T)>, now: f64) -> Vec<(f64, T)> {
    if queued.iter().all(|(due, _)| *due > now) {
        return Vec::new();
    }
    let (due, waiting) = std::mem::take(queued)
        .into_iter()
        .partition(|(due, _)| *due <= now);
    *queued = waiting;
    due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_category_plays_at_its_volume_under_the_main() {
        let mut volumes = Volumes::from(tgdata::Volumes {
            main: 0.5,
            fx: 0.8,
            speech: 1.0,
            music: 0.2,
        });
        assert_eq!(volumes.of(AudioCategory::Sound), 0.4);
        assert_eq!(volumes.of(AudioCategory::Speech), 0.5);
        assert_eq!(volumes.of(AudioCategory::Music), 0.1);
        volumes.set(Channel::Main, 2.0);
        assert_eq!(volumes.get(Channel::Main), 1.0);
    }

    #[test]
    fn muted_nothing_is_heard_though_the_levels_stay() {
        let volumes = Volumes::from(tgdata::Volumes {
            main: 0.5,
            fx: 0.8,
            speech: 1.0,
            music: 0.2,
        })
        .muted(true);
        assert_eq!(volumes.of(AudioCategory::Sound), 0.0);
        assert_eq!(volumes.of(AudioCategory::Music), 0.0);
        assert_eq!(volumes.get(Channel::Fx), 0.8);
    }

    /// An interface click, played from `click.wav`.
    fn click() -> Audio {
        let mut audio = crate::music::tests::silent();
        audio.category = AudioCategory::Sound;
        audio.files = vec!["click.wav".into()];
        audio.volume = 1.0;
        audio
    }

    /// Plays a click with the FX volume at `fx`, and says how many plays
    /// started and whether its file was read.
    fn click_at(fx: f32, muted: bool) -> (usize, bool) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(
                Volumes::from(tgdata::Volumes {
                    main: 1.0,
                    fx,
                    speech: 1.0,
                    music: 1.0,
                })
                .muted(muted),
            );
        let audio = HashMap::from([(Id::from("click"), click())]);
        let mut sounds = Sounds::of(Arc::new(audio), &["click.wav"]);
        sounds.interface(app.world().resource::<Time>(), "click");
        app.insert_resource(sounds).update();
        let world = app.world_mut();
        let plays = world.query::<&AudioPlayer>().iter(world).count();
        let read = !world.resource::<Sounds>().read.contains_key("click.wav");
        (plays, read)
    }

    #[test]
    fn a_line_of_speech_cuts_off_the_one_playing() {
        let line = |file: &str| {
            let mut audio = click();
            audio.category = AudioCategory::Speech;
            audio.control.interrupt = true;
            audio.files = vec![file.into()];
            audio
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(Volumes::from(tgdata::Volumes {
                main: 1.0,
                fx: 1.0,
                speech: 1.0,
                music: 1.0,
            }));
        let audio = HashMap::from([
            (Id::from("one"), line("one.mp3")),
            (Id::from("two"), line("two.mp3")),
            (Id::from("click"), click()),
        ]);
        let sounds = Sounds::of(Arc::new(audio), &["one.mp3", "two.mp3", "click.wav"]);
        app.insert_resource(sounds);
        let ask = |app: &mut App, id: &str| {
            let time = *app.world().resource::<Time>();
            let mut sounds = app.world_mut().resource_mut::<Sounds>();
            match id {
                "click" => sounds.interface(&time, id),
                _ => sounds.speak(&time, &Id::from(id)),
            }
            app.update();
        };
        let playing = |app: &mut App| {
            let world = app.world_mut();
            let mut plays: Vec<_> = (world.query::<&Playing>().iter(world))
                .map(|p| p.audio.to_string())
                .collect();
            plays.sort();
            plays
        };
        ask(&mut app, "one");
        ask(&mut app, "click");
        ask(&mut app, "two");
        assert_eq!(playing(&mut app), ["click", "two"], "other sounds carry on");
    }

    #[test]
    fn audio_turned_all_the_way_down_isnt_read_or_played() {
        assert_eq!(click_at(0.5, false), (1, true));
        assert_eq!(click_at(0.0, false), (0, false));
    }

    #[test]
    fn audio_limited_to_none_never_plays() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(Volumes::from(tgdata::Volumes {
                main: 1.0,
                fx: 1.0,
                speech: 1.0,
                music: 1.0,
            }));
        let mut audio = click();
        audio.limit = 0;
        let audio = HashMap::from([(Id::from("click"), audio)]);
        let mut sounds = Sounds::of(Arc::new(audio), &["click.wav"]);
        sounds.interface(app.world().resource::<Time>(), "click");
        app.insert_resource(sounds).update();
        let world = app.world_mut();
        assert_eq!(world.query::<&AudioPlayer>().iter(world).count(), 0);
    }

    #[test]
    fn an_event_sound_asked_for_again_while_playing_is_dropped() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(Volumes::from(tgdata::Volumes {
                main: 1.0,
                fx: 1.0,
                speech: 1.0,
                music: 1.0,
            }));
        let mut audio = click();
        audio.limit = 1;
        audio.control.interrupt = false;
        let audio = HashMap::from([(Id::from("click"), audio)]);
        let mut sounds = Sounds::of(Arc::new(audio), &["click.wav"]);
        let time = *app.world().resource::<Time>();
        sounds.event(&time, "click");
        sounds.event(&time, "click");
        app.insert_resource(sounds).update();
        let world = app.world_mut();
        let first: Vec<_> = world
            .query_filtered::<Entity, With<AudioPlayer>>()
            .iter(world)
            .collect();
        assert_eq!(first.len(), 1);
        let time = *app.world().resource::<Time>();
        app.world_mut()
            .resource_mut::<Sounds>()
            .event(&time, "click");
        app.update();
        let world = app.world_mut();
        let now: Vec<_> = world
            .query_filtered::<Entity, With<AudioPlayer>>()
            .iter(world)
            .collect();
        assert_eq!(now, first, "the first carries on");
    }

    #[test]
    fn muted_audio_isnt_read_or_played() {
        assert_eq!(click_at(0.5, true), (0, false));
    }

    #[test]
    fn a_shots_cues_are_heard_from_where_they_say() {
        let cue = |at: &str| Cue {
            audio: Id::from(at),
            at: at.into(),
            delay: 0.0,
            looping: false,
            every: 1,
        };
        let cues = ["SELF", "TARGET_GROUND", "MAP_CENTER"].map(cue);
        let mut sounds = Sounds::of(Arc::default(), &[]);
        sounds.centre = Some([64.0, 64.0]);
        let time = Time::<()>::default();
        let plane = Spot::At([1.0, 2.0, 30.0]);
        sounds.shot(&time, &cues, plane, [3.0, 4.0], 1);
        let heard = sounds.heard_from();
        assert_eq!(
            heard,
            [
                Some(plane),
                Some(Spot::Ground([3.0, 4.0])),
                Some(Spot::Ground([64.0, 64.0]))
            ]
        );
    }

    #[test]
    fn replies_are_queued_only_while_switched_on() {
        let reply = Cue {
            audio: Id::from("select"),
            at: "SELF".into(),
            delay: 0.0,
            looping: false,
            every: 1,
        };
        let audio = ObjectAudio {
            selected: vec![reply],
            ..ObjectAudio::default()
        };
        let mut sounds = Sounds::of(Arc::default(), &[]);
        sounds.objects.insert(Id::from("infantry"), audio);
        let time = Time::<()>::default();
        sounds.switches.replies = false;
        sounds.reply(&time, "infantry", |a| &a.selected, [0.0; 2], 1);
        assert!(sounds.queued.is_empty());
        sounds.switches.replies = true;
        sounds.reply(&time, "infantry", |a| &a.selected, [0.0; 2], 1);
        assert_eq!(sounds.queued.len(), 1);
    }

    #[test]
    fn a_greeting_says_its_animations_line_while_replies_are_on() {
        let line = |ids: &str, audio: &str| tgdata::AnimationAudio {
            kind: tgdata::AnimationKind::Selected,
            ids: Some(ids.into()),
            interval: None,
            audio: Id::from(audio),
            looping: false,
        };
        let audio = ObjectAudio {
            animations: vec![line("talk1", "patton_select"), line("talk2", "other")],
            ..ObjectAudio::default()
        };
        let mut sounds = Sounds::of(Arc::default(), &[]);
        sounds.objects.insert(Id::from("patton_portrait"), audio);
        let time = Time::<()>::default();
        sounds.switches.replies = false;
        sounds.greeted(&time, &Id::from("patton_portrait"), "talk1", 1);
        assert!(sounds.queued.is_empty());
        sounds.switches.replies = true;
        sounds.greeted(&time, &Id::from("patton_portrait"), "TALK1", 1);
        let queued: Vec<_> = sounds
            .queued
            .iter()
            .map(|(_, r)| (&r.audio, r.owner))
            .collect();
        assert_eq!(queued, [(&Id::from("patton_select"), Some(1))]);
    }

    #[test]
    fn a_placed_sound_grows_quieter_as_the_camera_moves_off() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(Volumes::from(tgdata::Volumes {
                main: 1.0,
                fx: 1.0,
                speech: 1.0,
                music: 1.0,
            }));
        let mut boom = click();
        boom.control.world = true;
        let audio = HashMap::from([(Id::from("boom"), boom)]);
        let mut sounds = Sounds::of(Arc::new(audio), &["click.wav"]);
        sounds.scripted(
            app.world().resource::<Time>(),
            &Id::from("boom"),
            Some([0.0, 0.0]),
        );
        let camera = app.world_mut().spawn(RtsCamera::new(Vec3::ZERO)).id();
        app.insert_resource(sounds).update();
        let level = |app: &mut App, x: f32| {
            let world = app.world_mut();
            world.get_mut::<RtsCamera>(camera).unwrap().focus.x = x;
            app.update();
            let world = app.world_mut();
            world.query::<&Playing>().single(world).unwrap().level
        };
        // Heard from over the ground, as far up as the microphone.
        let near = gain(5.0, 4.0, 64.0);
        assert_eq!(level(&mut app, 0.0), near);
        assert_eq!(level(&mut app, 12.0), gain(13.0, 4.0, 64.0));
        assert_eq!(level(&mut app, 64.0), 0.0);
        assert_eq!(
            level(&mut app, 0.0),
            near,
            "it's still heard from where it began"
        );
        let world = app.world_mut();
        let mut cam = world.get_mut::<RtsCamera>(camera).unwrap();
        (cam.distance, cam.pitch) = (cam.distance * 2.0, cam.pitch / 2.0);
        assert_eq!(level(&mut app, 0.0), near, "nor zooming or tilting");
    }

    #[test]
    fn what_floats_is_heard_on_the_water() {
        let ground = tgmap::Ground::sea(vec![3.0; 4], 10.0);
        let ship = Target::Unit(0);
        let sim = crate::orders::testing::fresh();
        let [x, y] = sim.position(ship);
        assert_eq!(Spot::of(&sim, &ground, ship), Spot::Ground([x, y]));
        assert_eq!(Spot::Ground([x, y]).in_world(Some(&ground))[2], -7.0);
        let mut rules = tgsim::Rules::default();
        let body = tgsim::Body {
            shape: tgdata::Shape::Circle { radius: 1.0 },
            water: true,
            ethereal: false,
        };
        rules.bodies.insert(sim.units[0].template.clone(), body);
        let sim = crate::orders::testing::fresh_by(rules);
        assert_eq!(Spot::of(&sim, &ground, ship), Spot::At([x, y, 2.5]));
        assert_eq!(Spot::regiment(&sim, &ground, 0), Spot::At([x, y, 2.5]));
    }

    #[test]
    fn sounds_are_heard_over_the_ground_the_camera_looks_at() {
        let ground = tgmap::Ground::from_heights(vec![10.0; 4]);
        let mut camera = RtsCamera::new(Vec3::new(1.0, 0.0, -2.0));
        camera.distance *= 2.0;
        let heard = |c: &RtsCamera| listener(Some(c), Some(&ground), 5.0);
        let at = |c: &RtsCamera| heard(c).map(|e| e.at);
        assert_eq!(at(&camera), Some([1.0, 2.0, 15.0]));
        camera.pitch /= 2.0;
        assert_eq!(at(&camera), Some([1.0, 2.0, 15.0]));
        camera.yaw = 0.0;
        assert_eq!(heard(&camera).unwrap().right, [1.0, 0.0]);
        assert_eq!(listener(None, Some(&ground), 5.0), None);
    }

    /// An app playing `boom`, a placed sound of `limit` copies at most and
    /// `global` or not, heard by a camera on (0, 0).
    fn booming(limit: u32, global: bool) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, SoundPlugin))
            .init_resource::<Assets<AudioSource>>()
            .insert_resource(Volumes::from(tgdata::Volumes {
                main: 1.0,
                fx: 1.0,
                speech: 1.0,
                music: 1.0,
            }));
        let mut boom = click();
        boom.control.world = true;
        boom.world.global = global;
        boom.limit = limit;
        let audio = HashMap::from([(Id::from("boom"), boom)]);
        app.insert_resource(Sounds::of(Arc::new(audio), &["click.wav"]));
        let camera = app.world_mut().spawn(RtsCamera::new(Vec3::ZERO)).id();
        (app, camera)
    }

    /// Queues a `boom` at each of `at`, and plays what's due.
    fn boom(app: &mut App, at: &[[f32; 2]]) {
        let time = *app.world().resource::<Time>();
        let mut sounds = app.world_mut().resource_mut::<Sounds>();
        for at in at {
            sounds.scripted(&time, &Id::from("boom"), Some(*at));
        }
        app.update();
    }

    /// Where each placed sound playing is heard from, across the ground.
    fn booming_at(app: &mut App) -> Vec<[f32; 2]> {
        let world = app.world_mut();
        (world.query::<&Playing>().iter(world))
            .filter_map(|p| p.place.map(|p| [p.at[0], p.at[1]]))
            .collect()
    }

    #[test]
    fn a_placed_sound_is_out_of_earshot_by_its_distance_up_too() {
        let (mut app, _) = booming(3, false);
        // 63.9 across, but 5 down to it from the microphone.
        boom(&mut app, &[[63.9, 0.0], [0.0, 63.0]]);
        assert_eq!(booming_at(&mut app), [[0.0, 63.0]]);
        let now = app.world().resource::<Time>().elapsed_secs_f64();
        let mut sounds = app.world_mut().resource_mut::<Sounds>();
        // Planes nearly overhead, one higher up than the range.
        for at in [[1.0, 1.0, 70.0], [2.0, 2.0, 40.0]] {
            let request = Request {
                audio: Id::from("boom"),
                at: Some(Spot::At(at)),
                owner: None,
                event: false,
            };
            sounds.queued.push((now, request));
        }
        app.update();
        assert_eq!(booming_at(&mut app), [[0.0, 63.0], [2.0, 2.0]]);
    }

    #[test]
    fn a_placed_sound_out_of_earshot_as_it_starts_is_never_heard() {
        let (mut app, camera) = booming(2, false);
        boom(&mut app, &[[64.0, 0.0], [0.0, 63.5]]);
        assert_eq!(booming_at(&mut app), [[0.0, 63.5]]);
        let world = app.world_mut();
        world.get_mut::<RtsCamera>(camera).unwrap().focus.x = 64.0;
        app.update();
        assert_eq!(
            booming_at(&mut app),
            [[0.0, 63.5]],
            "the camera coming near brings nothing"
        );
    }

    #[test]
    fn a_placed_sound_out_of_earshot_isnt_held_to_its_limit() {
        let (mut app, _) = booming(1, false);
        boom(&mut app, &[[100.0, 0.0], [1.0, 0.0]]);
        assert_eq!(booming_at(&mut app), [[1.0, 0.0]], "nor counts towards it");
        boom(&mut app, &[[100.0, 0.0]]);
        assert_eq!(
            booming_at(&mut app),
            [[1.0, 0.0]],
            "nor cuts off the copy playing"
        );
    }

    #[test]
    fn a_global_sound_is_heard_however_far() {
        let (mut app, _) = booming(1, true);
        boom(&mut app, &[[1000.0, 0.0]]);
        let world = app.world_mut();
        assert_eq!(world.query::<&Playing>().iter(world).count(), 1);
    }

    #[test]
    fn a_placed_sound_is_spread_by_its_angle_from_the_cameras_right() {
        let ear = Ear {
            at: [0.0, 0.0, 5.0],
            right: [1.0, 0.0],
        };
        let shares = |[x, y, z]: [f32; 3]| {
            let place = Place {
                at: [x, y, z + 5.0],
                falloff: 4.0,
                range: 64.0,
            };
            place.shares(ear).map(|s| (s * 1e4).round() / 1e4)
        };
        assert_eq!(shares([10.0, 0.0, 0.0]), [0.0, 1.0], "right alone");
        assert_eq!(shares([-10.0, 0.0, 0.0]), [1.0, 0.0], "left alone");
        assert_eq!(shares([0.0, 10.0, 0.0]), [0.5, 0.5], "ahead, centred");
        assert_eq!(shares([10.0, 10.0, 0.0]), [0.25, 0.75], "by the angle");
        assert_eq!(shares([0.0, 0.0, 10.0]), [0.5, 0.5], "overhead");
        assert_eq!(shares([0.0, 0.0, 0.0]), [0.5, 0.5], "where it listens");
        assert_eq!(shares([10.0, 0.0, 10.0]), [0.25, 0.75], "height counts");
        assert_eq!(
            shares([10.0, -10.0, 0.0]),
            [0.25 * BEHIND, 0.75 * BEHIND],
            "a quarter quieter behind"
        );
        assert_eq!(shares([0.0, -10.0, 0.0]), [0.5 * BEHIND; 2]);
    }

    /// A sound of `frame` over and over, `left` samples more of it.
    struct Tone {
        frame: Vec<f32>,
        left: usize,
    }

    impl Iterator for Tone {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            self.left = self.left.checked_sub(1)?;
            Some(self.frame[self.frame.len() - 1 - self.left % self.frame.len()])
        }
    }

    impl Source for Tone {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> ChannelCount {
            ChannelCount::new(self.frame.len() as u16).unwrap()
        }

        fn sample_rate(&self) -> SampleRate {
            SampleRate::new(44100).unwrap()
        }

        fn total_duration(&self) -> Option<std::time::Duration> {
            None
        }
    }

    #[test]
    fn each_speaker_plays_its_share_of_the_sound_made_mono() {
        let shares = Shares::new([0.25, 0.75]);
        let stereo = Tone {
            frame: vec![1.0, 0.0],
            left: 4,
        };
        let panning = Panning {
            input: stereo,
            shares: shares.clone(),
            frame: [0.0; 2],
            next: 2,
        };
        assert_eq!(panning.channels().get(), 2);
        let mut panning = panning;
        assert_eq!(panning.next(), Some(0.125));
        assert_eq!(panning.next(), Some(0.375));
        shares.set([1.0, 0.0]);
        let rest: Vec<_> = panning.collect();
        assert_eq!(rest, [0.5, 0.0], "following its shares as they change");
    }

    #[test]
    fn turning_the_camera_turns_which_way_a_sound_leans() {
        let (mut app, camera) = booming(1, false);
        boom(&mut app, &[[10.0, 0.0]]);
        let shares = |app: &mut App| {
            let world = app.world_mut();
            let spread = world.query::<&Spread>().single(world).unwrap();
            spread.0.get().map(|s| (s * 1e4).round() / 1e4)
        };
        // The camera faces north-east-ish, so east is ahead and to its right.
        let [left, right] = shares(&mut app);
        assert!(right > left && left > 0.0);
        let world = app.world_mut();
        world.get_mut::<RtsCamera>(camera).unwrap().yaw = 0.0;
        app.update();
        // Straight to its right on the ground, 5 below the microphone.
        let right = 1.0 - (5.0f32 / 10.0).atan() / PI;
        let right = (right * 1e4).round() / 1e4;
        assert_eq!(shares(&mut app), [1.0 - right, right]);
    }

    #[test]
    fn audio_fades_to_silence_at_its_range() {
        assert_eq!(gain(0.0, 4.0, 64.0), 1.0);
        assert!(gain(4.0, 4.0, 64.0) < 0.5);
        assert!(gain(4.0, 2.0, 64.0) < gain(4.0, 4.0, 64.0));
        assert_eq!(gain(64.0, 4.0, 64.0), 0.0);
        assert_eq!(gain(100.0, 4.0, 64.0), 0.0);
    }

    #[test]
    fn who_hears() {
        let callout = AudioWho {
            player: true,
            ..AudioWho::default()
        };
        assert!(hears(callout, Some(Relation::Itself)));
        assert!(!hears(callout, Some(Relation::Enemy)));
        let everyone = AudioWho {
            player: true,
            allies: true,
            enemies: true,
            ..AudioWho::default()
        };
        assert!(hears(everyone, Some(Relation::Ally)));
        assert!(hears(everyone, Some(Relation::Neutral)));
        assert!(hears(AudioWho::default(), None));
    }
}
