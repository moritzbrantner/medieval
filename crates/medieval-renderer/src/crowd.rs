//! The soldiers as they are seen: one man for every soldier core counts, who keeps his place, walks
//! at his own pace, closes the ranks, looks for an enemy, falls and stays lying.
//!
//! Core knows units, not men. It says where a unit stands, how many it has, whom it engages and
//! whether it has broken; who of them falls and who stabs whom is decided here and never read back.
//! Men stay near the places core's formation gives them (`RenderUnitInstance::soldier_centers_mm`),
//! which is also where they are picked and outlined. Everything runs on the battle's own clock, so a
//! paused battle stands still.

use std::collections::VecDeque;

use glam::Vec2;
use medieval_core::{
    BattleSide, CavalryChargeState, FlatBattlefield, RangedShotKind, TACTICAL_TICKS_PER_SECOND,
    TacticalBattleState, TacticalTerrain,
};

use crate::{
    BattleRenderSnapshot, RenderUnitInstance,
    figures::{Act, Clip, Clips, Figure, POSE_RATE},
};

mod draw;
mod grid;
mod wall;

pub(crate) use draw::{SoldierBatches, SoldierInstance, View};
use grid::Grid;
use wall::Wall;

/// Seconds a step of the crowd is long at most.
const STEP: f32 = 0.06;
/// A battle that has run on for longer than this unseen is drawn where it stands.
const UNSEEN: f32 = 4.0;
/// Seconds a body stays, and sinks at the end of them.
const LYING: f32 = 150.0;
pub(crate) const SINKING: f32 = 5.0;
const MOST_FALLEN: usize = 6_000;
/// Metres within which soldiers of enemy units see one another.
const ALERT: f32 = 16.0;
/// Metres a man strays from his place to fight.
const LEASH: f32 = 13.0;
/// Seconds one act passes into the next.
const FADE: f32 = 0.2;
/// Clips are not played faster than this; a man on such a march slides a little.
const FASTEST: f32 = 1.7;

/// A cheap stream of numbers in `[0, 1)`; nothing in core sees it.
#[derive(Clone, Copy, Debug)]
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1_u32 << 24) as f32
    }
}

/// What a man does and what he did just before.
#[derive(Clone, Copy, Debug)]
struct Doing {
    act: Act,
    seconds: f32,
    /// The pose he comes from, a row of the table, and how much longer it shows.
    from: f32,
    fade: f32,
}

impl Doing {
    fn new(act: Act, seconds: f32) -> Self {
        Self {
            act,
            seconds,
            from: 0.0,
            fade: 0.0,
        }
    }

    /// The table's row, between rows for the shader to blend.
    fn row(&self, clip: &Clip) -> f32 {
        let seconds = if clip.loops {
            self.seconds.rem_euclid(clip.seconds.max(0.01))
        } else {
            self.seconds.min(clip.seconds)
        };
        clip.row as f32 + seconds * POSE_RATE
    }

    fn over(&self, clip: &Clip) -> bool {
        self.seconds >= clip.seconds
    }

    fn turn_to(&mut self, clips: &Clips, figure: Figure, act: Act, seconds: f32) {
        *self = Self {
            act,
            seconds,
            from: self.row(clips.of(figure, self.act)),
            fade: FADE,
        };
    }
}

#[derive(Clone, Copy, Debug)]
struct Man {
    /// Metres along the battlefield's x and depth.
    at: Vec2,
    speed: Vec2,
    /// His front's angle from +z towards +x.
    heading: f32,
    doing: Doing,
    /// His own number: build, colour, pace and place in the rank.
    own: f32,
    /// The nearest enemy he knows of.
    foe: Option<Vec2>,
    /// Seconds until he strikes, shoots or cheers again.
    rest: f32,
    standing: bool,
    /// Metres above the ground, on a ladder.
    lift: f32,
}

