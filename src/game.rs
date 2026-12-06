//! The game's rules and state machine: what the monster is doing, what the player may do, and
//! how training, battles, evolution and retirement play out. No Windows code: the shell in
//! main.rs feeds it the time and the player's input, and carries out the `Event`s it returns.

use crate::monster::*;
use crate::pet::*;
use crate::sprites::*;

pub const CMD_FEED: i32 = 1;
pub const CMD_PLAY: i32 = 2;
pub const CMD_CLEAN: i32 = 3;
pub const CMD_SLEEP: i32 = 4;
pub const CMD_QUIT: i32 = 5;
pub const CMD_RESET: i32 = 6;
pub const CMD_BATTLE: i32 = 7;
pub const CMD_GUIDE: i32 = 8;
pub const CMD_HALL: i32 = 9;
pub const CMD_RETIRE: i32 = 10;
pub const CMD_FENCE: i32 = 11; // put up or take down the fence post (the shell's; no rules involved)
pub const CMD_TRAIN: i32 = 20; // + drill index
pub const CMD_LAST: i32 = CMD_TRAIN + Drill::ALL.len() as i32 - 1;

/// Gaps longer than this (PC asleep, clock jump) are handled as time away instead of replayed.
pub const CATCH_UP_LIMIT: u64 = 120;
/// Running a drill turns around this often.
const LAP_SECS: u32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Idle,
    Walk,
    Eat,
    Joy,
    Train(Drill),
    Show(Sprite), // react with an icon for a moment
    Battle,
}

/// Things the shell has to do in the world on the game's behalf.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event {
    /// Jump with this velocity (in 100%-DPI pixels per tick), if standing.
    Hop(f32),
    /// Drop a poop where it stands; the shell records where it landed in `pet.poops`.
    Poop,
    /// Every poop is gone; remove their windows.
    PoopsCleared,
    /// A battle began: bring on the opponent.
    BattleStarted,
    /// The battle is over: send the opponent away.
    BattleOver,
    /// Its lifespan is up: say goodbye, enshrine it, then call `Game::retire`.
    Retire,
    Save,
}

/// Who it's up against.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Foe {
    Wild,
    /// The rank's champion, with its title ("the Gatekeeper"): win to move up.
    Title(&'static str),
    /// A retired monster of this generation, back for a rematch.
    Rival(u32),
}

pub struct Battle {
    pub me: Fighter,
    pub foe: Fighter,
    pub kind: Foe,
    pub my_turn: bool,
    step_t: u32,
    pub turns: u32,
    pub result: Option<bool>, // Some(won) once decided; shown for a moment before it's booked
    end_t: u32,
    pub lunge: (u32, u32), // ticks left for (me, foe)
    pub flash: (u32, u32),
}

impl Battle {
    pub fn new(me: Fighter, foe: Fighter) -> Battle {
        Battle {
            my_turn: strikes_first(&me, &foe),
            me,
            foe,
            kind: Foe::Wild,
            step_t: 6,
            turns: 0,
            result: None,
            end_t: 0,
            lunge: (0, 0),
            flash: (0, 0),
        }
    }

    /// One blow: whoever's turn it is attacks, then the turn passes; the result is decided once
    /// someone drops or the turns run out.
    pub fn exchange(&mut self, rng: &mut Rng) -> Hit {
        self.turns += 1;
        let hit = if self.my_turn {
            self.lunge.0 = 3;
            strike(&self.me, &mut self.foe, rng)
        } else {
            self.lunge.1 = 3;
            strike(&self.foe, &mut self.me, rng)
        };
        if let Hit::Hit(_) | Hit::Crit(_) = hit {
            let flash = if self.my_turn { &mut self.flash.1 } else { &mut self.flash.0 };
            *flash = if matches!(hit, Hit::Crit(_)) { 6 } else { 3 };
        }
        self.my_turn = !self.my_turn;
        if let Some(won) = outcome(&self.me, &self.foe, self.turns) {
            self.result = Some(won);
            self.end_t = 25;
        }
        hit
    }
}

pub struct Game {
    pub pet: Pet,
    pub act: Act,
    pub act_t: u32, // animation frames left of what it's doing; seconds left, for a drill
    pub dir: i32,
    pub battle: Option<Battle>,
    /// A meal or play session in progress, and the seconds it has left.
    pub care: Option<(Care, u64)>,
    pub news: String, // last training / battle result, shown in the menu
    pub retiring: bool,
    pub evo_flash: u32,
    /// Retired monsters that may come back for a rematch; the shell fills this from the Hall of Fame.
    pub rivals: Vec<Rival>,
    dozed_while_away: bool, // it nodded off because you left; it wakes when you're back
    /// You weren't here as of the last second (away, or the app or PC wasn't running).
    was_away: bool,
    rng: Rng,
}

impl Game {
    pub fn new(pet: Pet, seed: u64) -> Game {
        let mut g = Game {
            pet,
            act: Act::Idle,
            act_t: 20,
            dir: -1,
            battle: None,
            care: None,
            news: String::new(),
            retiring: false,
            evo_flash: 0,
            rivals: Vec::new(),
            dozed_while_away: false,
            was_away: true, // the app is just starting, so you're arriving
            rng: Rng(seed | 1),
        };
        g.greet(); // it may have waited for you while the app was closed
        g
    }

    /// If the pet just used its grace period, tell the player.
    fn greet(&mut self) {
        if std::mem::take(&mut self.pet.came_back) {
            self.news = format!("{} waited for you to come back. It doesn't have long left, so make its last days count.", self.pet.species.info().name);
        }
    }

    fn set_act(&mut self, act: Act, ticks: u32) {
        self.act = act;
        self.act_t = ticks;
    }

    fn training(&self) -> bool {
        matches!(self.act, Act::Train(_))
    }

    /// In the middle of something that has to finish first.
    pub fn in_scene(&self) -> bool {
        self.battle.is_some() || self.training() || self.retiring
    }

    /// The single source of truth for what the player may do right now. The menu greys out
    /// whatever this rejects, and `command` and `clean_one` refuse it.
    pub fn allowed(&self, cmd: i32) -> bool {
        let p = &self.pet;
        let scene = self.in_scene();
        let free = !p.asleep && p.stage() != Stage::Egg && !scene;
        match cmd {
            // Another of the same is greyed out until it's done; switching to the other ends it.
            CMD_FEED => free && !matches!(self.care, Some((Care::Meal, _))),
            CMD_PLAY => free && !matches!(self.care, Some((Care::Play, _))),
            CMD_TRAIN..=CMD_LAST => free,
            CMD_BATTLE => free && p.stage() >= Stage::InTraining,
            // A drill takes a while, and it doesn't need you out of the way to clean up.
            CMD_CLEAN => !p.poops.is_empty() && self.battle.is_none() && !self.retiring,
            CMD_SLEEP => p.stage() != Stage::Egg && !scene,
            CMD_RETIRE => !scene && p.stage() >= Stage::Rookie,
            CMD_RESET => !scene,
            CMD_GUIDE | CMD_HALL | CMD_QUIT | CMD_FENCE => true,
            _ => false,
        }
    }

    // ------------------------------------------------------------------ time

    /// Moves the game from clock time `last` to `now`. A short gap is replayed second by second;
    /// a long one (PC asleep, clock jumped) counts as time away; a clock that went backwards is
    /// no time at all.
    pub fn advance(&mut self, last: u64, now: u64, standing: bool, you: Presence) -> Vec<Event> {
        let gap = now.saturating_sub(last);
        if gap > CATCH_UP_LIMIT {
            let before = self.news.clone();
            let mut ev = Vec::new();
            // It finished what it was doing while you were gone.
            self.finish_care();
            if let Act::Train(d) = self.act {
                self.finish_training(d, last, &mut ev);
            }
            self.pet.catch_up(gap);
            self.pet.review_day(now); // credit the days away first...
            self.pet.welcome_back(last, now); // ...then see whether it still needed to wait
            self.was_away = true;
            ev.extend(self.second(now, standing, you));
            let happened = if self.news != before { std::mem::take(&mut self.news) } else { String::new() };
            self.greet();
            // Keep anything else that happened on return (e.g. it evolved) alongside the greeting.
            if !happened.is_empty() {
                self.news = if self.news.is_empty() { happened } else { format!("{} {happened}", self.news) };
            }
            return ev;
        }
        (1..=gap).flat_map(|s| self.second(last + s, standing, you)).collect()
    }

