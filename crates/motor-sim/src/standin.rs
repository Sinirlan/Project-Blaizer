//! RIVALS (#577 phase 7; a test bench, design, not RE): a stand-in for a strong player, to balance the Rivals field
//! against (`motorrace --stand-in`). Never in the game.
//!
//! The player who found Rivals too easy laps Atlantika in a Titan in 43.3 s (`Demos/ai-test.MDE`) with grip 6, where
//! the Hard AI's Titan has grip 10 and laps 46.4 s alone: the player drives better, not a better car. The AI's driver
//! cannot drive better by itself (it already drives at the practised limit, and more pace only spins), so the stand-in
//! gets the player's skill as grip:
//! - it is the human's slot under autopilot: the player's own car as the game builds it, on the grid slot the player
//!   starts from, with the rubber band reacting to it as it does to a player;
//! - its grip level is raised past the car file's by a skill, in levels (`CarParams::raise_grip`), and its speeds are
//!   practised alone on that car (`practice::practise_track` with `Bench::skill`), so it does not spin;
//! - its driver makes no mistakes, passes like the boldest Rival, defends now and then, and keeps to the main line
//!   (its table is the main line's).

use crate::ai::Temper;
use crate::racecraft::Character;
use crate::session::{AiStyle, Race};

/// The stand-in's driver: no mistakes, the boldest attacker, a middling defender, at the full pace.
pub fn character() -> Character {
    Character { pace: 1.0, aggression: 1.0, eagerness: 1.0, defence: 0.5, consistency: 1.0, composure: 1.0 }
}

/// Make `slot` (the human's: a race loaded with `player`) the stand-in: the AI drives it (`Race::autopilot`), its grip
/// is `skill` levels higher, its driver is `character` at the full speed of every level (a player is not slower on
/// Easy), on the main line. Call after `Race::set_ai_style`, which gives every car its own driver back.
pub fn seat(race: &mut Race, slot: usize, skill: f32) {
    race.autopilot = true;
    let r = &mut race.racers[slot];
    r.car.p.raise_grip(skill);
    let c = character();
    r.ai.set_temper(Temper { aggression: c.aggression, eagerness: c.eagerness });
    r.ai.set_style(AiStyle::Rivals, c);
    r.ai.set_headroom(1.0);
    // #617: and steady, whatever form the race's level gives its drivers
    r.ai.set_form(0.0);
    r.ai.route_force = Some(0);
}
