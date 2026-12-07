//! Game sound: the race sound (motorview::race_audio, heard from the game camera), horns,
//! menu sounds, CD music and movie sound. Spec: re-notes/07-audio.md.

use crate::front::{Game, Screen, Sfx};
use motor_audio::{Audio, MusicStream, Params, Tone, VoiceId};
use motorview::drive::CamMode;
use motorview::race_audio::{index_music, Bank, EngineSound, Ear, RaceAudio, HORN_FAR, HORN_NEAR, MASTER, MUSIC_VOLUME};
use motorview::render::RenderMode;
pub use motorview::race_audio::{race_sounds, RaceSounds};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The audio CD's track layout: 1 data, 2 results, 3 menu (the MenuCDTrack default),
/// 4.. per-track music (CDTrack).
const CD_RESULTS: u32 = 2;

pub struct GameAudio {
    audio: Audio,
    bank: Bank,
    /// menusound.cfg: event -> sample under Sounds/Menu
    menu: HashMap<u32, String>,
    /// Menyloop.wav when no CD rip is present
    music: Option<VoiceId>,
    /// the race sound (its own sample bank, the same mixer)
    race: RaceAudio,
    /// Music/: CD track number -> file (leading digits of the file name)
    cd: HashMap<u32, PathBuf>,
    /// CD track now streaming
    cd_playing: Option<u32>,
    /// a movie's sound sits in the music slot (`movie`)
    movie_sound: bool,
    /// user volumes 0..1 (Settings vol_*): effects, music, track ambience
    sfx: f32,
    mus: f32,
    amb: f32,
    /// REMASTER Car screen: the horn being tried (a new one cuts it)
    horn_try: Option<VoiceId>,
    /// by racer: the network car's horn presses played so far (`NetCar::honks`, #560)
    honks: Vec<u32>,
    /// the id of the output the sound is on (#260): what the player picked on the Sound screen, None = the system default
    device: Option<String>,
    /// `--film` (#614): the music (the CD tracks, Menyloop.wav, a movie's sound) at volume 0, the effects play on
    pub no_music: bool,
}

/// The CD track numbers present in Music/, ascending.
pub fn cd_track_numbers(root: &Path) -> Vec<u32> {
    let mut v: Vec<u32> = index_music(root).into_keys().collect();
    v.sort_unstable();
    v
}

/// The title of each CD track present in Music/, from its file name: "04 RedRock.mp3" -> "RedRock" (the
/// Remaster Songs tab, #259).
pub fn cd_track_names(root: &Path) -> HashMap<u32, String> {
    index_music(root)
        .into_iter()
        .filter_map(|(n, p)| {
            let stem = p.file_stem()?.to_string_lossy().to_string();
            let name = stem.trim_start_matches(|c: char| c.is_ascii_digit()).trim_matches(|c: char| c == ' ' || c == '-' || c == '_' || c == '.').to_string();
            Some((n, name))
        })
        .collect()
}

/// The length in seconds of each CD track present in Music/ (the song-to-track table's Length
/// column; the original reads it from the disc's table of contents, 0x469668). Tracks whose
/// length cannot be read are left out.
pub fn cd_track_lengths(root: &Path) -> HashMap<u32, u32> {
    index_music(root).into_iter().filter_map(|(n, p)| Some((n, motor_audio::music::duration_secs(&p)?))).collect()
}