    /// Once per second of clock time. `standing` says it's on the ground and not being held,
    /// which evolving, retiring and pooping wait for. `you` says whether you're at the computer:
    /// while you're away it dozes off, its needs drift gently, and it saves its poop for when
    /// you're back; only while you're here does a call for attention count towards a mistake.
    pub fn second(&mut self, now: u64, standing: bool, you: Presence) -> Vec<Event> {
        let mut ev = Vec::new();
        let away = you == Presence::Away;
        if std::mem::replace(&mut self.was_away, away) && !away && self.pet.next_poop != 0 {
            // Just back: give it (and you) a moment before it goes.
            self.pet.next_poop = self.pet.next_poop.max(now + SETTLE_SECS);
        }
        if let Some(next) = self.due_evolution(now, standing) {
            self.evolve(next, now, &mut ev);
        }
        self.pet.review_day(now);
        if self.pet.life_left_at(now) == 0 && !self.retiring && self.battle.is_none() && !self.training() && standing {
            self.retiring = true;
            ev.push(Event::Retire);
        }
        let busy = self.battle.is_some() || self.training() || self.care.is_some();
        if away && !busy && !self.pet.asleep && self.pet.stage() != Stage::Egg {
            self.pet.sleep_at(now);
            self.dozed_while_away = true;
            self.set_act(Act::Idle, 20);
        } else if !away && std::mem::take(&mut self.dozed_while_away) && self.pet.asleep {
            self.pet.asleep = false; // you're back
            self.set_act(Act::Joy, 15);
        }
        match self.pet.live_second(now, !busy, you) {
            Sleep::Woke => self.set_act(Act::Joy, 15),
            // Reactions don't tick while asleep, so drop any pending one or it sticks.
            Sleep::FellAsleep => self.set_act(Act::Idle, 20),
            Sleep::Unchanged => {}
        }
        if let Some((care, left)) = self.care {
            let more = self.pet.tend(care, 1);
            self.care = (more && left > 1).then_some((care, left - 1));
            if care == Care::Play && self.rng.below(15) == 0 {
                ev.push(Event::Hop(10.0));
            }
        }
        if let Act::Train(d) = self.act {
            self.act_t = self.act_t.saturating_sub(1);
            if self.act_t == 0 {
                self.finish_training(d, now, &mut ev);
            } else if d == Drill::Run && self.act_t % LAP_SECS == 0 {
                self.dir = -self.dir;
            }
        }
        if self.pet.poop_due_at(now) && standing && !away && self.battle.is_none() {
            if self.pet.poops.len() >= MAX_POOPS {
                // Nowhere left to go: it holds on and calls for you to clean up. Left too long,
                // it can't wait any more, and that's on you. Asleep, it just holds on.
                if you == Presence::Here && !self.pet.asleep {
                    self.pet.pile_for += 1;
                }
                if self.pet.pile_for >= CALL_SECS {
                    self.pet.next_poop = 0;
                    self.pet.pile_for = 0;
                    self.pet.mistake();
                    self.pet.happy = (self.pet.happy - 10.0).max(0.0);
                }
            } else {
                self.pet.next_poop = 0;
                self.pet.pile_for = 0;
                ev.push(Event::Poop);
                let reacting = matches!(self.act, Act::Joy | Act::Show(_) | Act::Eat);
                if !self.pet.asleep && !self.training() && !reacting {
                    self.set_act(Act::Walk, 30); // wander away from it
                }
            }
        }
        ev
    }

    fn due_evolution(&self, now: u64, standing: bool) -> Option<Species> {
        let dur = self.pet.stage().duration()?;
        let busy = self.battle.is_some() || self.training() || !standing;
        if now < self.pet.stage_since.saturating_add(dur) || self.pet.life_left_at(now) == 0 || busy {
            return None;
        }
        evolution(self.pet.species, &self.pet.stats, self.pet.mistakes, self.pet.wins)
    }

    fn evolve(&mut self, next: Species, now: u64, ev: &mut Vec<Event>) {
        let from = self.pet.species.info().name;
        self.pet.species = next;
        self.pet.stage_since = now;
        self.pet.seen |= next.bit();
        self.pet.asleep = false;
        evolve_bonus(next, &mut self.pet.stats);
        self.news = format!("{from} evolved into {}!", next.info().name);
        self.evo_flash = 30;
        self.set_act(Act::Show(STAR), 30);
        ev.push(Event::Hop(14.0));
        ev.push(Event::Save);
    }

    /// Every animation frame (10 a second) while it isn't being held: counts down whatever it's
    /// doing and decides what's next. A drill runs on the clock instead, in `second`.
    pub fn tick(&mut self, now: u64) {
        if self.pet.asleep || self.act == Act::Battle || self.training() {
            return;
        }
        self.act_t = self.act_t.saturating_sub(1);
        if self.act_t == 0 {
            self.choose_next(now);
        }
    }

    fn choose_next(&mut self, now: u64) {
        if self.pet.stage() == Stage::Egg {
            return self.set_act(Act::Idle, 50);
        }
        match self.care {
            Some((Care::Meal, _)) => return self.set_act(Act::Eat, 50),
            Some((Care::Play, _)) => return self.set_act(Act::Joy, 50),
            None => {}
        }
        let p = &self.pet;
        let lazy = p.full < 20.0 || p.happy < 20.0 || p.energy < 25.0 || p.elderly_at(now);
        let idle_odds = if lazy { 75 } else { 40 };
        if self.rng.below(100) < idle_odds {
            let t = 20 + self.rng.below(40);
            self.set_act(Act::Idle, t);
        } else {
            self.dir = if self.rng.below(2) == 0 { -1 } else { 1 };
            let t = 20 + self.rng.below(60);
            self.set_act(Act::Walk, t);
        }
    }

    // ------------------------------------------------------------------ player actions

    pub fn command(&mut self, cmd: i32, now: u64) -> Vec<Event> {
        let mut ev = Vec::new();
        if !self.allowed(cmd) {
            return ev;
        }
        if let CMD_TRAIN..=CMD_LAST = cmd {
            self.start_training(Drill::ALL[(cmd - CMD_TRAIN) as usize]);
            return ev;
        }
        match cmd {
            CMD_FEED => {
                let p = &mut self.pet;
                if p.full > 90.0 {
                    p.happy = (p.happy - 5.0).max(0.0); // overfed
                }
                if p.next_poop == 0 {
                    p.next_poop = now + 180 + self.rng.below(420) as u64;
                }
                self.care = Some((Care::Meal, MEAL_SECS));
                self.set_act(Act::Eat, 50);
            }
            CMD_PLAY => {
                self.care = Some((Care::Play, PLAY_SECS));
                self.set_act(Act::Joy, 50);
                ev.push(Event::Hop(14.0));
            }
            CMD_BATTLE => {
                self.start_battle(&mut ev);
                return ev;
            }
            CMD_CLEAN => {
                self.pet.poops.clear();
                ev.push(Event::PoopsCleared);
                self.pet.happy = (self.pet.happy + 5.0).min(100.0);
                if !self.training() {
                    self.set_act(Act::Joy, 10);
                }
            }
            CMD_SLEEP => {
                self.care = None; // lights out ends a meal or game early
                if self.pet.asleep {
                    self.pet.asleep = false;
                } else {
                    self.pet.sleep_at(now);
                }
                self.set_act(Act::Idle, 20);
            }
            CMD_RESET => {
                self.pet.poops.clear();
                ev.push(Event::PoopsCleared);
                self.pet = Pet { fence: self.pet.fence, ..Pet::new_at(self.pet.seen, now) };
                self.care = None;
                self.news.clear();
                self.set_act(Act::Idle, 20);
            }
            _ => return ev, // Quit, Guide, Hall, Retire and Fence are the shell's
        }
        ev.push(Event::Save);
        ev
    }

    pub fn poke(&mut self) -> Vec<Event> {
        if self.pet.asleep || self.in_scene() || self.pet.stage() == Stage::Egg {
            return Vec::new();
        }
        self.pet.happy = (self.pet.happy + 3.0).min(100.0);
        self.set_act(Act::Joy, 12);
        vec![Event::Hop(6.0)]
    }

    /// Cleans the poop at `index` in `pet.poops`, if cleaning is allowed right now.
    pub fn clean_one(&mut self, index: usize) -> bool {
        if !self.allowed(CMD_CLEAN) || index >= self.pet.poops.len() {
            return false;
        }
        self.pet.poops.remove(index);
        self.pet.happy = (self.pet.happy + 2.0).min(100.0);
        true
    }

    // ------------------------------------------------------------------ training

    fn start_training(&mut self, d: Drill) {
        if self.pet.energy < 15.0 {
            self.news = "Too tired to train. Let it rest.".into();
            return self.set_act(Act::Show(SWEAT), 20);
        }
        self.care = None; // a meal or game ends early, keeping what it's had so far
        self.overwork_check();
        self.pet.energy -= 12.0;
        self.pet.full = (self.pet.full - 6.0).max(0.0);
        self.set_act(Act::Train(d), TRAIN_SECS as u32);
    }

    /// Pushing a tired monster costs it some lifespan.
    fn overwork_check(&mut self) {
        if self.pet.energy < 30.0 {
            self.pet.life_mod -= OVERWORK_COST;
        }
    }