impl Man {
    fn new(at: Vec2, heading: f32, dice: &mut Dice) -> Self {
        let own = dice.roll();
        Self {
            at,
            speed: Vec2::ZERO,
            heading: heading + (own - 0.5) * 0.2,
            doing: Doing::new(
                if own < 0.7 { Act::Idle } else { Act::Shift },
                dice.roll() * 6.0,
            ),
            own,
            foe: None,
            rest: dice.roll() * 1.5,
            standing: true,
            lift: 0.0,
        }
    }

    /// Another number of his own, for things that must not go together.
    fn other(&self, salt: f32) -> f32 {
        (self.own * salt * 97.31).fract()
    }
}

#[derive(Clone, Debug)]
struct Squad {
    id: String,
    figure: Figure,
    side: BattleSide,
    /// Where core has the unit now, how far it goes in a tick, and where it is drawn.
    core: Vec2,
    step: Vec2,
    anchor: Vec2,
    places: Vec<Vec2>,
    /// The farthest place from the anchor.
    reach: f32,
    men: Vec<Man>,
    routed: bool,
    charging: bool,
    /// Its front as core has it.
    facing: f32,
    marks: u32,
    /// The tick of its last volley.
    shot: Option<u64>,
    /// Enemy squads close by, by number.
    near: Vec<usize>,
    alert: bool,
    /// Core has it and an enemy unit in contact.
    contact: bool,
    /// Horsemen meet it: nobody rides through those.
    horsemen: bool,
}

impl Squad {
    fn velocity(&self) -> Vec2 {
        self.step * TACTICAL_TICKS_PER_SECOND as f32
    }
}

#[derive(Clone, Copy, Debug)]
struct Fallen {
    at: Vec2,
    heading: f32,
    figure: Figure,
    side: BattleSide,
    doing: Doing,
    own: f32,
    age: f32,
}

/// Something in the way of men on foot: an engine they push or serve.
#[derive(Clone, Copy, Debug)]
struct Block {
    at: Vec2,
    half: Vec2,
}

#[derive(Clone, Copy, Debug)]
struct Post {
    at: Vec2,
    side: BattleSide,
}

#[derive(Debug)]
pub(crate) struct Crowd {
    clips: Clips,
    squads: Vec<Squad>,
    fallen: VecDeque<Fallen>,
    ground: Option<(FlatBattlefield, TacticalTerrain)>,
    tick: u64,
    share: f32,
    seconds: f32,
    frame: usize,
    dice: Dice,
    posts: Vec<Post>,
    grid: Grid,
    /// Men struck in the last step, by their number among the posts.
    struck: Vec<u32>,
}

impl Crowd {
    pub(crate) fn new(clips: Clips) -> Self {
        Self {
            clips,
            squads: Vec::new(),
            fallen: VecDeque::new(),
            ground: None,
            tick: 0,
            share: 0.0,
            seconds: 0.0,
            frame: 0,
            dice: Dice(0x2545_f491),
            posts: Vec::new(),
            grid: Grid::default(),
            struck: Vec::new(),
        }
    }

    /// Living men, those of them mounted, and the fallen that still lie there.
    pub(crate) fn count(&self) -> [u32; 3] {
        let men = |mounted: bool| {
            self.squads
                .iter()
                .filter(|squad| !mounted || squad.figure.mounted())
                .map(|squad| squad.men.len() as u32)
                .sum()
        };
        [men(false), men(true), self.fallen.len() as u32]
    }