/// Parse Sounds/Menu/menusound.cfg: SampleName lines, each followed by SampleEvent numbers.
/// The first sample listed for an event wins.
fn menu_events(root: &Path) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(raw) = motor_data::fs::read(root, "Sounds/Menu/menusound.cfg") else { return map };
    let c = motor_data::cfg::Config::parse(&raw);
    let mut sample = None;
    for e in &c.entries {
        match e.key.to_ascii_lowercase().as_str() {
            "samplename" => sample = e.values.first().cloned(),
            "sampleevent" => {
                if let Some(s) = &sample {
                    for v in &e.values {
                        if let Ok(n) = v.parse::<u32>() {
                            map.entry(n).or_insert_with(|| format!("Menu/{s}"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    map
}

impl GameAudio {
    pub fn new(root: &Path, audio: Audio, device: Option<String>) -> GameAudio {
        audio.with(|m| m.master = MASTER.get());
        let cd = index_music(root);
        if !cd.is_empty() {
            log::info!(target: "audio", "music: {} CD tracks in Music/", cd.len());
        }
        let race = RaceAudio::new(root, audio.share());
        GameAudio { audio, bank: Bank::new(root), menu: menu_events(root), music: None, race, cd, cd_playing: None, movie_sound: false, sfx: 0.8, mus: 0.7, amb: 0.8, horn_try: None, honks: Vec::new(), device, no_music: false }
    }


    /// Rain (#648): how open to the sky the race's listener is (`RaceAudio::rain_open`), for `--record-audio`'s report
    pub fn rain_open(&self) -> Option<f32> {
        self.race.rain_open()
    }

    /// REMASTER (#776): what the water sounds did in this race, for `--record-audio`'s report.
    pub fn water_stats(&self) -> Option<motorview::race_audio::WaterStats> {
        self.race.water_stats()
    }

    /// REMASTER Acoustics (#752): the space the race's listener is in and the probe's mean cost (µs a frame), for
    /// `--record-audio`'s report; None while the bus is off
    pub fn acoustics(&self) -> Option<(motorview::acoustics::Space, f64)> {
        self.race.acoustic_space().map(|s| (s, self.race.probe_us()))
    }

    /// REMASTER Acoustics (#752): how hidden each racer was from the race's listener (`RaceAudio::occlusion`), for
    /// `--record-audio`'s report
    pub fn occlusion(&self) -> &[Option<f32>] {
        self.race.occlusion()
    }

    /// REMASTER (#756): the speed level of each skyway train voice in the last frame, for `--record-audio`'s report
    pub fn extra_levels(&self) -> Vec<f32> {
        self.race.extra_levels()
    }

    /// Stop the race's sound (`--record-audio`'s end)
    pub fn stop_race(&mut self) {
        self.race.stop();
    }

    fn play(&mut self, rel: &str, p: Params) -> Option<VoiceId> {
        let clip = self.bank.get(rel)?;
        Some(self.audio.play(&clip, p))
    }

    /// Stop a voice (the horn being tried).
    fn stop_slot(&self, slot: &mut Option<VoiceId>) {
        if let Some(v) = slot.take() {
            self.audio.stop(v);
        }
    }

    /// REMASTER Acoustics (#752): send a horn to the race's reverb while it plays (nothing with the bus off).
    fn send(&self, v: Option<VoiceId>) {
        if let (Some(v), Some(level)) = (v, self.race.send_level()) {
            self.audio.set_send(v, level);
        }
    }

    /// A sound effect, at the effects volume.
    fn one_shot(&mut self, rel: &str, volume: f32) {
        let volume = volume * self.sfx;
        self.play(rel, Params { volume, ..Default::default() });
    }


    /// Per frame, after the game has updated.
    pub fn sync(&mut self, game: &mut Game, dt: f32) {
        // #260: the output the player picked on the Sound screen. Moved first, so the click of the step that picked it
        // (queued below) is heard on the new one; the mixer, with the music and the voices, plays on.
        let want = game.settings.sound_device.as_ref().map(|d| d.id.as_str());
        if want != self.device.as_deref() {
            self.audio.switch(want);
            self.device = want.map(str::to_string);
        }
        game.sound_device_failed = self.audio.fallback().is_some();
        game.sound_silent = !self.audio.has_device();
        let pct = |v: u32| v.min(100) as f32 / 100.0;
        (self.sfx, self.mus, self.amb) = (pct(game.settings.vol_sfx), pct(game.settings.vol_music), pct(game.settings.vol_ambient));
        if self.no_music {
            self.mus = 0.0;
        }
        (self.race.sfx, self.race.amb) = (self.sfx, self.amb);
        for s in std::mem::take(&mut game.sfx) {
            match s {
                Sfx::Menu(e) => {
                    if let Some(rel) = self.menu.get(&e).cloned() {
                        self.one_shot(&rel, 0.8);
                    }
                }
                Sfx::Horn | Sfx::Honk(_) | Sfx::HornTry => {
                    let i = if let Sfx::Honk(i) = s { i } else { game.settings.horn };
                    if s == Sfx::HornTry {
                        let mut v = self.horn_try.take();
                        self.stop_slot(&mut v);
                    }
                    if let Some(h) = game.horns.get(i).cloned() {
                        let p = Params { volume: 0.9 * (1.0 + h.volume_change * 0.01) * self.sfx, pitch: 1.0 + h.pitch_change * 0.01, ..Default::default() };
                        let v = self.play(&h.sample, p);
                        self.send(v);
                        if s == Sfx::HornTry {
                            self.horn_try = v;
                        }
                    }
                }
            }
        }
        // race sounds live while racing or paused; results and menus stop them
        let racing = game.screen.in_race();
        if self.race.active() && (!racing || game.race.is_none()) {
            self.race.stop();
            self.music = None;
            self.honks.clear();
        }
        self.movie(game);
        if !game.screen.is_movie() {
            self.music(game);
        }
        // REMASTER: the setting's engine sound, Classic in the Classic mode; a change (the menu row, F9) swaps the
        // engine voices of a running race
        self.race.set_engine_sound(effective_engine_sound(game));
        // REMASTER Acoustics (#752): the setting in the Remaster mode, off in Classic (no bus, the dry mix bit for bit)
        self.race.set_acoustics(game.settings.acoustics && game.settings.view.mode == RenderMode::Remaster);
        // REMASTER (#756): the skyway trains are heard while they are drawn (World fill on, Remaster; `world_fill` is false in Classic)
        self.race.set_extras(game.settings.view.world_fill());
        if let (Some(r), false, Screen::Race) = (&mut game.race, self.race.active(), game.screen) {
            // #335 the sounds the loading worker decoded
            if let Some(pre) = r.sounds.take() {
                self.race.adopt(pre);
            }
            self.race.start(game.tracks[r.track].n, &r.sess.race);
        }
        if let Some(r) = &game.race {
            if game.screen == Screen::Race && !game.frozen && !r.pb.as_ref().is_some_and(|p| r.watch.is_some() && game.settings.view.modern_hud() && p.silent()) {
                let ear = Ear { cam: if r.sess.top_down() { r.sess.base_camera() } else { r.cam }, focus: r.sess.focus, in_car: r.sess.cam == CamMode::InCar, enclosed: matches!(r.sess.cam, CamMode::InCar | CamMode::Bumper), cine: None };
                self.race.update(&r.sess, &ear, dt);
                self.remote_horns(game, &ear);
            } else {
                self.race.silence();
            }
        }
    }

    /// The other players' horns in a network race (#560): one horn per press their samples carried, the horn each
    /// picked (else ours), heard from its car like the race sound (Remaster Acoustics: muffled by what hides the car, #754).
    fn remote_horns(&mut self, game: &Game, ear: &Ear) {
        let (Some(r), Some(net)) = (&game.race, &game.net) else { return };
        let racers = &r.sess.race.racers;
        self.honks.resize(racers.len(), 0);
        for (slot, rc) in racers.iter().enumerate() {
            let Some(n) = &rc.net else { continue };
            let seen = std::mem::replace(&mut self.honks[slot], n.honks);
            // #578: an empty seat of a weekly run honks no more
            if n.honks <= seen || rc.absent() {
                continue;
            }
            let theirs = net.player.horn_of(slot).and_then(|name| game.horns.iter().find(|h| motor_net::proto::horn_name(&h.name) == name));
            let Some(h) = theirs.or_else(|| game.horns.get(game.settings.horn)).cloned() else { continue };
            let (volume, pan) = ear.place(rc.car.pos, HORN_NEAR.get(), HORN_FAR.get(), 0.9 * (1.0 + h.volume_change * 0.01) * self.sfx);
            if volume > 0.0 {
                let p = Params { volume, pan, pitch: 1.0 + h.pitch_change * 0.01, ..Default::default() };
                // REMASTER Acoustics (#754): a horn from behind the world is quieter and duller, like its car's engine
                match self.race.horn_muffle(&r.sess, ear, slot) {
                    Some((hide, low_pass)) => {
                        let Some(clip) = self.bank.get(&h.sample) else { continue };
                        // the reverb gets the level the occlusion took (#752's rule), the filter is in before the first buffer
                        let send = self.race.send_level().unwrap_or(1.0) / hide.max(1e-3);
                        self.audio.with(|m| {
                            let v = m.play(&clip, Params { volume: volume * hide, ..p });
                            m.set_tone(v, Some(Tone { low_pass, ..Default::default() }));
                            m.set_send(v, send);
                        });
                    }
                    None => {
                        let v = self.play(&h.sample, p);
                        self.send(v);
                    }
                }
            }
        }
    }

    /// A movie's sound (#42, #43): a PCM stream in the music slot at the CD music volume. It also
    /// gives the movie its clock, the samples the mixer has played; without a sound device the
    /// movie runs on frame time. The CD track comes back after the last movie.
    fn movie(&mut self, game: &mut Game) {
        match (&mut game.movie, game.screen) {
            (Some(m), scr) if scr.is_movie() => {
                if m.is_held() {
                    match m.audio_rate().filter(|_| self.audio.has_device()) {
                        Some(rate) => {
                            let (stream, feed) = MusicStream::pcm(rate, 0.0);
                            self.audio.with(|x| x.set_music(Some(stream)));
                            m.attach_audio(feed);
                            self.movie_sound = true;
                            // the original stops the CD before a result movie (0x40f3f4); the menu loop must not play under it
                            if let Some(v) = self.music.take() {
                                self.audio.stop(v);
                            }
                        }
                        None => m.use_timer(),
                    }
                }
                let v = if game.settings.music { MUSIC_VOLUME * self.mus } else { 0.0 };
                self.audio.with(|x| x.set_music_volume(v));
            }
            _ if self.movie_sound => {
                self.audio.with(|x| x.set_music(None));
                self.movie_sound = false;
                self.cd_playing = None; // `music` picks the screen's track again
            }
            _ => {}
        }
    }

    /// The CD track this screen wants: the race's CDTrack, results, or the menu track.
    /// Loading keeps whatever plays.
    fn wanted_cd(game: &Game) -> Option<Option<u32>> {
        if !game.settings.music {
            return Some(None);
        }
        Some(match game.screen {
            Screen::Loading => return None,
            s if s.in_race() => game.race.as_ref().map(|r| game.race_cd_track(r.track)),
            Screen::Results => Some(CD_RESULTS),
            // the song-to-track table's Enter plays the picked song until the screen is left
            Screen::Sound if game.cd_preview.is_some() => game.cd_preview,
            _ => Some(game.settings.menu_cd_track),
        })
    }

    /// Stream ripped CD music from Music/, or loop Menyloop.wav in the menus without it.
    fn music(&mut self, game: &Game) {
        let Some(want) = Self::wanted_cd(game) else { return };
        let want = want.filter(|n| self.cd.contains_key(n));
        if want != self.cd_playing {
            let stream = want.and_then(|n| self.cd.get(&n)).map(|p| MusicStream::open(p, game.settings.cd_loop, MUSIC_VOLUME));
            self.audio.with(|m| m.set_music(stream));
            self.cd_playing = want;
        }
        // Menyloop.wav (loaded at race init, 0x45880c) when there is no menu track to stream
        let in_menus = !(game.screen.in_race() || game.screen == Screen::Loading);
        let fallback = in_menus && game.settings.music && self.cd_playing.is_none();
        match (fallback, self.music) {
            (true, None) => self.music = self.play("menyloop.wav", Params { volume: 0.7, looping: true, ..Default::default() }),
            (false, Some(v)) => {
                self.audio.stop(v);
                self.music = None;
            }
            _ => {}
        }
        // music volume, quieter under the in-race menus
        let paused = game.screen.race_paused();
        let v = MUSIC_VOLUME * self.mus * if paused { 0.4 } else { 1.0 };
        self.audio.with(|m| m.set_music_volume(v));
        if let Some(m) = self.music {
            self.audio.set(m, Params { volume: 0.7 * self.mus, looping: true, ..Default::default() });
        }
    }
}

/// REMASTER (#494): the engine sound that plays: the `EngineSound` setting in the Remaster mode, the game's own
/// (Classic) in the Classic mode.
fn effective_engine_sound(game: &Game) -> EngineSound {
    if game.settings.view.mode == RenderMode::Remaster {
        game.settings.engine_sound
    } else {
        EngineSound::Classic
    }
}