    fn finish_training(&mut self, d: Drill, now: u64, ev: &mut Vec<Event>) {
        let elderly = self.pet.elderly_at(now);
        let (out, gm, gs) = train(d, self.pet.species, &mut self.pet.stats, self.pet.happy, elderly, &mut self.rng);
        let (main, side) = d.stats();
        let icon = match out {
            Outcome::Fail => {
                self.pet.happy = (self.pet.happy - 3.0).max(0.0);
                self.news = format!("{}: slacked off. (Happier monsters train better.)", d.name());
                SWEAT
            }
            Outcome::Good | Outcome::Great => {
                let great = if out == Outcome::Great { "Great! " } else { "" };
                let side_s = if gs > 0 { format!(", {} +{gs}", STAT_NAMES[side]) } else { String::new() };
                self.news = format!("{}: {great}{} +{gm}{side_s}", d.name(), STAT_NAMES[main]);
                if out == Outcome::Great {
                    ev.push(Event::Hop(10.0));
                    STAR
                } else {
                    UP
                }
            }
        };
        self.set_act(Act::Show(icon), 20);
        ev.push(Event::Save);
    }

    // ------------------------------------------------------------------ battles

    fn start_battle(&mut self, ev: &mut Vec<Event>) {
        if self.pet.energy < 20.0 {
            self.news = "Too tired to battle. Let it rest.".into();
            return self.set_act(Act::Show(SWEAT), 20);
        }
        self.care = None;
        self.overwork_check();
        self.pet.energy -= 20.0;
        self.pet.full = (self.pet.full - 8.0).max(0.0);
        let rank = self.pet.rank as usize;
        let (foe, kind) = if self.title_due() {
            let (champ, title) = title_challenger(rank, &mut self.rng).expect("title_due checked");
            self.news = format!("Title match! {} {title} guards the way to Rank {}.", champ.sp.info().name, RANKS[rank + 1]);
            (champ, Foe::Title(title))
        } else if let Some(r) = self.pick_rival() {
            self.news = format!("Gen {} {} is back from the Hall of Fame for a rematch!", r.generation, r.species.info().name);
            (Fighter::new(r.species, r.stats), Foe::Rival(r.generation))
        } else {
            (opponent(rank, &mut self.rng), Foe::Wild)
        };
        let me = Fighter::new(self.pet.species, self.pet.stats);
        let mut battle = Battle::new(me, foe);
        battle.kind = kind;
        self.battle = Some(battle);
        self.set_act(Act::Battle, 0);
        ev.push(Event::BattleStarted);
    }

    /// The next battle is a title match: one more win would promote it out of a rank that has a
    /// champion. Until it beats the champion, every battle at that rank is the title match.
    pub fn title_due(&self) -> bool {
        self.pet.rank_wins + 1 >= WINS_TO_RANK_UP && title_holder(self.pet.rank as usize).is_some()
    }

    /// Sometimes a retired monster about as strong as this rank's wild ones comes back to fight.
    fn pick_rival(&mut self) -> Option<Rival> {
        let budget = rank_budget(self.pet.rank as usize);
        let (lo, hi) = (budget * RIVAL_LEAGUE.0 / 100, budget * RIVAL_LEAGUE.1 / 100);
        let fit: Vec<Rival> = self.rivals.iter().filter(|r| (lo..=hi).contains(&total(&r.stats))).copied().collect();
        if fit.is_empty() || self.rng.below(100) >= RIVAL_ODDS {
            return None;
        }
        Some(fit[self.rng.below(fit.len() as u32) as usize])
    }

    /// The Battle menu item.
    pub fn battle_label(&self) -> String {
        if self.title_due() {
            format!("Battle: title match for Rank {}", RANKS[self.pet.rank as usize + 1])
        } else {
            format!("Battle (Rank {})", RANKS[self.pet.rank as usize])
        }
    }

    /// Every animation frame during a battle. Blows only start once the opponent has walked up.
    pub fn battle_tick(&mut self, foe_arrived: bool) -> Vec<Event> {
        let mut ev = Vec::new();
        let Some(b) = self.battle.as_mut() else { return ev };
        b.lunge = (b.lunge.0.saturating_sub(1), b.lunge.1.saturating_sub(1));
        b.flash = (b.flash.0.saturating_sub(1), b.flash.1.saturating_sub(1));
        if !foe_arrived {
            return ev;
        }
        if let Some(won) = b.result {
            b.end_t = b.end_t.saturating_sub(1);
            if b.end_t == 0 {
                self.finish_battle(won, &mut ev);
            }
            return ev;
        }
        if b.step_t > 0 {
            b.step_t -= 1;
            return ev;
        }
        b.step_t = 8;
        b.exchange(&mut self.rng);
        ev
    }

    fn finish_battle(&mut self, won: bool, ev: &mut Vec<Event>) {
        let Some(b) = self.battle.take() else { return };
        ev.push(Event::BattleOver);
        let name = b.foe.sp.info().name;
        let foe = match b.kind {
            Foe::Wild => format!("a wild {name}"),
            Foe::Title(title) => format!("{name} {title}"),
            Foe::Rival(generation) => format!("Gen {generation} {name}"),
        };
        let rank = RANKS[self.pet.rank as usize];
        let promoted = self.pet.record_battle(won);
        if won {
            self.news = format!("Beat {foe} (Rank {rank})!");
            // A bonus to a stat that still has room to grow; bigger for a champion or a rival.
            let bonus = if b.kind == Foe::Wild { 2 } else { 5 };
            let open: Vec<usize> = (0..5).filter(|&i| self.pet.stats[i] < STAT_MAX).collect();
            if !open.is_empty() {
                let i = open[self.rng.below(open.len() as u32) as usize];
                let gain = add(&mut self.pet.stats, i, bonus);
                self.news += &format!(" {} +{gain}", STAT_NAMES[i]);
            }
            if let Some(r) = promoted {
                self.news += &format!(" Promoted to Rank {}!", RANKS[r as usize]);
            }
            self.set_act(Act::Show(STAR), 25);
            ev.push(Event::Hop(12.0));
        } else {
            self.news = format!("Lost to {foe} (Rank {rank}). Train up and try again!");
            self.set_act(Act::Show(SWEAT), 25);
        }
        ev.push(Event::Save);
    }

    // ------------------------------------------------------------------ endings

    /// Books the rest of a meal or play session at once.
    fn finish_care(&mut self) {
        if let Some((care, left)) = self.care.take() {
            self.pet.tend(care, left);
        }
    }

    /// The app is closing: settle anything in progress so it's saved fairly. A battle that's
    /// already decided is booked as decided; one still going counts as running away; a drill in
    /// progress finishes early (its cost is already paid); a meal or game is finished.
    pub fn settle(&mut self, now: u64) -> Vec<Event> {
        let mut ev = Vec::new();
        self.finish_care();
        match self.battle.as_ref().map(|b| b.result) {
            Some(Some(won)) => self.finish_battle(won, &mut ev),
            Some(None) => {
                self.battle = None;
                self.pet.record_battle(false);
                self.news = "Ran away from a battle.".into();
                ev.push(Event::BattleOver);
            }
            None => {}
        }
        if let Act::Train(d) = self.act {
            self.finish_training(d, now, &mut ev);
        }
        ev
    }

    /// Replaces the pet with its successor. The shell has already written the Hall of Fame entry
    /// (`enshrined` says whether that worked).
    pub fn retire(&mut self, enshrined: bool, now: u64) -> Vec<Event> {
        let mut ev = vec![Event::PoopsCleared];
        if self.battle.take().is_some() {
            ev.push(Event::BattleOver);
        }
        self.pet.poops.clear();
        self.care = None;
        let name = self.pet.species.info().name;
        self.pet = self.pet.successor_at(now);
        self.news = format!("{name} retired. Generation {} begins!", self.pet.generation);
        if !enshrined {
            self.news += " (Couldn't write the Hall of Fame file.)";
        }
        self.retiring = false;
        self.set_act(Act::Idle, 20);
        ev.push(Event::Save);
        ev
    }

    // ------------------------------------------------------------------ text

    pub fn farewell(&self, now: u64) -> String {
        let p = &self.pet;
        let name = p.species.info().name;
        format!(
            "{name} has lived a full life of {} and retires to the Hall of Fame.\n\n\
             A new egg arrives, carrying on a little of {name}'s strength (Generation {}).",
            duration(p.age_at(now)),
            p.generation + 1
        )
    }