    /// Takes the battle as it is now; `seconds` is the clock of a battle that does not run.
    pub(crate) fn advance(&mut self, snapshot: &BattleRenderSnapshot, seconds: f32) {
        let elapsed = (seconds - self.seconds).clamp(0.0, 0.1);
        self.seconds = seconds;
        self.frame = self.frame.wrapping_add(1);
        let ground = (snapshot.battlefield, snapshot.terrain);
        if self.ground != Some(ground) || snapshot.tick < self.tick {
            self.squads.clear();
            self.fallen.clear();
            self.ground = Some(ground);
            (self.tick, self.share) = (snapshot.tick, snapshot.tick_share);
        }
        let ticks = snapshot.tick - self.tick;
        let since = if snapshot.battle_state == TacticalBattleState::Running {
            let ticks = ticks as f32 + snapshot.tick_share - self.share;
            (ticks / TACTICAL_TICKS_PER_SECOND as f32).max(0.0)
        } else {
            elapsed
        };
        (self.tick, self.share) = (snapshot.tick, snapshot.tick_share);
        self.muster(snapshot, ticks);
        if since > UNSEEN {
            for squad in &mut self.squads {
                for (man, place) in squad.men.iter_mut().zip(&squad.places) {
                    man.at = squad.anchor + *place;
                    man.speed = Vec2::ZERO;
                }
            }
        }
        let wall = Wall::of(snapshot);
        let blocks: Vec<_> = snapshot
            .siege_engines
            .iter()
            .map(|engine| Block {
                at: Vec2::new(
                    (engine.position.x_mm as f32 - crate::scenery::ENGINE_CREW_OFFSET_MM) / 1_000.0,
                    engine.position.y_mm as f32 / 1_000.0,
                ),
                half: match engine.kind {
                    medieval_core::SiegeEngineKind::BatteringRam => Vec2::new(3.0, 1.75),
                    medieval_core::SiegeEngineKind::Catapult => Vec2::new(4.3, 2.2),
                },
            })
            .collect();
        let won = match snapshot.battle_state {
            TacticalBattleState::Finished { winner, .. } => winner,
            _ => None,
        };
        let steps = (since / STEP).ceil().clamp(0.0, 40.0);
        for _ in 0..steps as usize {
            self.step((since / steps).min(STEP * 2.0), wall.as_ref(), &blocks, won);
        }
    }

    /// Fits the squads to core's units: new ones, lost ones, fewer men, other places.
    fn muster(&mut self, snapshot: &BattleRenderSnapshot, ticks: u64) {
        let mut before: Vec<Option<Squad>> = std::mem::take(&mut self.squads)
            .into_iter()
            .map(Some)
            .collect();
        for (number, unit) in snapshot.units.iter().enumerate() {
            let is = |squad: &Option<Squad>| squad.as_ref().is_some_and(|s| s.id == unit.unit_id);
            let known = before
                .get(number)
                .is_some_and(is)
                .then_some(number)
                .or_else(|| before.iter().position(is))
                .and_then(|number| before[number].take())
                // More men than there were: another battle, or one gone back to.
                .filter(|squad| squad.men.len() >= unit.soldier_centers_mm.len());
            let squad = match known {
                Some(mut squad) => {
                    self.report(&mut squad, unit, snapshot, ticks);
                    squad
                }
                None => self.enlist(unit),
            };
            self.squads.push(squad);
        }
        let span = Vec2::new(
            snapshot.battlefield.width_mm as f32,
            snapshot.battlefield.depth_mm as f32,
        ) / 1_000.0;
        for squad in before.into_iter().flatten() {
            // A unit core no longer has left over the edge or died to the last man.
            let inside = squad.anchor.min(span - squad.anchor).min_element();
            if inside > squad.reach.max(4.0) || squad.contact {
                for man in &squad.men {
                    fall(&mut self.fallen, &mut self.dice, &self.clips, &squad, man);
                }
            }
        }
        for number in 0..self.squads.len() {
            let mut near = std::mem::take(&mut self.squads[number].near);
            near.clear();
            let squad = &self.squads[number];
            let (mut alert, mut contact, mut horsemen) = (false, false, false);
            for (other, enemy) in self.squads.iter().enumerate() {
                if enemy.side == squad.side {
                    continue;
                }
                let distance = enemy.anchor.distance(squad.anchor);
                let room = distance - enemy.reach - squad.reach;
                alert |= room < ALERT;
                if room < 3.0 && near.len() < 6 {
                    near.push(other);
                    horsemen |= enemy.figure.mounted();
                }
                contact |= distance < 2.6 && !enemy.routed;
            }
            let squad = &mut self.squads[number];
            (squad.near, squad.alert, squad.contact) = (near, alert, contact);
            squad.horsemen = horsemen;
        }
    }

    fn enlist(&mut self, unit: &RenderUnitInstance) -> Squad {
        let figure = Figure::of(unit.unit_kind);
        let core = Vec2::new(unit.position.x_mm as f32, unit.position.y_mm as f32) / 1_000.0;
        let mut squad = Squad {
            id: unit.unit_id.clone(),
            figure,
            side: unit.side,
            core,
            step: Vec2::ZERO,
            anchor: core,
            places: Vec::new(),
            reach: 0.0,
            men: Vec::new(),
            routed: false,
            charging: false,
            facing: 0.0,
            marks: 0,
            shot: None,
            near: Vec::new(),
            alert: false,
            contact: false,
            horsemen: false,
        };
        describe(&mut squad, unit);
        squad.men = squad
            .places
            .iter()
            .map(|place| Man::new(core + *place, squad.facing, &mut self.dice))
            .collect();
        squad
    }

    fn report(
        &mut self,
        squad: &mut Squad,
        unit: &RenderUnitInstance,
        snapshot: &BattleRenderSnapshot,
        ticks: u64,
    ) {
        let core = Vec2::new(unit.position.x_mm as f32, unit.position.y_mm as f32) / 1_000.0;
        let moved = core - squad.core;
        if ticks > 0 {
            squad.step = moved / ticks as f32;
        }
        // Set down elsewhere, as in deployment: its men are there at once.
        if moved.length() > 0.001 && (ticks == 0 || squad.step.length() > 2.5) {
            squad.step = Vec2::ZERO;
            for man in &mut squad.men {
                man.at += moved;
            }
        }
        squad.core = core;
        // Core's last tick is shown while the next one runs.
        squad.anchor = core - squad.step * (1.0 - snapshot.tick_share);
        describe(squad, unit);
        let volley = snapshot.ranged_shots.iter().find(|shot| {
            shot.kind == RangedShotKind::Volley
                && shot.side == unit.side
                && shot.from == unit.position
        });
        if let Some(shot) = volley {
            squad.shot = Some(shot.tick);
        }
        if squad
            .shot
            .is_some_and(|tick| snapshot.tick > tick + u64::from(TACTICAL_TICKS_PER_SECOND) * 3 / 2)
        {
            squad.shot = None;
        }
        while squad.men.len() > squad.places.len() {
            // Those at the enemy fall first; arrows take anybody.
            let score = |man: &Man, luck: f32| match man.foe {
                Some(foe) if foe.distance(man.at) < 6.0 => foe.distance(man.at) + luck,
                _ => 6.0 + luck * 4.0,
            };
            let mut worst = (0, f32::INFINITY);
            for (number, man) in squad.men.iter().enumerate() {
                let risk = score(man, self.dice.roll() * 1.6);
                if risk < worst.1 {
                    worst = (number, risk);
                }
            }
            let man = squad.men[worst.0];
            fall(&mut self.fallen, &mut self.dice, &self.clips, squad, &man);
            let files = files(&squad.places);
            close_ranks(&mut squad.men, worst.0, files);
        }
    }