    /// The read-only status lines at the top of the menu. Empty strings are separators.
    pub fn status_lines(&self, now: u64, save_failed: bool) -> Vec<String> {
        let p = &self.pet;
        let info = p.species.info();
        let mut lines = vec![format!("{} · {}\t{}", info.name, info.stage.name(), duration(p.age_at(now)))];
        if p.stage() != Stage::Egg {
            let progress = if p.rank as usize == RANKS.len() - 1 {
                "top rank".to_string()
            } else if self.title_due() {
                "title match next".to_string()
            } else {
                format!("{}/{} to next", p.rank_wins, WINS_TO_RANK_UP)
            };
            lines.push(format!("Rank {}  ({progress})\t{}W {}L", RANKS[p.rank as usize], p.wins, p.losses));
            lines.push(String::new());
            for i in 0..5 {
                lines.push(format!("{}\t{}", STAT_NAMES[i], p.stats[i]));
            }
            lines.push(String::new());
            lines.push(format!("Hunger\t{}", hearts(p.full)));
            lines.push(format!("Happy\t{}", hearts(p.happy)));
            lines.push(format!("Energy\t{}", hearts(p.energy)));
            if let Some((care, left)) = self.care {
                lines.push(format!("{}…\t{} left", care.doing(), duration(left)));
            }
            if let Act::Train(d) = self.act {
                lines.push(format!("Training: {}…\t{} left", d.name(), duration(self.act_t as u64)));
            }
            if let Some((need, left)) = p.call_left_at(now) {
                lines.push(format!("⚠ {}\t{} to answer", need.label(), duration(left as u64)));
            }
            lines.push(format!("Care mistakes\t{}", p.mistakes));
            let life = if p.elderly_at(now) { "Twilight years" } else { "Lifespan" };
            lines.push(format!("Gen {} · {life}\t~{} left", p.generation, duration(p.life_left_at(now))));
        }
        if save_failed {
            lines.push(String::new());
            lines.push("⚠ Couldn't save. Check that %APPDATA%\\desklings is writable.".into());
        }
        if !self.news.is_empty() {
            lines.push(String::new());
            lines.push(self.news.clone());
        }
        lines
    }

    /// What it takes to move up from its current rank.
    fn rank_text(&self) -> String {
        let p = &self.pet;
        let rank = p.rank as usize;
        if rank == RANKS.len() - 1 {
            return "It's at the top of the Master league.".into();
        }
        let next = RANKS[rank + 1];
        let wins = |n: u8| format!("{n} more win{}", if n == 1 { "" } else { "s" });
        match title_holder(rank) {
            Some((sp, title)) if self.title_due() => {
                format!("Next battle: a title match against {} {title}. Win it to reach Rank {next}.", sp.info().name)
            }
            Some((sp, title)) => format!(
                "{} here, then a title match against {} {title} for Rank {next}.",
                wins(WINS_TO_RANK_UP - 1 - p.rank_wins),
                sp.info().name
            ),
            None => format!("{} to reach Rank {next}.", wins(WINS_TO_RANK_UP - p.rank_wins)),
        }
    }

    pub fn guide(&self, now: u64) -> String {
        let p = &self.pet;
        let info = p.species.info();
        let next = match p.stage().duration() {
            None => "Fully evolved.".to_string(),
            Some(_) if !can_evolve(p.species) => "This is its final form.".into(),
            Some(d) if now < p.stage_since.saturating_add(d) => {
                format!("Next evolution in {}.", duration(p.stage_since.saturating_add(d) - now))
            }
            Some(_) if evolution(p.species, &p.stats, p.mistakes, p.wins).is_none() => {
                "Old enough to evolve — still missing a requirement.".into()
            }
            Some(_) => "Evolving any moment now!".into(),
        };
        let stats: Vec<String> = (0..5).map(|i| format!("{} {}", STAT_NAMES[i], p.stats[i])).collect();
        let raised: Vec<&str> = ALL_SPECIES[1..].iter().filter(|s| p.seen & s.bit() != 0).map(|s| s.info().name).collect();
        format!(
            "{} — {} · Generation {}\n\"{}\"\n\n{}\n{}\n\n{}\n\nStats: {} (total {})\nCare mistakes: {} · Battles: {} won, {} lost · Rank {}\n{}\n\n\
             Monsters raised ({}/{}): {}",
            info.name,
            info.stage.name(),
            p.generation,
            info.blurb,
            next,
            paths(p.species),
            lifespan_text(p, now),
            stats.join(" · "),
            total(&p.stats),
            p.mistakes,
            p.wins,
            p.losses,
            RANKS[p.rank as usize],
            self.rank_text(),
            raised.len(),
            ALL_SPECIES.len() - 1,
            if raised.is_empty() { "none yet".to_string() } else { raised.join(", ") },
        )
    }
}

pub fn duration(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        3600..86400 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86400, secs % 86400 / 3600),
    }
}

fn lifespan_text(p: &Pet, now: u64) -> String {
    let left = duration(p.life_left_at(now));
    let tip = "Each mistake-free day adds half a day (days with the app closed count too); care mistakes and \
               training while tired take time away. A care mistake is leaving it starving, miserable or with \
               nowhere left to poop for 10 minutes while you're at the computer. A Grumbloo's life is a quarter \
               shorter. Time away of more than half an hour counts as a full night's sleep.";
    if p.elderly_at(now) {
        format!("In its twilight years: about {left} left before it retires. It moves slower and gains less from training.\n{tip}")
    } else {
        format!("Lifespan: about {left} left. {tip}")
    }
}