    fn step(&mut self, dt: f32, wall: Option<&Wall>, blocks: &[Block], winner: Option<BattleSide>) {
        self.posts.clear();
        for squad in &self.squads {
            self.posts.extend(squad.men.iter().map(|man| Post {
                at: man.at,
                side: squad.side,
            }));
        }
        let field = self.ground.map_or(Vec2::splat(100.0), |(field, _)| {
            Vec2::new(field.width_mm as f32, field.depth_mm as f32) / 1_000.0
        });
        self.grid.fill(field, self.posts.iter().map(|post| post.at));
        self.answer_blows();

        // Where each squad's men begin among the posts.
        let mut first = Vec::with_capacity(self.squads.len());
        let mut count = 0;
        for squad in &self.squads {
            first.push(count);
            count += squad.men.len();
        }
        let mut squads = std::mem::take(&mut self.squads);
        for number in 0..squads.len() {
            let enemies: Vec<_> = squads[number]
                .near
                .iter()
                .map(|&enemy| first[enemy]..first[enemy] + squads[enemy].men.len())
                .collect();
            let squad = &mut squads[number];
            let mut men = std::mem::take(&mut squad.men);
            for (index, man) in men.iter_mut().enumerate() {
                self.move_man(
                    man,
                    squad,
                    [index, first[number] + index],
                    &enemies,
                    dt,
                    wall,
                    blocks,
                );
                self.act(man, squad, dt, winner);
            }
            squad.men = men;
        }
        self.squads = squads;
        for body in &mut self.fallen {
            body.age += dt;
            body.doing.seconds += dt;
            body.doing.fade = (body.doing.fade - dt).max(0.0);
        }
        while self
            .fallen
            .front()
            .is_some_and(|body| body.age > LYING || self.fallen.len() > MOST_FALLEN)
        {
            self.fallen.pop_front();
        }
    }

    /// Men struck in the last step flinch, unless they are at something themselves.
    fn answer_blows(&mut self) {
        let mut struck = std::mem::take(&mut self.struck);
        struck.sort_unstable();
        struck.dedup();
        let mut struck_now = struck.iter().map(|&number| number as usize).peekable();
        let mut first = 0;
        for squad in &mut self.squads {
            while let Some(number) = struck_now.next_if(|&number| number < first + squad.men.len())
            {
                let man = &mut squad.men[number - first];
                let calm = !matches!(man.doing.act, Act::Attack | Act::Attack2 | Act::Hit);
                if calm || self.dice.roll() < 0.3 {
                    man.doing.turn_to(&self.clips, squad.figure, Act::Hit, 0.0);
                    man.rest = man.rest.max(0.3);
                }
            }
            first += squad.men.len();
        }
        struck.clear();
        self.struck = struck;
    }

    #[allow(clippy::too_many_arguments)]
    fn move_man(
        &mut self,
        man: &mut Man,
        squad: &Squad,
        [index, post]: [usize; 2],
        enemies: &[std::ops::Range<usize>],
        dt: f32,
        wall: Option<&Wall>,
        blocks: &[Block],
    ) {
        let mounted = squad.figure.mounted();
        let from = man.at;
        let march = squad.velocity();
        let marching = march.length();
        let stray = if squad.routed { 4.5 } else { 0.22 };
        let place = squad.anchor
            + squad.places[index]
            + Vec2::new(man.other(1.0) - 0.5, man.other(3.0) - 0.5) * stray;
        let mut goal = place;
        let mut lead = march;
        let mut haste = 1.8 + marching * 0.5;

        // The nearest enemy, looked for now and then.
        if enemies.is_empty() {
            man.foe = None;
        } else if (self.frame + index).is_multiple_of(6) || man.foe.is_none() {
            man.foe = enemies
                .iter()
                .flat_map(|range| &self.posts[range.clone()])
                .map(|enemy| (enemy.at.distance_squared(man.at), enemy.at))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|(distance, _)| *distance < 14.0 * 14.0)
                .map(|(_, at)| at);
        }
        let touch = if mounted { 2.3 } else { 1.45 };
        let mut fighting = false;
        if let Some(foe) = man
            .foe
            .filter(|_| !squad.routed && (!squad.charging || squad.horsemen))
        {
            let away = man.at - foe;
            let distance = away.length();
            // Men follow their unit when it leaves.
            let leaving = marching > 0.5 && march.dot(away) > 0.0;
            let far = place.distance(man.at) > LEASH;
            // The faster he comes, the sooner he reins in.
            let sees = touch + 1.2 + man.speed.length() * 0.22;
            if distance < sees && !leaving && !far {
                fighting = true;
                lead = Vec2::ZERO;
                haste = 1.5;
                let ahead = foe + away.normalize_or(Vec2::X) * touch;
                goal = if ahead.distance(man.at) > 0.3 {
                    ahead
                } else {
                    man.at
                };
            } else if squad.contact && squad.figure != Figure::Archer && !far {
                // Behind the first ranks: up to where there is somebody to fight.
                lead = Vec2::ZERO;
                haste = 1.7;
                goal = foe;
            }
        }
        for block in blocks {
            let aside = goal - block.at;
            if aside.x.abs() < block.half.x && aside.y.abs() < block.half.y {
                let side = if aside.y == 0.0 {
                    man.own - 0.5
                } else {
                    aside.y
                };
                goal.y = block.at.y + (block.half.y + 0.3 * man.own).copysign(side);
            }
        }
        man.lift = 0.0;
        let mut climbing = false;
        if let Some(wall) = wall {
            let (way, opening) = wall.way(man.at, goal, man.other(5.0));
            if way != goal || opening.is_some() {
                goal = way;
                lead = Vec2::ZERO;
                haste = 3.0 + marching * 1.6;
            }
            if let Some(height) = opening.and_then(|opening| opening.height) {
                climbing = true;
                haste = 2.4;
                let [near, far] = wall.faces;
                let across = ((man.at.x - near + 0.7) / (far - near + 1.4)).clamp(0.0, 1.0);
                man.lift = height * (across.min(1.0 - across) * 3.2).min(1.0);
            }
        }