fn hearts(v: f32) -> String {
    let n = ((v / 20.0).ceil() as usize).min(5);
    "♥".repeat(n) + &"♡".repeat(5 - n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn game(species: Species) -> Game {
        let mut p = Pet::new_at(0, NOW);
        p.born = NOW - 2 * 86_400;
        p.stage_since = NOW;
        p.species = species;
        p.stats = [60; 5];
        p.energy = 100.0;
        p.happy = 100.0;
        p.full = 100.0;
        Game::new(p, 7)
    }

    /// Runs the game like the shell does (10 frames a second) until `done` or `secs` pass.
    fn run(g: &mut Game, secs: u64, mut done: impl FnMut(&Game) -> bool) -> (u64, Vec<Event>) {
        let mut seen = Vec::new();
        for s in 0..secs {
            seen.extend(g.second(NOW + s, true, Presence::Here));
            for _ in 0..10 {
                if g.battle.is_some() {
                    seen.extend(g.battle_tick(true));
                }
                g.tick(NOW + s);
            }
            if done(g) {
                return (s, seen);
            }
        }
        (secs, seen)
    }

    #[test]
    fn rules_for_what_is_allowed() {
        let mut egg = game(Species::Egg);
        egg.pet.poops = vec![(0, 0)];
        assert!(!egg.allowed(CMD_FEED) && !egg.allowed(CMD_TRAIN) && !egg.allowed(CMD_SLEEP));
        assert!(egg.allowed(CMD_CLEAN) && egg.allowed(CMD_RESET) && egg.allowed(CMD_QUIT));

        let mut g = game(Species::Raptin);
        g.pet.poops = vec![(0, 0)];
        assert!((CMD_FEED..=CMD_RETIRE).all(|c| g.allowed(c)));
        assert!((CMD_TRAIN..=CMD_LAST).all(|c| g.allowed(c)));
        assert!(!g.allowed(CMD_TRAIN - 1) && !g.allowed(CMD_LAST + 1) && !g.allowed(0));

        g.pet.asleep = true;
        assert!(!g.allowed(CMD_FEED) && !g.allowed(CMD_BATTLE) && g.allowed(CMD_SLEEP));
        g.pet.asleep = false;

        g.command(CMD_BATTLE, NOW);
        assert!(g.battle.is_some());
        for c in [CMD_FEED, CMD_TRAIN, CMD_BATTLE, CMD_CLEAN, CMD_SLEEP, CMD_RESET, CMD_RETIRE] {
            assert!(!g.allowed(c), "cmd {c} allowed mid-battle");
        }
        assert!(g.allowed(CMD_QUIT) && g.allowed(CMD_GUIDE));
    }

    #[test]
    fn the_fence_outlasts_the_pet() {
        let mut g = game(Species::Raptin);
        g.pet.fence = Some(300);
        assert!(g.allowed(CMD_FENCE));
        assert!(g.command(CMD_FENCE, NOW).is_empty(), "the shell handles the fence itself");
        g.command(CMD_RESET, NOW);
        assert_eq!((g.pet.species, g.pet.fence), (Species::Egg, Some(300)), "starting over keeps the fence up");
        g.pet.species = Species::Raptin;
        g.retire(true, NOW);
        assert_eq!(g.pet.fence, Some(300), "so does retiring");
    }

    #[test]
    fn refused_commands_change_nothing() {
        let mut g = game(Species::Raptin);
        g.command(CMD_BATTLE, NOW);
        let born = g.pet.born;
        assert!(g.command(CMD_RESET, NOW).is_empty());
        assert_eq!(g.pet.born, born, "Start over mid-battle must be refused");
        g.pet.poops = vec![(0, 0)];
        assert!(!g.clean_one(0), "clicking a poop mid-battle must be refused");
        assert_eq!(g.pet.poops.len(), 1);
    }

    #[test]
    fn training_at_low_energy_still_pays_out_then_sleeps() {
        let mut g = game(Species::Raptin);
        g.pet.energy = 20.0;
        let before = total(&g.pet.stats);
        g.command(CMD_TRAIN, NOW);
        assert!(matches!(g.act, Act::Train(_)));
        let (_, ev) = run(&mut g, TRAIN_SECS + 30, |g| g.pet.asleep);
        assert!(g.pet.asleep, "should doze off afterwards");
        assert!(ev.contains(&Event::Save), "the session was finished and saved");
        assert!(total(&g.pet.stats) > before, "news: {}", g.news);
        assert!(g.news.starts_with("Run:") && g.news.contains('+'), "news: {}", g.news);
        assert_eq!(g.act, Act::Idle, "no reaction left stuck while asleep");
    }

    #[test]
    fn a_whole_battle_is_booked_once() {
        let mut g = game(Species::Pyrorex);
        g.pet.stats = [300; 5];
        g.command(CMD_BATTLE, NOW);
        let (_, ev) = run(&mut g, 120, |g| g.battle.is_none());
        assert!(g.battle.is_none());
        assert_eq!(ev.iter().filter(|e| **e == Event::BattleOver).count(), 1);
        assert_eq!(g.pet.wins + g.pet.losses, 1);
        assert_eq!(g.pet.wins, 1, "a 1500-stat Pyrorex should beat Rank E");
    }

    #[test]
    fn quitting_settles_fairly() {
        // Decided win, still showing the banner: booked as a win.
        let mut won = game(Species::Pyrorex);
        won.pet.stats = [300; 5];
        won.command(CMD_BATTLE, NOW);
        run(&mut won, 120, |g| g.battle.as_ref().is_some_and(|b| b.result.is_some()));
        assert_eq!(won.battle.as_ref().unwrap().result, Some(true));
        won.settle(NOW);
        assert_eq!((won.pet.wins, won.pet.losses), (1, 0));

        // Still fighting: running away is a loss.
        let mut fled = game(Species::Raptin);
        fled.command(CMD_BATTLE, NOW);
        let ev = fled.settle(NOW);
        assert!(ev.contains(&Event::BattleOver));
        assert_eq!((fled.pet.wins, fled.pet.losses), (0, 1));

        // Mid-drill: the paid-for session still counts.
        let mut drill = game(Species::Raptin);
        drill.command(CMD_TRAIN, NOW);
        let before = total(&drill.pet.stats);
        drill.settle(NOW);
        assert!(!matches!(drill.act, Act::Train(_)));
        assert!(total(&drill.pet.stats) > before, "news: {}", drill.news);
        assert!(drill.news.starts_with("Run:") && drill.news.contains('+'), "news: {}", drill.news);
    }

    #[test]
    fn battle_bonus_reports_what_it_gave() {
        let mut g = game(Species::Infernax);
        g.pet.stats = [STAT_MAX; 5];
        g.command(CMD_BATTLE, NOW);
        run(&mut g, 120, |g| g.battle.is_none());
        assert_eq!(g.pet.wins, 1);
        assert!(!g.news.contains('+'), "no stat can grow, so no bonus claimed: {}", g.news);

        // One point of room left: the bonus goes there and says +1, not +2.
        let mut g = game(Species::Infernax);
        g.pet.stats = [STAT_MAX, STAT_MAX, STAT_MAX - 1, STAT_MAX, STAT_MAX];
        g.command(CMD_BATTLE, NOW);
        run(&mut g, 120, |g| g.battle.is_none());
        assert_eq!(g.pet.stats[DEF], STAT_MAX);
        assert!(g.news.contains("Defense +1"), "{}", g.news);
    }

    #[test]
    fn evolution_and_retirement_wait_until_its_free_and_standing() {
        let mut g = game(Species::Blop);
        g.pet.stage_since = NOW - 10 * 3600;
        g.command(CMD_BATTLE, NOW);
        g.second(NOW, true, Presence::Here);
        assert_eq!(g.pet.species, Species::Blop, "mustn't evolve mid-battle");
        g.battle = None;
        g.act = Act::Idle;
        g.second(NOW, false, Presence::Here);
        assert_eq!(g.pet.species, Species::Blop, "mustn't evolve mid-air");
        g.second(NOW, true, Presence::Here);
        assert_ne!(g.pet.species, Species::Blop);

        let mut old = game(Species::Raptin);
        old.pet.born = NOW - 60 * 86_400;
        assert!(!old.second(NOW, false, Presence::Here).contains(&Event::Retire), "not mid-air");
        assert!(old.second(NOW, true, Presence::Here).contains(&Event::Retire));
    }

    #[test]
    fn evolution_waits_for_training_and_battles() {
        let mut g = game(Species::Blop);
        g.pet.stage_since = NOW - 10 * 3600; // long overdue
        g.command(CMD_TRAIN + 1, NOW);
        g.second(NOW, true, Presence::Here);
        assert_eq!(g.pet.species, Species::Blop, "mustn't evolve mid-drill");
        run(&mut g, TRAIN_SECS + 10, |g| g.pet.species != Species::Blop);
        assert_ne!(g.pet.species, Species::Blop, "evolves once the drill is done");
    }

    #[test]
    fn a_drill_takes_its_full_time_and_cant_be_doubled_up() {
        let mut g = game(Species::Raptin);
        let before = total(&g.pet.stats);
        g.command(CMD_TRAIN, NOW);
        let energy = g.pet.energy;
        assert!(!g.allowed(CMD_TRAIN) && !g.allowed(CMD_FEED) && !g.allowed(CMD_BATTLE));
        assert!(g.command(CMD_TRAIN, NOW).is_empty());
        assert_eq!(g.pet.energy, energy, "a second drill is refused, not charged");
        assert!(g.status_lines(NOW, false).iter().any(|l| l.starts_with("Training: Run…\t2m left")));

        let (secs, ev) = run(&mut g, TRAIN_SECS - 1, |g| !g.training());
        assert_eq!(secs, TRAIN_SECS - 1, "still going");
        assert!(g.training() && total(&g.pet.stats) == before && !ev.contains(&Event::Save));
        assert!(g.status_lines(NOW, false).iter().any(|l| l.ends_with("1s left")));

        let ev = g.second(NOW + TRAIN_SECS, true, Presence::Here);
        assert!(!g.training() && ev.contains(&Event::Save));
        assert!(total(&g.pet.stats) > before, "news: {}", g.news);
        assert!(g.allowed(CMD_TRAIN));
    }

    #[test]
    fn a_drill_keeps_going_while_held() {
        let mut g = game(Species::Raptin);
        g.command(CMD_TRAIN, NOW);
        for s in 1..=TRAIN_SECS {
            g.second(NOW + s, false, Presence::Here); // being held: `tick` doesn't run, `second` does
        }
        assert!(!g.training(), "the clock doesn't stop just because you picked it up");
    }

    #[test]
    fn poop_can_be_cleaned_mid_drill_without_interrupting_it() {
        let mut g = game(Species::Raptin);
        g.pet.poops = vec![(1, 1), (2, 2)];
        g.command(CMD_TRAIN, NOW);
        assert!(g.clean_one(0), "clicking a poop works");
        assert!(g.training());
        let ev = g.command(CMD_CLEAN, NOW);
        assert!(ev.contains(&Event::PoopsCleared) && g.pet.poops.is_empty());
        assert!(g.training(), "and so does Clean up, without stopping the drill");
    }

    #[test]
    fn a_long_gap_books_a_drill_in_progress() {
        let mut g = game(Species::Raptin);
        let before = total(&g.pet.stats);
        g.command(CMD_TRAIN, NOW);
        let ev = g.advance(NOW, NOW + 3600, true, Presence::Here);
        assert!(!g.training(), "the PC slept through the drill");
        assert!(ev.contains(&Event::Save));
        assert!(total(&g.pet.stats) > before);
        assert!(g.news.starts_with("Run:"), "and you hear how it went: {}", g.news);
    }

    #[test]
    fn retirement_waits_for_a_drill_to_finish() {
        let mut g = game(Species::Raptin);
        g.command(CMD_TRAIN, NOW);
        g.pet.born = NOW - 60 * 86_400;
        let before = total(&g.pet.stats);
        assert!(!g.second(NOW, true, Presence::Here).contains(&Event::Retire), "not mid-drill");
        let (_, ev) = run(&mut g, TRAIN_SECS + 1, |g| g.retiring);
        assert!(ev.contains(&Event::Retire), "once it's done");
        assert!(total(&g.pet.stats) > before, "and the drill still counted: {}", g.news);
    }

    #[test]
    fn retirement_is_announced_once_and_not_mid_battle() {
        let mut g = game(Species::Raptin);
        g.pet.born = NOW - 60 * 86_400;
        g.command(CMD_BATTLE, NOW);
        assert!(!g.second(NOW, true, Presence::Here).contains(&Event::Retire), "not mid-battle");
        g.battle = None;
        g.act = Act::Idle;
        assert!(g.second(NOW, true, Presence::Here).contains(&Event::Retire));
        assert!(!g.second(NOW + 1, true, Presence::Here).contains(&Event::Retire), "only announced once");
        let old_gen = g.pet.generation;
        g.retire(true, NOW);
        assert_eq!(g.pet.generation, old_gen + 1);
        assert!(!g.retiring);
        assert_eq!(g.pet.born, NOW, "the successor is born at the game's time");
        let ev: Vec<Event> = (1..300).flat_map(|s| g.second(NOW + s, true, Presence::Here)).collect();
        assert!(!ev.contains(&Event::Retire), "a brand-new egg must not retire");
    }

    #[test]
    fn cleaning_one_poop_cheers_it_up() {
        let mut g = game(Species::Raptin);
        g.pet.happy = 50.0;
        g.pet.poops = vec![(1, 1), (2, 2)];
        assert!(g.clean_one(1));
        assert_eq!(g.pet.poops, vec![(1, 1)]);
        assert_eq!(g.pet.happy, 52.0);
        assert!(!g.clean_one(5), "no such poop");
    }

    #[test]
    fn time_gaps_are_replayed_or_caught_up() {
        let mut g = game(Species::Raptin);
        g.pet.energy = 50.0;
        let energy = |g: &Game| g.pet.energy;

        let e = energy(&g);
        assert!(g.advance(NOW, NOW, true, Presence::Here).is_empty(), "no time, nothing happens");
        assert!(g.advance(NOW, NOW - 50, true, Presence::Here).is_empty(), "clock went backwards: nothing happens");
        assert_eq!(energy(&g), e);

        g.advance(NOW, NOW + 1, true, Presence::Here);
        assert!((e - energy(&g) - TIRE_RATE).abs() < 1e-4, "one second replayed");

        let e = energy(&g);
        g.advance(NOW + 1, NOW + 121, true, Presence::Here);
        assert!((e - energy(&g) - 120.0 * TIRE_RATE).abs() < 1e-3, "120 s replayed second by second");

        g.advance(NOW + 121, NOW + 121 + 1801, true, Presence::Here);
        assert!(energy(&g) > 99.0, "a long gap counts as a full rest");
    }

    #[test]
    fn overwork_costs_lifespan_only_when_tired() {
        let mut fresh = game(Species::Raptin);
        let life = fresh.pet.lifespan();
        fresh.command(CMD_TRAIN, NOW);
        assert_eq!(fresh.pet.lifespan(), life, "rested: no cost");

        let mut tired = game(Species::Raptin);
        tired.pet.energy = 25.0;
        let life = tired.pet.lifespan();
        tired.command(CMD_TRAIN, NOW);
        assert_eq!(tired.pet.lifespan(), life - OVERWORK_COST as u64);
        tired.act = Act::Idle;
        tired.pet.energy = 25.0;
        tired.command(CMD_BATTLE, NOW);
        assert_eq!(tired.pet.lifespan(), life - 2 * OVERWORK_COST as u64, "battling tired costs too");
    }

    #[test]
    fn medium_gaps_drain_gently_without_a_full_rest() {
        let mut g = game(Species::Raptin);
        g.pet.energy = 50.0;
        g.pet.full = 80.0;
        g.advance(NOW, NOW + 600, true, Presence::Here); // 10 minutes: caught up, not replayed
        assert!(g.pet.energy < 50.0, "10 minutes away isn't a night's sleep");
        assert!((80.0 - g.pet.full - 600.0 * FULL_RATE * 0.5).abs() < 0.05, "half-speed hunger: {}", g.pet.full);
    }

    #[test]
    fn a_long_absence_while_running_gets_the_grace_once() {
        let mut g = game(Species::Raptin);
        g.pet.born = NOW - 10 * 86_400;
        let back = NOW + 40 * 86_400;
        let ev = g.advance(NOW, back, true, Presence::Here);
        assert!(!ev.contains(&Event::Retire), "it waits for you");
        assert_eq!(g.pet.life_left_at(back), GRACE);
        assert!(g.news.contains("waited for you"), "{}", g.news);
        assert!(g.news.contains("evolved"), "and the evolution on return isn't lost: {}", g.news);
        let ev = g.advance(back, back + 30 * 86_400, true, Presence::Here);
        assert!(ev.contains(&Event::Retire), "but only once");
    }

    #[test]
    fn a_night_away_from_the_computer_does_no_harm() {
        let mut g = game(Species::Raptin);
        g.pet.full = 80.0;
        g.pet.happy = 80.0;
        g.pet.energy = 60.0;
        g.pet.next_poop = NOW + 3600;
        let night = 8 * 3600;
        let ev = g.advance(NOW, NOW + 1, true, Presence::Away);
        assert!(g.pet.asleep, "dozes off when you leave");
        let mut seen = ev;
        for s in 1..night {
            seen.extend(g.second(NOW + 1 + s, true, Presence::Away));
            assert!(g.pet.asleep, "stays asleep all night ({s} s in), even once rested");
        }
        assert_eq!(g.pet.mistakes, 0, "no care mistakes overnight");
        assert!(g.pet.full >= AWAY_FLOOR && g.pet.happy >= AWAY_FLOOR, "full {} happy {}", g.pet.full, g.pet.happy);
        assert!(g.pet.asleep, "still asleep in the morning, even fully rested");
        assert!(!seen.contains(&Event::Poop), "holds it until you're back");

        let back = NOW + night + 1;
        let ev = g.second(back, true, Presence::Here);
        assert!(!g.pet.asleep && g.act == Act::Joy, "wakes up happy to see you");
        assert!(!ev.contains(&Event::Poop), "and gives you a moment...");
        let ev: Vec<Event> = (1..=SETTLE_SECS).flat_map(|s| g.second(back + s, true, Presence::Here)).collect();
        assert_eq!(ev.iter().filter(|&&e| e == Event::Poop).count(), 1, "...before it goes");
        assert!(!g.second(back + SETTLE_SECS + 1, true, Presence::Here).contains(&Event::Poop), "only the once");
    }

    /// Drives the game like the shell for `secs` seconds from `from`, with you `you` the whole
    /// time: a poop lands in `pet.poops` as the shell would put it there. Returns the next second.
    fn live(g: &mut Game, from: u64, secs: u64, you: Presence) -> u64 {
        for t in from..from + secs {
            for e in g.second(t, true, you) {
                if e == Event::Poop {
                    g.pet.poops.push((0, 0));
                }
            }
            for _ in 0..10 {
                g.tick(t);
            }
        }
        from + secs
    }

    /// A middling day: half fed, half happy, a poop on the ground and another coming. You use the
    /// computer for a minute, sit idle for nine, then are away for the night.
    fn leave_for_the_night(g: &mut Game) -> u64 {
        g.pet.full = 45.0;
        g.pet.happy = 45.0;
        g.pet.energy = 80.0;
        g.pet.poops = vec![(0, 0)];
        g.pet.next_poop = NOW + 300;
        let t = live(g, NOW, HERE_WITHIN, Presence::Here);
        let t = live(g, t, AWAY_AFTER - HERE_WITHIN, Presence::Idle);
        live(g, t, 8 * 3600, Presence::Away)
    }

    #[test]
    fn coming_back_to_a_hungry_monster_leaves_time_to_answer() {
        let mut g = game(Species::Raptin);
        let back = leave_for_the_night(&mut g);
        assert_eq!(g.pet.mistakes, 0, "nothing while you were gone");
        assert!(g.pet.full <= AWAY_FLOOR && g.pet.happy <= AWAY_FLOOR, "but it's low: {} / {}", g.pet.full, g.pet.happy);

        // You're back but busy, and don't look at it: it runs dry, then calls for a full ten minutes.
        let mut t = back;
        while g.pet.mistakes == 0 && t < back + 3600 {
            t = live(&mut g, t, 1, Presence::Here);
        }
        assert_eq!(g.pet.mistakes, 1);
        assert!(t - back > CALL_SECS as u64 + 60, "first mistake {} s after you came back", t - back);

        // The same morning, but you see to it within five minutes of sitting down.
        let mut g = game(Species::Raptin);
        let back = leave_for_the_night(&mut g);
        let t = live(&mut g, back, 300, Presence::Here);
        assert!(g.pet.call_left_at(t).is_some(), "it's been calling");
        g.command(CMD_CLEAN, t);
        g.command(CMD_FEED, t);
        let t = live(&mut g, t, MEAL_SECS, Presence::Here);
        g.command(CMD_PLAY, t);
        let t = live(&mut g, t, PLAY_SECS, Presence::Here);
        assert_eq!(g.pet.mistakes, 0);
        assert!(g.pet.call_left_at(t).is_none() && g.pet.full > RECOVERED && g.pet.happy > RECOVERED);
    }

    /// The evening ends at 2 a.m. with it half fed, a bit glum and a poop on the ground. The PC
    /// is off until 1:30 p.m.; the app starts at login and loads the save.
    fn boot_next_day() -> (Game, u64) {
        let mut p = game(Species::Mystifur).pet;
        (p.full, p.happy, p.poops) = (46.0, 19.0, vec![(0, 0)]);
        let boot = NOW + 11 * 3600 + 1800;
        let (p, _) = Pet::parse(&p.serialize(0.0, NOW), boot).unwrap();
        (Game::new(p, 7), boot)
    }

    /// Lives through seconds with you at the computer until it starts calling. Returns the
    /// second it started and the one after it.
    fn until_it_calls(g: &mut Game, from: u64) -> (u64, u64) {
        let mut t = from;
        while g.pet.call_left_at(t).is_none() && t < from + 3600 {
            t = live(g, t, 1, Presence::Here);
        }
        (t - 1, t)
    }

    #[test]
    fn turning_the_pc_on_isnt_a_care_mistake() {
        let (mut g, boot) = boot_next_day();
        let mistakes = g.pet.mistakes;
        assert!(!g.pet.asleep && g.pet.full <= AWAY_FLOOR && g.pet.happy <= AWAY_FLOOR, "awake, hungry and glum");
        assert_eq!(g.pet.call_left_at(boot), None, "but not calling yet");

        // You get straight to work and never look at it: it runs dry, then calls for ten minutes.
        let (started, mut t) = until_it_calls(&mut g, boot);
        assert!(started > boot);
        assert_eq!(g.pet.call_left_at(t).map(|(need, _)| need), Some(Need::Fun), "hunger makes it miserable first");
        while g.pet.mistakes == mistakes && t < started + 3600 {
            t = live(&mut g, t, 1, Presence::Here);
        }
        assert_eq!(t - started, CALL_SECS as u64, "only once its call has gone unanswered for ten minutes");

        // Answered with a minute to spare, no harm done.
        let (mut g, boot) = boot_next_day();
        let (_, t) = until_it_calls(&mut g, boot);
        let t = live(&mut g, t, CALL_SECS as u64 - 60, Presence::Here);
        g.command(CMD_PLAY, t);
        let t = live(&mut g, t, PLAY_SECS, Presence::Here);
        g.command(CMD_FEED, t);
        live(&mut g, t, MEAL_SECS, Presence::Here);
        assert_eq!(g.pet.mistakes, mistakes);
    }

    #[test]
    fn a_full_pile_doesnt_count_down_while_it_sleeps() {
        let mut g = game(Species::Raptin);
        g.pet.poops = vec![(0, 0); MAX_POOPS];
        g.pet.next_poop = NOW + SETTLE_SECS;
        g.pet.energy = 0.0;
        let t = live(&mut g, NOW, SETTLE_SECS, Presence::Here); // dozes off straight away
        let t = live(&mut g, t, CALL_SECS as u64, Presence::Here);
        assert!(g.pet.asleep);
        assert_eq!((g.pet.pile_for, g.pet.mistakes, g.pet.call_left_at(t)), (0, 0, None), "it just holds on");
    }

    #[test]
    fn idle_at_the_desk_a_call_waits_for_you_to_look_up() {
        let mut g = game(Species::Raptin);
        g.pet.happy = 0.0;
        let t = live(&mut g, NOW, CALL_SECS as u64 - 1, Presence::Here);
        let t = live(&mut g, t, AWAY_AFTER - HERE_WITHIN, Presence::Idle); // reading, not touching anything
        assert_eq!(g.pet.mistakes, 0);
        assert_eq!(g.pet.call_left_at(t).map(|(_, left)| left), Some(1));
        live(&mut g, t, 1, Presence::Here);
        assert_eq!(g.pet.mistakes, 1);
    }

    #[test]
    fn back_from_a_short_break_it_wakes_up() {
        let mut g = game(Species::Raptin);
        g.pet.energy = 30.0;
        for s in 0..20 * 60 {
            g.second(NOW + s, true, Presence::Away);
        }
        assert!(g.pet.asleep && g.pet.energy < 100.0, "a 20-minute break isn't enough to be rested");
        g.second(NOW + 20 * 60, true, Presence::Here);
        assert!(!g.pet.asleep, "you're back, so it's up even though it's not fully rested");
        assert_eq!(g.act, Act::Joy);
    }

    #[test]
    fn leaving_mid_battle_doesnt_doze_it_off() {
        let mut g = game(Species::Raptin);
        g.command(CMD_BATTLE, NOW);
        g.second(NOW + 1, true, Presence::Away);
        assert!(!g.pet.asleep && g.battle.is_some());
    }

    #[test]
    fn lights_out_works_even_when_rested() {
        let mut g = game(Species::Raptin);
        g.pet.energy = 100.0;
        g.command(CMD_SLEEP, NOW);
        g.second(NOW + 1, true, Presence::Here);
        assert!(g.pet.asleep, "lights out must actually put it to bed");
        g.command(CMD_SLEEP, NOW + 2);
        assert!(!g.pet.asleep, "and Wake up wakes it");
    }

    /// Fights two monsters with the game's own battle code; true if `a` wins.
    fn duel(a: Fighter, b: Fighter, rng: &mut Rng) -> bool {
        let mut battle = Battle::new(a, b);
        loop {
            battle.exchange(rng);
            if let Some(won) = battle.result {
                return won;
            }
        }
    }

    #[test]
    fn stronger_monster_usually_wins() {
        let mut rng = Rng(99);
        let wins = (0..500)
            .filter(|_| duel(Fighter::new(Species::Pyrorex, [60, 90, 60, 60, 40]), opponent(1, &mut rng), &mut rng))
            .count();
        assert!(wins > 450, "won {wins}/500");

        // Identical monsters: the rules are symmetric, and striking first is an edge, not a lock.
        let twin = || Fighter::new(Species::Raptin, [30; 5]);
        let first_wins = (0..2000).filter(|_| duel(twin(), twin(), &mut rng)).count();
        assert!((1000..=1400).contains(&first_wins), "first striker won {first_wins}/2000");
        // One point less Speed makes `a` strike second; it should then win about as often as
        // the first striker loses.
        let slower = || Fighter::new(Species::Raptin, [30, 30, 30, 29, 30]);
        let second_wins = (0..2000).filter(|_| duel(slower(), twin(), &mut rng)).count();
        let sum = first_wins + second_wins;
        assert!((1800..=2200).contains(&sum), "first {first_wins} + second {second_wins} should be ~2000");
    }

    /// Starts a battle and fights it to the end; returns who it was against.
    fn fight(g: &mut Game) -> Foe {
        g.pet.energy = 100.0;
        g.act = Act::Idle;
        g.command(CMD_BATTLE, NOW);
        let kind = g.battle.as_ref().expect("battle started").kind;
        run(g, 300, |g| g.battle.is_none());
        assert!(g.battle.is_none(), "battle never ended");
        kind
    }

    #[test]
    fn rank_s_and_up_end_with_a_title_match() {
        let mut g = game(Species::Infernax);
        g.pet.stats = [STAT_MAX; 5];
        g.pet.rank = RANK_S as u8;
        assert!(!g.title_due());
        assert_eq!(fight(&mut g), Foe::Wild);
        assert_eq!(fight(&mut g), Foe::Wild);
        assert!(g.title_due() && g.battle_label().contains("title match for Rank Master I"), "{}", g.battle_label());
        assert!(g.status_lines(NOW, false)[1].contains("title match next"));
        assert!(g.guide(NOW).contains("Next battle: a title match against Titanshell the Gatekeeper"));
        assert_eq!(fight(&mut g), Foe::Title("the Gatekeeper"));
        assert_eq!(RANKS[g.pet.rank as usize], "Master I", "news: {}", g.news);
        assert!(g.news.contains("Promoted to Rank Master I"), "{}", g.news);
        assert!(g.guide(NOW).contains("2 more wins here, then a title match against Seraphox the Silver Sage"));

        // All the way up: the top rank has no champion and no more promotions.
        while (g.pet.rank as usize) < RANKS.len() - 1 {
            fight(&mut g);
        }
        assert_eq!(g.pet.rank as usize, RANKS.len() - 1);
        for _ in 0..3 {
            assert_eq!(fight(&mut g), Foe::Wild);
        }
        assert!(!g.title_due() && g.guide(NOW).contains("top of the Master league"));
    }

    #[test]
    fn losing_a_title_match_means_trying_it_again() {
        let mut g = game(Species::Infernax);
        g.pet.stats = [100; 5]; // far too weak for a 1000-stat champion
        g.pet.rank = RANK_S as u8;
        g.pet.rank_wins = WINS_TO_RANK_UP - 1;
        assert_eq!(fight(&mut g), Foe::Title("the Gatekeeper"));
        assert_eq!((g.pet.losses, g.pet.rank as usize, g.pet.rank_wins), (1, RANK_S, WINS_TO_RANK_UP - 1));
        assert!(g.news.starts_with("Lost to Titanshell the Gatekeeper"), "{}", g.news);
        assert_eq!(fight(&mut g), Foe::Title("the Gatekeeper"), "the champion is still waiting");
    }

    #[test]
    fn below_rank_s_there_are_no_title_matches() {
        let mut g = game(Species::Pyrorex);
        g.pet.stats = [300; 5];
        g.pet.rank = RANK_S as u8 - 1;
        g.pet.rank_wins = WINS_TO_RANK_UP - 1;
        assert_eq!(fight(&mut g), Foe::Wild);
        assert_eq!(RANKS[g.pet.rank as usize], "S");
    }

    #[test]
    fn retirees_in_your_league_come_back_for_rematches() {
        let rival = |generation, v| Rival { generation, species: Species::Seraphox, stats: [v; 5] };
        let mut g = game(Species::Infernax);
        g.pet.stats = [STAT_MAX; 5];
        g.pet.rank = (RANKS.len() - 1) as u8; // top rank: no title matches in the way
        let budget = rank_budget(g.pet.rank as usize) / 5;
        // One about this rank's strength, one far too weak to bother.
        g.rivals = vec![rival(1, 20), rival(3, budget as u16)];
        let mut rematches = 0;
        for _ in 0..80 {
            g.pet.stats = [900; 5]; // strong enough to win, with room for the bonus
            match fight(&mut g) {
                Foe::Rival(generation) => {
                    assert_eq!(generation, 3, "a Gen 1 with 100 total stats isn't in Master V's league");
                    assert!(g.news.starts_with("Beat Gen 3 Seraphox") && g.news.contains("+5"), "{}", g.news);
                    rematches += 1;
                }
                Foe::Wild => {}
                Foe::Title(_) => panic!("no champion at the top"),
            }
        }
        assert!((8..=35).contains(&rematches), "{rematches}/80 rematches, expected about {RIVAL_ODDS}%");

        // No Hall of Fame: never a rematch.
        g.rivals.clear();
        assert!((0..20).all(|_| fight(&mut g) == Foe::Wild));
    }

    #[test]
    fn a_title_match_beats_a_rematch() {
        let mut g = game(Species::Infernax);
        g.pet.stats = [STAT_MAX; 5];
        g.pet.rank = RANK_S as u8;
        g.pet.rank_wins = WINS_TO_RANK_UP - 1;
        g.rivals = vec![Rival { generation: 1, species: Species::Raptin, stats: [150; 5] }; 50];
        assert_eq!(fight(&mut g), Foe::Title("the Gatekeeper"));
    }

    #[test]
    fn a_full_pile_is_a_call_too() {
        let full_pile = || {
            let mut g = game(Species::Raptin);
            g.pet.poops = vec![(0, 0); MAX_POOPS];
            g.pet.next_poop = NOW + SETTLE_SECS; // due once the app's start-up grace is over
            (live(&mut g, NOW, SETTLE_SECS, Presence::Here), g)
        };

        // Cleaned up in time: it goes as normal, no harm done.
        let (t, mut g) = full_pile();
        let t = live(&mut g, t, CALL_SECS as u64 - 1, Presence::Here);
        assert_eq!((g.pet.mistakes, g.pet.poops.len()), (0, MAX_POOPS), "holding on");
        assert!(g.status_lines(t, false).iter().any(|l| l.starts_with("⚠ Needs cleaning up\t1s")));
        g.command(CMD_CLEAN, t);
        live(&mut g, t, 1, Presence::Here);
        assert_eq!((g.pet.mistakes, g.pet.poops.len(), g.pet.next_poop, g.pet.pile_for), (0, 1, 0, 0));

        // Time idle at the desk doesn't count, but ten minutes of ignoring it does, once.
        let (t, mut g) = full_pile();
        let t = live(&mut g, t, AWAY_AFTER - HERE_WITHIN, Presence::Idle);
        assert_eq!(g.pet.pile_for, 0);
        let happy = g.pet.happy;
        let t = live(&mut g, t, CALL_SECS as u64, Presence::Here);
        assert_eq!((g.pet.mistakes, g.pet.poops.len(), g.pet.next_poop, g.pet.pile_for), (1, MAX_POOPS, 0, 0));
        assert!(happy - g.pet.happy > 10.0, "and it's upset about it");
        live(&mut g, t, CALL_SECS as u64, Presence::Here);
        assert_eq!(g.pet.mistakes, 1, "it gave up waiting: that's the one mistake");
    }

    #[test]
    fn starting_the_app_gives_a_moment_before_an_overdue_poop() {
        let mut g = game(Species::Raptin);
        g.pet.next_poop = NOW - 3600; // came due while the app was closed
        assert!(!g.second(NOW, true, Presence::Here).contains(&Event::Poop));
        let ev: Vec<Event> = (1..=SETTLE_SECS).flat_map(|s| g.second(NOW + s, true, Presence::Here)).collect();
        assert!(ev.contains(&Event::Poop));
    }

    #[test]
    fn a_meal_takes_time_and_cant_be_doubled_up() {
        let mut g = game(Species::Raptin);
        g.pet.full = 30.0;
        g.command(CMD_FEED, NOW);
        assert_eq!(g.pet.full, 30.0, "nothing up front: it has to eat it");
        assert!(!g.allowed(CMD_FEED) && g.allowed(CMD_PLAY) && g.allowed(CMD_TRAIN));
        assert!(g.command(CMD_FEED, NOW).is_empty(), "a second helping is refused mid-meal");
        assert!(g.status_lines(NOW, false).iter().any(|l| l.starts_with("Eating")));

        let (secs, _) = run(&mut g, MEAL_SECS + 5, |g| g.care.is_none());
        assert_eq!(secs, MEAL_SECS - 1, "the meal lasts its full length");
        let expect = 30.0 + MEAL_FULL - MEAL_SECS as f32 * FULL_RATE;
        assert!((g.pet.full - expect).abs() < 0.5, "full {} expected {expect}", g.pet.full);
        assert!(g.allowed(CMD_FEED));
    }

    #[test]
    fn it_stops_eating_once_full() {
        let mut g = game(Species::Raptin);
        g.pet.full = 85.0;
        g.command(CMD_FEED, NOW);
        let (secs, _) = run(&mut g, MEAL_SECS, |g| g.care.is_none());
        assert!(secs < MEAL_SECS * 2 / 3, "done after {secs} s");
        assert!(g.pet.full > 99.0);
    }

    #[test]
    fn play_takes_time_and_costs_as_it_goes() {
        let mut g = game(Species::Raptin);
        g.pet.happy = 40.0;
        g.command(CMD_PLAY, NOW);
        assert_eq!(g.pet.happy, 40.0);
        assert!(!g.allowed(CMD_PLAY) && g.allowed(CMD_FEED));

        let (secs, ev) = run(&mut g, PLAY_SECS + 5, |g| g.care.is_none());
        assert_eq!(secs, PLAY_SECS - 1);
        let happy = 40.0 + PLAY_HAPPY - PLAY_SECS as f32 * HAPPY_RATE;
        let energy = 100.0 - PLAY_ENERGY - PLAY_SECS as f32 * TIRE_RATE;
        assert!((g.pet.happy - happy).abs() < 0.5, "happy {} expected {happy}", g.pet.happy);
        assert!((g.pet.energy - energy).abs() < 0.5, "energy {} expected {energy}", g.pet.energy);
        assert!(ev.iter().filter(|e| matches!(e, Event::Hop(_))).count() >= 3, "hops now and then");
    }

    #[test]
    fn training_battling_or_lights_out_cut_a_session_short() {
        let mut g = game(Species::Raptin);
        g.pet.full = 30.0;
        g.command(CMD_FEED, NOW);
        run(&mut g, 120, |_| false);
        let fed = g.pet.full;
        assert!(fed > 34.0, "kept what it ate: {fed}");
        g.command(CMD_TRAIN, NOW + 120);
        assert!(g.care.is_none() && g.training());

        let mut g = game(Species::Raptin);
        g.command(CMD_FEED, NOW);
        g.command(CMD_PLAY, NOW);
        assert_eq!(g.care, Some((Care::Play, PLAY_SECS)), "switching ends the meal");
        g.command(CMD_BATTLE, NOW);
        assert!(g.care.is_none() && g.battle.is_some());

        let mut g = game(Species::Raptin);
        g.command(CMD_PLAY, NOW);
        g.command(CMD_SLEEP, NOW);
        assert!(g.care.is_none() && g.pet.asleep);
    }

    #[test]
    fn it_finishes_eating_before_dozing_off_when_you_leave() {
        let mut g = game(Species::Raptin);
        g.pet.full = 30.0;
        g.command(CMD_FEED, NOW);
        for s in 0..MEAL_SECS {
            g.second(NOW + s, true, Presence::Away);
            assert!(!g.pet.asleep, "dozed off mid-meal ({s} s in)");
        }
        assert!(g.care.is_none() && g.pet.full > 60.0, "full {}", g.pet.full);
        g.second(NOW + MEAL_SECS, true, Presence::Away);
        assert!(g.pet.asleep, "then naps");
    }

    #[test]
    fn quitting_or_a_long_gap_books_the_rest_of_a_session() {
        let mut g = game(Species::Raptin);
        g.pet.full = 20.0;
        g.command(CMD_FEED, NOW);
        g.settle(NOW);
        assert!(g.care.is_none());
        assert!((g.pet.full - (20.0 + MEAL_FULL)).abs() < 0.01, "full {}", g.pet.full);

        let mut g = game(Species::Raptin);
        g.pet.happy = 50.0;
        g.command(CMD_PLAY, NOW);
        g.advance(NOW, NOW + 600, true, Presence::Here);
        assert!(g.care.is_none());
        assert!(g.pet.happy > 70.0 && g.pet.energy < 93.0, "happy {} energy {}", g.pet.happy, g.pet.energy);
    }

    #[test]
    fn play_only_costs_while_there_is_happiness_to_gain() {
        let mut p = Pet::new_at(0, NOW);
        p.happy = 99.0;
        p.energy = 50.0;
        assert!(!p.tend(Care::Play, PLAY_SECS));
        assert_eq!(p.happy, 100.0);
        assert!(p.energy > 49.0, "only the few seconds it took cost energy: {}", p.energy);
    }
}