        let to = goal - man.at;
        let far = to.length();
        let resting = if man.standing { 0.45 } else { 0.12 };
        let mut want = lead + (to * 2.4).clamp_length_max(haste);
        man.standing = lead.length() < 0.2 && far < resting;
        if man.standing {
            want = Vec2::ZERO;
        }
        let through = squad.charging && !squad.horsemen;
        let close = man.foe.is_some_and(|foe| foe.distance(man.at) < 12.0);
        if close && !squad.routed && !through && !climbing {
            // Nobody walks through anybody, and two in one spot step apart. A horse is twice as
            // long as it is wide.
            let room = if mounted { 1.25 } else { 0.92 };
            let long = Vec2::new(man.heading.sin(), man.heading.cos());
            let ahead = want.normalize_or_zero();
            let mut push = Vec2::ZERO;
            let mut blocked = false;
            self.grid.around(man.at, |other| {
                let mut gap = man.at - self.posts[other].at;
                if mounted {
                    gap -= long * gap.dot(long) * 0.5;
                }
                let distance = gap.length();
                if other == post || distance > room {
                    return;
                }
                blocked |= -gap.dot(ahead) > 0.4 * distance;
                let apart = if distance > 0.01 {
                    gap / distance
                } else {
                    Vec2::from_angle(man.own * std::f32::consts::TAU)
                };
                push += apart * (room - distance);
            });
            if blocked && marching > 1.0 {
                want *= 0.15;
            } else if blocked {
                // Around, always on his own side.
                let turn = if man.own < 0.5 { 1.2_f32 } else { -1.2 };
                want = Vec2::from_angle(turn).rotate(want) * 0.35;
            }
            man.at += push.clamp_length_max(0.5) * (2.5 * dt).min(0.5);
        }
        let grip = if fighting {
            9.0
        } else if mounted {
            2.6
        } else {
            4.0 + 4.0 * man.own
        };
        man.speed = man.speed.lerp(want, 1.0 - (-grip * dt).exp());
        if man.standing && man.speed.length() < 0.1 {
            man.speed = Vec2::ZERO;
        }
        man.at += man.speed * dt;
        if let Some(wall) = wall {
            man.at = wall.stop(from, man.at);
        }

        let walking = man.speed.length() > 0.55;
        let front = match man.foe {
            Some(foe) if fighting && foe != man.at => angle(foe - man.at),
            _ if climbing => angle(Vec2::X * (goal.x - man.at.x)),
            _ if walking => angle(man.speed),
            Some(foe) if squad.contact && foe != man.at => angle(foe - man.at),
            _ => squad.facing + (man.other(7.0) - 0.5) * 0.24,
        };
        let turn = (front - man.heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        let fastest = if mounted { 2.4 } else { 5.5 } * dt;
        man.heading += (turn * (1.0 - (-9.0 * dt).exp())).clamp(-fastest, fastest);

        if climbing && man.lift > 0.3 {
            if man.doing.act != Act::Climb {
                man.doing
                    .turn_to(&self.clips, squad.figure, Act::Climb, man.own);
            }
        } else if squad.charging
            && mounted
            && man.speed.length() > 4.0
            && self.dice.roll() < 4.0 * dt
        {
            // Horses ride men down on their way.
            self.strike(man.at, squad.side, 1.6);
        }
    }

    /// Strikes the nearest enemy within `reach`.
    fn strike(&mut self, at: Vec2, side: BattleSide, reach: f32) {
        let mut nearest = (reach, None);
        self.grid.around(at, |other| {
            let post = self.posts[other];
            let distance = post.at.distance(at);
            if post.side != side && distance < nearest.0 {
                nearest = (distance, Some(other as u32));
            }
        });
        self.struck.extend(nearest.1);
    }

    /// Chooses what he does from how he moves and what his squad is at, and goes on with it.
    fn act(&mut self, man: &mut Man, squad: &Squad, dt: f32, winner: Option<BattleSide>) {
        let figure = squad.figure;
        let mounted = figure.mounted();
        let pace = man.speed.length();
        let clip = *self.clips.of(figure, man.doing.act);
        let before = man.doing.seconds;
        let rate = if clip.speed > 0.0 {
            (pace / clip.speed).clamp(0.5, FASTEST)
        } else {
            0.88 + 0.24 * man.own
        };
        man.doing.seconds += dt * rate;
        man.doing.fade = (man.doing.fade - dt).max(0.0);
        man.rest -= dt;

        let striking = matches!(man.doing.act, Act::Attack | Act::Attack2);
        if striking && before < clip.strike && man.doing.seconds >= clip.strike {
            self.strike(man.at, squad.side, if mounted { 3.4 } else { 2.4 });
        }
        let once = striking || matches!(man.doing.act, Act::Hit | Act::Shoot);
        if once && !man.doing.over(&clip) && pace < 2.2 {
            return;
        }
        if man.doing.act == Act::Climb && man.lift > 0.3 {
            return;
        }
        let now = man.doing.act;
        let moving = pace > if gait(now) { 0.3 } else { 0.55 };
        let shooting = squad.shot.is_some() && !squad.routed;
        let next = if moving {
            if squad.routed {
                Act::Rout
            } else if mounted {
                // A little slower before he falls back into the slower gait.
                let keeps = |act: Act| if now == act { 0.85 } else { 1.0 };
                match pace {
                    p if squad.charging && p > 4.0 => Act::Charge,
                    p if p > 6.8 * keeps(Act::Run) => Act::Run,
                    p if p > 4.4 * keeps(Act::Canter) => Act::Canter,
                    p if p > 2.4 * keeps(Act::Trot) => Act::Trot,
                    _ => Act::Walk,
                }
            } else if pace > if now == Act::Run { 1.9 } else { 2.4 } {
                Act::Run
            } else {
                Act::Walk
            }
        } else if man.rest <= 0.0
            && man.foe.is_some_and(|foe| {
                !squad.routed && foe.distance(man.at) < if mounted { 3.2 } else { 2.0 }
            })
        {
            man.rest = 0.9 + 2.0 * self.dice.roll();
            if self.dice.roll() < 0.6 {
                Act::Attack
            } else {
                Act::Attack2
            }
        } else if shooting && man.rest <= 0.0 {
            man.rest = 2.2 + 1.4 * self.dice.roll();
            Act::Shoot
        } else if winner == Some(squad.side) {
            if man.rest <= 0.0 {
                man.rest = 1.5 + 4.0 * self.dice.roll();
                if now == Act::Cheer {
                    Act::Idle
                } else {
                    Act::Cheer
                }
            } else if matches!(now, Act::Cheer | Act::Idle) {
                now
            } else {
                Act::Idle
            }
        } else if (squad.alert && !squad.routed) || shooting {
            Act::Ready
        } else if matches!(now, Act::Idle | Act::Shift) {
            if man.rest > 0.0 {
                now
            } else {
                man.rest = 5.0 + 9.0 * self.dice.roll();
                if self.dice.roll() < 0.7 {
                    Act::Idle
                } else {
                    Act::Shift
                }
            }
        } else {
            Act::Idle
        };
        if next == now && !once {
            return;
        }
        let start = match next {
            Act::Attack | Act::Attack2 | Act::Shoot | Act::Hit => 0.0,
            // From one gait into the next with the same foot; else wherever he likes.
            _ if gait(next) && gait(now) => {
                (man.doing.seconds / clip.seconds.max(0.01)).fract()
                    * self.clips.of(figure, next).seconds
            }
            _ => self.dice.roll() * self.clips.of(figure, next).seconds,
        };
        man.doing.turn_to(&self.clips, figure, next, start);
    }
}

const fn gait(act: Act) -> bool {
    matches!(
        act,
        Act::Walk | Act::Trot | Act::Canter | Act::Run | Act::Charge | Act::Rout
    )
}

fn angle(direction: Vec2) -> f32 {
    direction.x.atan2(direction.y)
}

/// What core says of the unit besides its position and number.
fn describe(squad: &mut Squad, unit: &RenderUnitInstance) {
    squad.routed = unit.routed;
    squad.charging = matches!(
        unit.charge_state,
        Some(CavalryChargeState::Approaching { .. } | CavalryChargeState::Charging { .. })
    );
    let ahead = match unit.facing {
        Some(facing) => {
            let [x, y] = facing.direction();
            Vec2::new(x as f32, y as f32)
        }
        None => match unit.side {
            BattleSide::Attacker => Vec2::X,
            BattleSide::Defender => Vec2::NEG_X,
        },
    };
    squad.facing = angle(ahead);
    squad.marks =
        u32::from(unit.selected) | u32::from(unit.order_preview) << 1 | u32::from(unit.routed) << 2;
    let [x, z] = [unit.position.x_mm as f32, unit.position.y_mm as f32];
    squad.places.clear();
    squad.places.extend(
        unit.soldier_centers_mm
            .iter()
            .map(|center| Vec2::new(center[0] - x, center[2] - z) / 1_000.0),
    );
    squad.reach = squad
        .places
        .iter()
        .map(|place| place.length())
        .fold(0.0, f32::max);
}

/// How many stand side by side in the first rank.
fn files(places: &[Vec2]) -> usize {
    let Some(first) = places.first() else {
        return 1;
    };
    places
        .iter()
        .take_while(|place| (place.y - first.y).abs() < 0.1)
        .count()
        .max(1)
}

/// Takes a man out of the ranks: those behind him step up, and the last man fills the last gap.
fn close_ranks(men: &mut Vec<Man>, hole: usize, files: usize) {
    let mut hole = hole;
    while hole + files < men.len() {
        men[hole] = men[hole + files];
        hole += files;
    }
    men.swap_remove(hole);
}

fn fall(fallen: &mut VecDeque<Fallen>, dice: &mut Dice, clips: &Clips, squad: &Squad, man: &Man) {
    let act = match (dice.roll() * 4.0) as u32 {
        0 => Act::Death,
        1 => Act::Death2,
        2 => Act::Death3,
        _ => Act::Death4,
    };
    let mut doing = man.doing;
    doing.turn_to(clips, squad.figure, act, 0.0);
    fallen.push_back(Fallen {
        at: man.at,
        heading: man.heading,
        figure: squad.figure,
        side: squad.side,
        doing,
        own: man.own,
        age: dice.roll() * 0.3,
    });
}

#[cfg(test)]
mod tests;
