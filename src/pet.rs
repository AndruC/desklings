//! The persistent pet: who it is, its needs and stats, its care record, and the save file.

use crate::monster::*;
use crate::now;

pub const MAX_POOPS: usize = 3;

// Needs drain rates, in points per second.
pub const FULL_RATE: f32 = 100.0 / 5400.0; // empty in 90 min
pub const HAPPY_RATE: f32 = 100.0 / 7200.0; // empty in 2 h (faster with poop / hunger)
pub const TIRE_RATE: f32 = 100.0 / 10800.0; // tired after 3 h awake
pub const REST_RATE: f32 = 100.0 / 1800.0; // rested after 30 min of sleep
pub const DOZE_BELOW: f32 = 10.0; // falls asleep on its own under this much energy
pub const MIN_NAP: u64 = 600; // once asleep it sleeps at least this long, even with full energy
/// While you're away (app closed or just not at the computer) needs never drift below this.
pub const AWAY_FLOOR: f32 = 15.0;

/// An empty stomach, no happiness left, or a poop due with nowhere to put it is a call for
/// attention. It becomes a care mistake once it has gone unanswered for this many seconds of
/// you being at the computer (`Presence::Here`); time idle or away doesn't count.
pub const CALL_SECS: u32 = 600;
/// A need that climbs back above this ends the call for good: the next time it runs dry is a
/// new call, with the full time to answer it.
pub const RECOVERED: f32 = 25.0;
/// You're at the computer if there's been keyboard or mouse input this recently (seconds).
pub const HERE_WITHIN: u64 = 60;
/// No input for this long (screensaver, locked, stepped away) counts as away (seconds).
pub const AWAY_AFTER: u64 = 600;
/// Back at the computer, it gives you this long before it goes (seconds).
pub const SETTLE_SECS: u64 = 180;

/// Whether you're at the computer, judged by how long since the last keyboard or mouse input.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence {
    /// You're using it: calls for attention count down.
    Here,
    /// No input for a minute or more (reading, on a call, just got up): life goes on as usual,
    /// but a call doesn't count down, since you may not have seen it.
    Idle,
    /// No input for 10 minutes: it dozes off, its needs drift gently and it holds its poop.
    Away,
}

impl Presence {
    pub fn from_idle(secs: u64) -> Presence {
        match secs {
            s if s >= AWAY_AFTER => Presence::Away,
            s if s >= HERE_WITHIN => Presence::Idle,
            _ => Presence::Here,
        }
    }
}

/// What it's calling for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    Food,
    Fun,
    Cleaning,
}

impl Need {
    pub fn label(self) -> &'static str {
        match self {
            Need::Food => "Hungry: feed it",
            Need::Fun => "Unhappy: play with it",
            Need::Cleaning => "Needs cleaning up",
        }
    }

    /// The bubble over its head while it calls. The pile shows the "!" too: the poops are in plain sight.
    pub fn icon(self) -> crate::sprites::Sprite {
        match self {
            Need::Food => crate::sprites::MEAT,
            Need::Fun | Need::Cleaning => crate::sprites::BANG,
        }
    }
}

/// One second of a call for a need at level `need`: `ignored` counts the seconds you've been
/// here while it was empty. Feeding, playing or a poke stop the count but don't reset it; only
/// a real recovery does. Returns true the second the call becomes a care mistake (once a call).
fn call_second(ignored: &mut u32, need: f32, here: bool) -> bool {
    if need > RECOVERED {
        *ignored = 0;
    } else if need <= 0.0 && here && *ignored < CALL_SECS {
        *ignored += 1;
        return *ignored == CALL_SECS;
    }
    false
}

// Feeding and playing take a while: what they give (and cost) trickles in over the session.
// Short and generous enough that keeping up takes under a quarter of each hour (see the
// `upkeep_leaves_time_to_train` test), leaving most of it for training and battles.
pub const MEAL_SECS: u64 = 300;
pub const MEAL_FULL: f32 = 60.0; // over a whole meal; it stops eating once it's full
pub const PLAY_SECS: u64 = 180;
pub const PLAY_HAPPY: f32 = 50.0; // over a whole session; it stops once it's as happy as can be
pub const PLAY_ENERGY: f32 = 8.0;
pub const PLAY_FULL: f32 = 5.0;
/// A drill takes this long, so training is something it gets on with while you work. It's paid
/// for up front and pays out at the end.
pub const TRAIN_SECS: u64 = 120;

/// A meal or a play session.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Care {
    Meal,
    Play,
}

impl Care {
    pub fn secs(self) -> u64 {
        match self {
            Care::Meal => MEAL_SECS,
            Care::Play => PLAY_SECS,
        }
    }

    pub fn doing(self) -> &'static str {
        match self {
            Care::Meal => "Eating",
            Care::Play => "Playing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sleep {
    Unchanged,
    FellAsleep,
    Woke,
}

pub struct Pet {
    pub born: u64,
    pub species: Species,
    pub stage_since: u64,
    pub stats: Stats,
    pub full: f32,
    pub happy: f32,
    pub energy: f32,
    pub poops: Vec<(i32, i32)>, // screen positions of dropped poops
    pub fence: Option<i32>,     // screen x of the fence post, if one is up; outlives the pet
    pub asleep: bool,
    pub next_poop: u64, // 0 = none pending
    pub mistakes: u32,
    // Seconds you've been at the computer while it called for you: with an empty stomach, with
    // no happiness left, and with a poop due and nowhere to put it. A need's count stops at
    // CALL_SECS, which means the mistake for that call is booked; it resets once the need recovers.
    pub hungry_for: u32,
    pub sad_for: u32,
    pub pile_for: u32,
    pub wins: u32,
    pub losses: u32,
    pub rank: u8,
    pub rank_wins: u8,
    pub seen: u32, // bitmask of species ever raised; survives starting over
    pub generation: u32,
    pub life_mod: i64,      // seconds added to (or taken from) the base lifespan by how it's been raised
    pub care_day: u64,      // last day of age that was checked for a mistake-free bonus
    pub mistakes_mark: u32, // mistakes count at the start of that day
    pub asleep_since: u64,  // when it last went to sleep (not saved: a reload starts the nap afresh)
    pub waited: bool,       // already used its one "waited for you" grace period
    pub came_back: bool,    // just used it (not saved; the game shows a message)
}

const DAY: u64 = 86_400;
const BASE_LIFESPAN: u64 = 14 * DAY;
const MIN_LIFESPAN: u64 = 4 * DAY;
pub const MISTAKE_COST: i64 = 12 * 3600;
pub const OVERWORK_COST: i64 = 3 * 3600;
const GOOD_DAY_BONUS: i64 = 12 * 3600;
/// If its life runs out while you're away, it hangs on this long after you're back (once).
pub const GRACE: u64 = 3 * DAY;

impl Pet {
    /// A new egg laid at time `t`.
    pub fn new_at(seen: u32, t: u64) -> Pet {
        Pet {
            born: t,
            species: Species::Egg,
            stage_since: t,
            stats: [10; 5],
            full: 80.0,
            happy: 80.0,
            energy: 100.0,
            poops: Vec::new(),
            fence: None,
            asleep: false,
            next_poop: 0,
            mistakes: 0,
            hungry_for: 0,
            sad_for: 0,
            pile_for: 0,
            wins: 0,
            losses: 0,
            rank: 0,
            rank_wins: 0,
            seen: seen | Species::Egg.bit(),
            generation: 1,
            life_mod: 0,
            care_day: 0,
            mistakes_mark: 0,
            asleep_since: 0,
            waited: false,
            came_back: false,
        }
    }

    /// A fresh egg for the next generation, inheriting a tenth of the retiree's stats (up to +50 each).
    pub fn successor_at(&self, now: u64) -> Pet {
        let mut p = Pet::new_at(self.seen, now);
        p.generation = self.generation.saturating_add(1);
        p.fence = self.fence;
        for (s, parent) in p.stats.iter_mut().zip(self.stats) {
            *s += (parent / 10).min(50);
        }
        p
    }

    pub fn stage(&self) -> Stage {
        self.species.info().stage
    }

    /// Age at time `now`. A clock that's behind the birth time counts as no time passed.
    pub fn age_at(&self, now: u64) -> u64 {
        now.saturating_sub(self.born)
    }

    pub fn mistake(&mut self) {
        self.mistakes = self.mistakes.saturating_add(1);
        self.life_mod = self.life_mod.saturating_sub(MISTAKE_COST);
    }

    /// Total lifespan in seconds: a base that good care stretches and neglect or overwork shortens.
    pub fn lifespan(&self) -> u64 {
        (self.base_lifespan() as i64 + self.life_mod).max(MIN_LIFESPAN as i64) as u64
    }

    fn base_lifespan(&self) -> u64 {
        if self.species == Species::Grumbloo { BASE_LIFESPAN * 3 / 4 } else { BASE_LIFESPAN }
    }

    pub fn life_left_at(&self, now: u64) -> u64 {
        self.lifespan().saturating_sub(self.age_at(now))
    }

    /// In its twilight years: the last 15% of its life.
    pub fn elderly_at(&self, now: u64) -> bool {
        self.age_at(now) * 100 >= self.lifespan() * 85
    }

    pub fn elderly(&self) -> bool {
        self.elderly_at(now())
    }

    /// Called every second. Each full day of age earns extra lifespan, whether or not the app was
    /// running, except that every care mistake made since the last review spoils one day's bonus.
    pub fn review_day(&mut self, now: u64) {
        let day = self.age_at(now) / DAY;
        if day > self.care_day {
            let spoiled = self.mistakes.saturating_sub(self.mistakes_mark) as u64;
            let good_days = (day - self.care_day).saturating_sub(spoiled);
            self.life_mod += GOOD_DAY_BONUS * good_days as i64;
            self.care_day = day;
            self.mistakes_mark = self.mistakes;
        }
    }

    /// Lights out: it goes to sleep now, and naps at least MIN_NAP even if it isn't tired.
    pub fn sleep_at(&mut self, now: u64) {
        self.asleep = true;
        self.asleep_since = now;
    }

    /// One second of life: hunger, happiness and energy drift, sleep, and care mistakes.
    /// `may_doze` is false while it's busy (battling, training) so it finishes before nodding off.
    /// Away from the computer, needs drift gently, never below 15, the same as when the app is
    /// closed, and it doesn't wake up on its own. A need that runs dry only becomes a care
    /// mistake after CALL_SECS of you being here.
    pub fn live_second(&mut self, now: u64, may_doze: bool, you: Presence) -> Sleep {
        if self.stage() == Stage::Egg {
            return Sleep::Unchanged;
        }
        let away = you == Presence::Away;
        if away {
            self.full = (self.full - FULL_RATE * 0.5).max(self.full.min(AWAY_FLOOR));
            self.happy = (self.happy - HAPPY_RATE * 0.5).max(self.happy.min(AWAY_FLOOR));
        } else {
            let slow = if self.asleep { 0.5 } else { 1.0 };
            self.full = (self.full - FULL_RATE * slow).max(0.0);
            let mut sad = HAPPY_RATE * (1.0 + self.poops.len() as f32);
            if self.full < 20.0 {
                sad *= 2.0;
            }
            self.happy = (self.happy - sad * slow).max(0.0);
        }

        let mut change = Sleep::Unchanged;
        if self.asleep {
            self.energy = (self.energy + REST_RATE).min(100.0);
            if self.energy >= 100.0 && now >= self.asleep_since.saturating_add(MIN_NAP) && !away {
                self.asleep = false;
                change = Sleep::Woke;
            }
        } else {
            let tire = if self.elderly_at(now) { 1.5 } else { 1.0 };
            self.energy = (self.energy - TIRE_RATE * tire).max(0.0);
            if self.energy < DOZE_BELOW && may_doze {
                self.sleep_at(now);
                change = Sleep::FellAsleep;
            }
        }

        // Asleep, it isn't calling (and you couldn't feed or play with it anyway): the count
        // waits for it to wake up.
        let here = you == Presence::Here && !self.asleep;
        if call_second(&mut self.hungry_for, self.full, here) {
            self.mistake();
        }
        if call_second(&mut self.sad_for, self.happy, here) {
            self.mistake();
        }
        change
    }

    /// What it's calling for right now, if anything, and the seconds left to answer: hunger,
    /// unhappiness, a full pile. With several, the most urgent. Asleep, it isn't calling.
    pub fn call_left_at(&self, now: u64) -> Option<(Need, u32)> {
        if self.asleep {
            return None;
        }
        let need = |v: f32, ignored: u32| (v <= 0.0 && ignored < CALL_SECS).then(|| CALL_SECS - ignored);
        let pile = self.poop_due_at(now) && self.poops.len() >= MAX_POOPS;
        [
            (Need::Food, need(self.full, self.hungry_for)),
            (Need::Fun, need(self.happy, self.sad_for)),
            (Need::Cleaning, pile.then(|| CALL_SECS.saturating_sub(self.pile_for))),
        ]
        .into_iter()
        .filter_map(|(what, left)| Some((what, left?)))
        .min_by_key(|&(_, left)| left)
    }

    pub fn poop_due_at(&self, now: u64) -> bool {
        self.next_poop != 0 && now >= self.next_poop
    }

    /// `secs` seconds of a meal or play session. Returns whether there's still anything to gain
    /// (it isn't full, or isn't as happy as can be, yet).
    pub fn tend(&mut self, care: Care, secs: u64) -> bool {
        let per_sec = |whole: f32| whole / care.secs() as f32;
        match care {
            Care::Meal => {
                self.full = (self.full + secs as f32 * per_sec(MEAL_FULL)).min(100.0);
                self.full < 100.0
            }
            Care::Play => {
                // Only the seconds it takes to top up happiness cost anything.
                let n = (secs as f32).min(((100.0 - self.happy) / per_sec(PLAY_HAPPY)).ceil());
                self.happy = (self.happy + n * per_sec(PLAY_HAPPY)).min(100.0);
                self.energy = (self.energy - n * per_sec(PLAY_ENERGY)).max(0.0);
                self.full = (self.full - n * per_sec(PLAY_FULL)).max(0.0);
                self.happy < 100.0
            }
        }
    }

    /// Books a battle result. Returns the new rank if this win earned a promotion.
    pub fn record_battle(&mut self, won: bool) -> Option<u8> {
        if !won {
            self.losses = self.losses.saturating_add(1);
            self.happy = (self.happy - 8.0).max(0.0);
            return None;
        }
        self.wins = self.wins.saturating_add(1);
        self.happy = (self.happy + 10.0).min(100.0);
        if self.rank as usize >= RANKS.len() - 1 {
            return None; // already at the top: nothing left to count towards
        }
        self.rank_wins += 1;
        if self.rank_wins < WINS_TO_RANK_UP {
            return None;
        }
        self.rank += 1;
        self.rank_wins = 0;
        Some(self.rank)
    }

    /// Needs drift for time the pet wasn't being simulated (app closed, PC asleep): half-speed drain
    /// that never starves it below 15, and a long enough gap counts as a full night's sleep.
    pub fn catch_up(&mut self, secs: u64) {
        if self.stage() == Stage::Egg {
            return;
        }
        let away = secs as f32;
        self.full = (self.full - away * FULL_RATE * 0.5).max(self.full.min(AWAY_FLOOR));
        self.happy = (self.happy - away * HAPPY_RATE * 0.5).max(self.happy.min(AWAY_FLOOR));
        if secs > 1800 {
            self.energy = 100.0;
            self.asleep = false;
        }
    }

    /// After time away from `left` to `now`: if its life ran out in the meantime, it waits for
    /// you, with GRACE left to say goodbye. Only once per monster, so it can't be stretched
    /// forever by closing the app. Returns whether it waited.
    pub fn welcome_back(&mut self, left: u64, now: u64) -> bool {
        if self.waited || self.life_left_at(left) == 0 || self.life_left_at(now) >= GRACE {
            return false;
        }
        // Its life now ends GRACE from now, however long ago it would have ended.
        self.life_mod = (self.age_at(now) + GRACE) as i64 - self.base_lifespan() as i64;
        self.waited = true;
        self.came_back = true;
        true
    }

    fn dir() -> Option<std::path::PathBuf> {
        Pet::resolve_dir(std::path::Path::new(&std::env::var_os("APPDATA")?))
    }

    /// The save folder under `appdata`, moving one left by the project's original name.
    fn resolve_dir(appdata: &std::path::Path) -> Option<std::path::PathBuf> {
        let dir = appdata.join("desklings");
        let old = appdata.join("digidesktop"); // the project's original name
        if !dir.exists() && old.exists() && std::fs::rename(&old, &dir).is_err() {
            return Some(old); // couldn't move it: keep using it rather than orphaning the save
        }
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// Adds this monster to the Hall of Fame file, once: each line ends with a hidden ` #<born>`
    /// tag so a retirement interrupted before the save is not recorded twice. Returns false if
    /// the file couldn't be written.
    pub fn enshrine(&self, now: u64) -> bool {
        Pet::dir().is_some_and(|d| self.enshrine_in(&d, now))
    }

    fn enshrine_in(&self, dir: &std::path::Path, now: u64) -> bool {
        use std::io::Write;
        let path = dir.join(HALL_FILE);
        let tag = format!(" #{}", self.born);
        // If the file exists but can't be read, don't append: it might already hold this entry.
        let Some(existing) = read_text(&path) else { return false };
        if existing.lines().any(|l| l.ends_with(&tag)) {
            return true;
        }
        let info = self.species.info();
        let line = format!(
            "Gen {} · {} ({}) · lived {}d · Rank {} · {}W {}L · stats {} (total {}){tag}\n",
            self.generation,
            info.name,
            info.stage.name(),
            self.age_at(now) / DAY,
            RANKS[self.rank as usize],
            self.wins,
            self.losses,
            self.stats.map(|v| v.to_string()).join("/"),
            total(&self.stats),
        );
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .is_ok()
    }

    /// The most recent Hall of Fame entries, newest first.
    pub fn hall_of_fame(limit: usize) -> Vec<String> {
        Pet::dir().map(|d| Pet::hall_of_fame_in(&d, limit)).unwrap_or_default()
    }

    fn hall_of_fame_in(dir: &std::path::Path, limit: usize) -> Vec<String> {
        let text = read_text(&dir.join(HALL_FILE)).unwrap_or_default();
        let shown = |l: &str| l.rsplit_once(" #").map_or(l, |(entry, _)| entry).to_string();
        text.lines().rev().take(limit).map(shown).collect()
    }

    /// Every retired monster that can still come back for a rematch, oldest first.
    pub fn rivals() -> Vec<Rival> {
        Pet::dir().map(|d| Pet::rivals_in(&d)).unwrap_or_default()
    }

    fn rivals_in(dir: &std::path::Path) -> Vec<Rival> {
        read_text(&dir.join(HALL_FILE)).unwrap_or_default().lines().filter_map(Rival::parse).collect()
    }

    /// Writes the save to a temp file, flushes it to disk, then swaps it in, so a crash or power
    /// cut leaves either the old save or the new one. Returns false if it couldn't save.
    pub fn save(&self, x: f32) -> bool {
        Pet::dir().is_some_and(|d| self.save_in(&d, x, now()))
    }

    fn save_in(&self, dir: &std::path::Path, x: f32, now: u64) -> bool {
        use std::io::Write;
        let path = dir.join(SAVE_FILE);
        let tmp = path.with_extension("tmp");
        let written = std::fs::File::create(&tmp).and_then(|mut f| {
            f.write_all(self.serialize(x, now).as_bytes())?;
            f.sync_all()
        });
        written.is_ok() && std::fs::rename(&tmp, &path).is_ok()
    }

    pub fn serialize(&self, x: f32, now: u64) -> String {
        let poops: Vec<String> = self.poops.iter().map(|(x, y)| format!("{x}:{y}")).collect();
        let stats: Vec<String> = self.stats.iter().map(|v| v.to_string()).collect();
        format!(
            "born={}\nspecies={}\nstage_since={}\nstats={}\nfull={}\nhappy={}\nenergy={}\npoops={}\nasleep={}\n\
             next_poop={}\nmistakes={}\ncalls={},{},{}\nwins={}\nlosses={}\nrank={}\nrank_wins={}\nseen={}\n\
             generation={}\nlife_mod={}\ncare_day={}\nmistakes_mark={}\nwaited={}\nfence={}\nx={}\nsaved={}\n",
            self.born,
            self.species.info().name,
            self.stage_since,
            stats.join(","),
            self.full,
            self.happy,
            self.energy,
            poops.join(","),
            self.asleep as u8,
            self.next_poop,
            self.mistakes,
            self.hungry_for,
            self.sad_for,
            self.pile_for,
            self.wins,
            self.losses,
            self.rank,
            self.rank_wins,
            self.seen,
            self.generation,
            self.life_mod,
            self.care_day,
            self.mistakes_mark,
            self.waited as u8,
            self.fence.map(|f| f.to_string()).unwrap_or_default(),
            x,
            now
        )
    }

    /// Parses a save file. Missing keys fall back to defaults so older saves keep loading, but a
    /// file that looks damaged is an error: cut off, a value that doesn't parse, or an unknown
    /// species. Times are kept exactly as saved even if the clock is currently behind them: ages
    /// and timers just treat that as no time passed until the clock catches up.
    pub fn parse(text: &str, now: u64) -> Result<(Pet, Option<f32>), String> {
        fn val<T: std::str::FromStr>(k: &str, v: &str) -> Result<T, String> {
            v.parse().map_err(|_| format!("bad {k}= value {v:?}"))
        }
        fn need(k: &str, v: &str) -> Result<f32, String> {
            let f: f32 = val(k, v)?;
            if f.is_finite() { Ok(f.clamp(0.0, 100.0)) } else { Err(format!("bad {k}= value {v:?}")) }
        }
        // Editors like Notepad add an invisible byte-order mark; it isn't part of the data.
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        // Every save ends with `saved=...` and a newline; anything else was cut off mid-write.
        if !text.ends_with('\n') {
            return Err("file ends mid-line (truncated?)".into());
        }
        let mut p = Pet::new_at(0, now);
        let (mut born, mut species, mut seen, mut x, mut saved) = (None, None, None, None, None);
        let mut has_lifespan = false;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "born" => born = Some(val::<u64>(k, v)?),
                "species" => species = Some(Species::from_name(v).ok_or_else(|| format!("unknown species {v:?}"))?),
                "stage_since" => p.stage_since = val(k, v)?,
                "stats" => {
                    let s = v.split(',').map(|n| val::<u16>(k, n)).collect::<Result<Vec<_>, _>>()?;
                    if s.len() != 5 {
                        return Err(format!("stats= has {} values, not 5", s.len()));
                    }
                    for (dst, src) in p.stats.iter_mut().zip(s) {
                        *dst = src.min(STAT_MAX);
                    }
                }
                "full" => p.full = need(k, v)?,
                "happy" => p.happy = need(k, v)?,
                "energy" => p.energy = need(k, v)?,
                // The very first save format stored just a count, with no positions to restore.
                "poops" if v.is_empty() || (!v.contains(':') && v.parse::<u8>().is_ok()) => p.poops.clear(),
                "poops" => {
                    p.poops = v
                        .split(',')
                        .map(|xy| {
                            let (x, y) = xy.split_once(':').ok_or_else(|| format!("bad poops= entry {xy:?}"))?;
                            Ok((val(k, x)?, val(k, y)?))
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    p.poops.truncate(MAX_POOPS);
                }
                "asleep" => p.asleep = val::<u8>(k, v)? != 0,
                "fence" => p.fence = if v.is_empty() { None } else { Some(val(k, v)?) },
                "next_poop" => p.next_poop = val(k, v)?,
                "mistakes" => p.mistakes = val(k, v)?,
                // Saves from before calls: a flag meant the mistake for that empty need was booked.
                "flags" => {
                    let f: u8 = val(k, v)?;
                    p.hungry_for = if f & 1 != 0 { CALL_SECS } else { 0 };
                    p.sad_for = if f & 2 != 0 { CALL_SECS } else { 0 };
                }
                "calls" => {
                    let c = v.split(',').map(|n| val::<u32>(k, n)).collect::<Result<Vec<_>, _>>()?;
                    let [h, s, pile] = c[..] else { return Err(format!("calls= has {} values, not 3", c.len())) };
                    (p.hungry_for, p.sad_for, p.pile_for) = (h.min(CALL_SECS), s.min(CALL_SECS), pile.min(CALL_SECS));
                }
                "wins" => p.wins = val(k, v)?,
                "losses" => p.losses = val(k, v)?,
                "rank" => p.rank = val::<u8>(k, v)?.min(RANKS.len() as u8 - 1),
                "rank_wins" => p.rank_wins = val(k, v)?,
                "seen" => seen = Some(val(k, v)?),
                "generation" => p.generation = val::<u32>(k, v)?.max(1),
                "life_mod" => {
                    p.life_mod = val(k, v)?;
                    has_lifespan = true;
                }
                "care_day" => p.care_day = val(k, v)?,
                "mistakes_mark" => p.mistakes_mark = val(k, v)?,
                "waited" => p.waited = val::<u8>(k, v)? != 0,
                "x" => {
                    let f: f32 = val(k, v)?;
                    if !f.is_finite() {
                        return Err(format!("bad x= value {v:?}"));
                    }
                    x = Some(f);
                }
                "saved" => saved = Some(val::<u64>(k, v)?),
                _ => {}
            }
        }

        let saved = saved.ok_or("no saved= line (file truncated?)")?;
        p.born = born.ok_or("no born= line")?;

        // Values of the right type but absurd size (hand edits, corruption) are damage too:
        // left in, they'd overflow timers and counters. Times may be somewhat ahead of `saved`
        // (the clock can be set back), but not by a year.
        let year = 365 * DAY;
        let ranges = [
            (p.born <= saved.saturating_add(year), "born="),
            (p.stage_since <= saved.saturating_add(year), "stage_since="),
            (p.next_poop <= saved.saturating_add(year), "next_poop="),
            (p.rank_wins < WINS_TO_RANK_UP, "rank_wins="),
            (p.generation <= 1_000_000, "generation="),
            (p.life_mod.unsigned_abs() <= 1000 * DAY, "life_mod="),
            (p.care_day <= 100_000, "care_day="),
            (p.mistakes.max(p.mistakes_mark).max(p.wins).max(p.losses) <= 10_000_000, "a counter"),
        ];
        if let Some((_, what)) = ranges.iter().find(|(ok, _)| !ok) {
            return Err(format!("{what} out of range"));
        }
        p.species = match species {
            Some(s) => s,
            // Saves from before evolution paths: carry on as whatever its age implies.
            None => {
                p.stage_since = now;
                match now.saturating_sub(p.born) {
                    0..60 => Species::Egg,
                    60..660 => Species::Blip,
                    660..4260 => Species::Blop,
                    _ => Species::Raptin,
                }
            }
        };
        p.seen = seen.unwrap_or_else(|| {
            let line = [Species::Egg, Species::Blip, Species::Blop];
            line.iter().filter(|s| s.info().stage <= p.stage()).fold(p.species.bit(), |m, s| m | s.bit())
        });
        if !has_lifespan {
            // Saved before lifespans existed: start its lifespan from today rather than charging
            // it for its whole past (an old pet would otherwise retire the moment it loads).
            let age = p.age_at(now);
            p.life_mod = age as i64;
            p.care_day = age / DAY;
        }
        p.catch_up(now.saturating_sub(saved));
        p.review_day(now); // credit the days away first...
        p.welcome_back(saved, now); // ...then see whether it still needed to wait
        if p.asleep {
            p.asleep_since = now; // a nap in progress starts afresh rather than ending at once
        }
        Ok((p, x))
    }

    /// Loads the saved pet.
    ///
    /// - No save file: a new egg.
    /// - A damaged save is kept aside as `state.bad.<time>.txt` and a new egg starts, keeping the
    ///   collection if it can be read; `Damaged` carries the message for the player.
    /// - A save that exists but can't be read (locked by another program, permissions) is
    ///   `Unreadable`: the caller must not start, or its autosave would overwrite the real save.
    pub fn load() -> Loaded {
        match Pet::dir() {
            Some(d) => Pet::load_from(&d, now()),
            None => Loaded::Fresh,
        }
    }

    fn load_from(dir: &std::path::Path, now: u64) -> Loaded {
        let path = dir.join(SAVE_FILE);
        let mut tries = 0;
        let bytes = loop {
            match std::fs::read(&path) {
                Ok(b) => break b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Fresh,
                // Antivirus and backup tools hold files briefly; give them a moment.
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                Err(e) => return Loaded::Unreadable(format!("{} ({e})", path.display())),
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        let parsed = if text.contains('\u{FFFD}') {
            Err("unreadable characters in the file".to_string())
        } else {
            Pet::parse(&text, now)
        };
        match parsed {
            Ok((p, x)) => Loaded::Ok(p, x),
            Err(why) => {
                // Keep every damaged save under its own name; copying works even if moving doesn't.
                // Never reuse a name: an earlier backup might hold the only good copy.
                let bad = (0..)
                    .map(|i| dir.join(if i == 0 { format!("state.bad.{now}.txt") } else { format!("state.bad.{now}-{i}.txt") }))
                    .find(|b| !b.exists())
                    .expect("some name is free");
                let kept = std::fs::rename(&path, &bad).is_ok() || std::fs::copy(&path, &bad).is_ok();
                let seen = text.lines().find_map(|l| l.strip_prefix("seen=")?.parse().ok()).unwrap_or(0);
                if !kept {
                    // Starting fresh now would overwrite the only copy at the next autosave.
                    return Loaded::Unreadable(format!("{} is damaged ({why}) and couldn't be backed up", path.display()));
                }
                let note = format!("Save file was damaged ({why}); kept a copy as {}.", bad.file_name().unwrap_or_default().to_string_lossy());
                Loaded::Damaged(Pet::new_at(seen, now), note)
            }
        }
    }
}

/// A retired monster from the Hall of Fame, as strong as it was when it retired.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rival {
    pub generation: u32,
    pub species: Species,
    pub stats: Stats,
}

impl Rival {
    /// Reads one Hall of Fame line, as `enshrine` writes it:
    /// `Gen 2 · Pyrorex (Champion) · ... · stats 1/2/3/4/5 (total 15) #123`. Lines it can't make
    /// sense of (older formats, hand edits) are skipped rather than treated as damage.
    pub fn parse(line: &str) -> Option<Rival> {
        let mut parts = line.split(" · ");
        let generation = parts.next()?.strip_prefix("Gen ")?.parse().ok()?;
        let species = Species::from_name(parts.next()?.split(" (").next()?)?;
        let stats = parts.find_map(|p| p.strip_prefix("stats "))?.split(' ').next()?;
        let stats: Vec<u16> = stats.split('/').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let stats: Stats = stats.try_into().ok()?;
        Some(Rival { generation, species, stats: stats.map(|v| v.min(STAT_MAX)) })
    }
}

const SAVE_FILE: &str = "state.txt";
const HALL_FILE: &str = "halloffame.txt";

/// Reads a text file, tolerating bytes that aren't UTF-8 (e.g. re-saved as ANSI by an editor).
/// A missing file reads as empty; any other error is None.
fn read_text(path: &std::path::Path) -> Option<String> {
    match std::fs::read(path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    }
}

pub enum Loaded {
    Fresh,
    Ok(Pet, Option<f32>),
    Damaged(Pet, String),
    Unreadable(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successor_inherits_a_tenth_capped() {
        let mut p = Pet::new_at(0, NOW);
        p.stats = [999, 300, 45, 0, 120];
        p.generation = 3;
        let kid = p.successor_at(NOW);
        assert_eq!(kid.stats, [60, 40, 14, 10, 22]);
        assert_eq!(kid.generation, 4);
        assert_eq!(kid.species, Species::Egg);
    }

    #[test]
    fn care_changes_lifespan() {
        let mut p = Pet::new_at(0, NOW);
        let base = p.lifespan();
        p.mistake();
        p.mistake();
        assert_eq!(p.lifespan(), base - 2 * MISTAKE_COST as u64);
        for _ in 0..100 {
            p.mistake();
        }
        assert_eq!(p.lifespan(), MIN_LIFESPAN);
    }

    const NOW: u64 = 1_800_000_000;

    fn sample() -> Pet {
        let mut p = Pet::new_at(0b1011, NOW);
        p.born = NOW - 3 * DAY;
        p.species = Species::Mystifur;
        p.stage_since = NOW - DAY;
        p.stats = [70, 50, 60, 90, 140];
        p.full = 42.5;
        p.happy = 77.0;
        p.energy = 31.0;
        p.poops = vec![(100, 200), (-50, 1300)];
        p.fence = Some(-420);
        p.asleep = true;
        p.next_poop = NOW + 99;
        p.mistakes = 2;
        p.hungry_for = CALL_SECS;
        p.sad_for = 123;
        p.pile_for = 45;
        p.wins = 7;
        p.losses = 3;
        p.rank = 2;
        p.rank_wins = 2;
        p.generation = 4;
        p.life_mod = -3600;
        p.care_day = 3;
        p.mistakes_mark = 2;
        p
    }

    #[test]
    fn save_round_trips() {
        let a = sample();
        let (b, x) = Pet::parse(&a.serialize(123.0, NOW), NOW).unwrap();
        assert_eq!(x, Some(123.0));
        assert_eq!(a.serialize(123.0, NOW), b.serialize(123.0, NOW));
        // Spot-check fields directly too, in case serialize and parse both forget one.
        assert_eq!((b.species, b.stats, b.wins, b.rank, b.generation), (Species::Mystifur, [70, 50, 60, 90, 140], 7, 2, 4));
        assert_eq!((b.poops.clone(), b.asleep, b.life_mod, b.seen), (vec![(100, 200), (-50, 1300)], true, -3600, 0b1011));
        assert_eq!((b.hungry_for, b.sad_for, b.pile_for), (CALL_SECS, 123, 45));
        assert_eq!((b.rank_wins, b.mistakes, b.mistakes_mark, b.care_day, b.losses, b.next_poop), (2, 2, 2, 3, 3, NOW + 99));
        assert_eq!(b.fence, Some(-420));
        let no_fence = Pet { fence: None, ..sample() };
        assert_eq!(Pet::parse(&no_fence.serialize(0.0, NOW), NOW).unwrap().0.fence, None);
        assert!(Pet::parse(&a.serialize(0.0, NOW).replace("fence=-420", "fence=x"), NOW).is_err(), "a garbled fence is damage");
        assert_eq!(a.successor_at(NOW).fence, Some(-420), "the fence stays up for the next generation");
    }

    #[test]
    fn cut_inside_the_last_line_is_rejected() {
        let text = sample().serialize(0.0, NOW);
        let mid = text.find("saved=").unwrap() + 9;
        assert!(Pet::parse(&text[..mid], NOW).is_err(), "saved= cut mid-number must not load");
        assert!(Pet::parse(text.trim_end(), NOW).is_err(), "missing final newline");
    }

    #[test]
    fn busy_pet_stays_awake_until_done() {
        let mut p = sample();
        p.asleep = false;
        p.energy = DOZE_BELOW - 1.0;
        assert_eq!(p.live_second(NOW, false, Presence::Here), Sleep::Unchanged);
        assert!(!p.asleep);
        assert_eq!(p.live_second(NOW, true, Presence::Here), Sleep::FellAsleep);
        assert!(p.asleep);
        p.energy = 99.99;
        assert_eq!(p.live_second(NOW + MIN_NAP, true, Presence::Here), Sleep::Woke);
        assert_eq!(p.energy, 100.0);
    }

    /// A pet with one need about to run dry and the other comfortably full, no poop, wide awake.
    fn about_to_run_dry(hungry: bool) -> Pet {
        let mut p = sample();
        p.asleep = false;
        p.energy = 100.0;
        p.poops.clear();
        (p.full, p.happy) = if hungry { (0.001, 100.0) } else { (100.0, 0.001) };
        (p.hungry_for, p.sad_for) = (0, 0);
        p
    }

    #[test]
    fn an_empty_need_is_one_mistake_once_ignored_long_enough() {
        for hungry in [true, false] {
            let mut p = about_to_run_dry(hungry);
            let before = p.mistakes;
            for _ in 0..CALL_SECS - 1 {
                p.live_second(NOW, true, Presence::Here);
            }
            assert_eq!(p.mistakes, before, "still time to answer (hungry: {hungry})");
            p.live_second(NOW, true, Presence::Here);
            assert_eq!(p.mistakes, before + 1, "left unanswered too long (hungry: {hungry})");
            for _ in 0..CALL_SECS {
                p.live_second(NOW, true, Presence::Here);
            }
            assert_eq!(p.mistakes, before + 1, "one mistake per call (hungry: {hungry})");
            if hungry { p.full = 50.0 } else { p.happy = 50.0 }
            p.live_second(NOW, true, Presence::Here);
            assert_eq!((p.hungry_for, p.sad_for), (0, 0), "a real recovery ends the call");
        }
    }

    #[test]
    fn a_call_only_counts_down_while_you_are_here() {
        let mut p = about_to_run_dry(true);
        let before = p.mistakes;
        for _ in 0..3600 {
            p.live_second(NOW, false, Presence::Idle);
        }
        for _ in 0..8 * 3600 {
            p.live_second(NOW, false, Presence::Away);
        }
        assert_eq!(p.full, 0.0, "away doesn't refill it either");
        assert_eq!((p.hungry_for, p.mistakes), (0, before), "nobody was here to see it call");

        // A snack or a poke pauses the count; it doesn't buy a fresh ten minutes.
        p.hungry_for = 300;
        p.full = 10.0;
        p.live_second(NOW, false, Presence::Here);
        assert_eq!(p.hungry_for, 300);
        p.full = 0.0;
        p.live_second(NOW, false, Presence::Here);
        assert_eq!(p.hungry_for, 301);
    }

    #[test]
    fn a_sleeping_monster_doesnt_call() {
        let mut p = about_to_run_dry(true);
        p.energy = 0.0; // a long nap ahead
        p.sleep_at(NOW);
        p.hungry_for = 300;
        let before = p.mistakes;
        for s in 1..=2 * CALL_SECS as u64 {
            p.live_second(NOW + s, true, Presence::Here);
        }
        assert!(p.asleep && p.full == 0.0, "still napping, on an empty stomach");
        assert_eq!((p.hungry_for, p.mistakes), (300, before), "you can't feed it while it sleeps");
        assert_eq!(p.call_left_at(NOW), None);

        p.asleep = false;
        p.live_second(NOW + 1, false, Presence::Here);
        assert_eq!(p.hungry_for, 301, "awake, the call picks up where it left off");
        assert_eq!(p.call_left_at(NOW), Some((Need::Food, CALL_SECS - 301)));
    }

    #[test]
    fn the_call_named_is_the_one_running_out() {
        let mut p = about_to_run_dry(false);
        p.full = 10.0; // low, but it's the empty happiness that's calling
        p.live_second(NOW, false, Presence::Here);
        assert_eq!(p.call_left_at(NOW).map(|(need, _)| need), Some(Need::Fun));

        (p.full, p.hungry_for, p.sad_for) = (0.0, 100, 300);
        assert_eq!(p.call_left_at(NOW), Some((Need::Fun, CALL_SECS - 300)), "both calling: the closer one");
        assert_eq!(Need::Food.icon(), crate::sprites::MEAT);
    }

    #[test]
    fn presence_comes_from_time_since_the_last_input() {
        assert_eq!(Presence::from_idle(0), Presence::Here);
        assert_eq!(Presence::from_idle(HERE_WITHIN - 1), Presence::Here);
        assert_eq!(Presence::from_idle(HERE_WITHIN), Presence::Idle);
        assert_eq!(Presence::from_idle(AWAY_AFTER - 1), Presence::Idle);
        assert_eq!(Presence::from_idle(AWAY_AFTER), Presence::Away);
    }

    #[test]
    fn saves_from_before_calls_keep_their_booked_mistakes() {
        let text = sample().serialize(0.0, NOW).replace(&format!("calls={CALL_SECS},123,45"), "flags=2");
        let (p, _) = Pet::parse(&text, NOW).unwrap();
        assert_eq!((p.hungry_for, p.sad_for, p.pile_for), (0, CALL_SECS, 0), "sulking already counted");
        let clamped = sample().serialize(0.0, NOW).replace(&format!("calls={CALL_SECS},123,45"), "calls=99999,1,2");
        assert_eq!(Pet::parse(&clamped, NOW).unwrap().0.hungry_for, CALL_SECS);
    }

    #[test]
    fn rank_stops_counting_at_the_top() {
        let mut p = sample();
        p.rank = 0;
        p.rank_wins = 0;
        assert_eq!(p.record_battle(true), None);
        assert_eq!(p.record_battle(true), None);
        assert_eq!(p.record_battle(true), Some(1));
        assert_eq!(p.rank_wins, 0);
        p.rank = (RANKS.len() - 1) as u8;
        for _ in 0..300 {
            assert_eq!(p.record_battle(true), None);
        }
        assert_eq!(p.rank_wins, 0, "no progress counter at max rank");
        let losses = p.losses;
        p.record_battle(false);
        assert_eq!(p.losses, losses + 1);
    }

    #[test]
    fn truncated_or_garbage_saves_are_rejected() {
        let text = sample().serialize(0.0, NOW);
        let cut = &text[..text.find("saved=").unwrap()];
        assert!(Pet::parse(cut, NOW).is_err(), "cut-off file must not load");
        assert!(Pet::parse("", NOW).is_err());
        assert!(Pet::parse("born=17", NOW).is_err());
        let renamed = text.replace("species=Mystifur", "species=Mystimon");
        assert!(Pet::parse(&renamed, NOW).is_err(), "unknown species must not be treated as a legacy save");
    }

    #[test]
    fn legacy_save_still_loads() {
        // The very first save format: no species, stats or record.
        let born = NOW - 2 * 3600;
        let text = format!("born={born}
full=50
happy=60
energy=70
poops=10:20
asleep=0
next_poop=0
x=5
saved={NOW}
");
        let (p, x) = Pet::parse(&text, NOW).unwrap();
        assert_eq!(p.species, Species::Raptin);
        assert_eq!(p.stats, [10; 5]);
        assert_eq!(p.poops, vec![(10, 20)]);
        assert_eq!(x, Some(5.0));
        assert_ne!(p.seen & Species::Blop.bit(), 0);
    }

    #[test]
    fn loaded_values_are_clamped() {
        let text = sample().serialize(0.0, NOW).replace("stats=70,50,60,90,140", "stats=1200,5,65535,0,999").replace("happy=77", "happy=-5");
        let (p, _) = Pet::parse(&text, NOW).unwrap();
        assert_eq!(p.stats, [999, 5, 999, 0, 999]);
        assert_eq!(p.happy, 0.0);
    }

    #[test]
    fn present_but_garbled_values_are_damage() {
        let text = sample().serialize(0.0, NOW);
        for (from, to) in [
            ("stats=70,50,60,90,140", "stats=70,50,60,9O,140"),
            ("stats=70,50,60,90,140", "stats=70,50,60,90"),
            ("generation=4", "generation=4x"),
            ("full=42.5", "full=NaN"),
            ("wins=7", "wins=seven"),
            ("asleep=1", "asleep=yes"),
            ("calls=600,123,45", "calls=600,123"),
            ("calls=600,123,45", "calls=600,-1,45"),
            ("poops=100:200,-50:1300", "poops=100:200,-50"),
        ] {
            assert!(Pet::parse(&text.replace(from, to), NOW).is_err(), "{to} should be rejected");
        }
    }

    #[test]
    fn clock_set_back_is_not_damage_and_doesnt_age_it() {
        let text = sample().serialize(0.0, NOW);
        let behind = NOW - 5 * DAY;
        let (p, _) = Pet::parse(&text, behind).expect("a clock behind the save must still load");
        assert_eq!(p.born, NOW - 3 * DAY, "birth time kept exactly as saved");
        assert_eq!(p.stage_since, NOW - DAY);
        assert_eq!(p.age_at(behind), 0, "clock behind: no time has passed");
        // Saved while the clock was wrong, then loaded once it's fixed: true age, not age + skew.
        let (again, _) = Pet::parse(&p.serialize(0.0, behind), NOW).unwrap();
        assert_eq!(again.age_at(NOW), 3 * DAY);
    }

    #[test]
    fn absurd_values_are_damage_not_overflow() {
        let text = sample().serialize(0.0, NOW);
        for (from, to) in [
            (format!("stage_since={}", NOW - DAY), "stage_since=18446744073709551605".to_string()),
            (format!("born={}", NOW - 3 * DAY), "born=18446744073709551605".to_string()),
            ("rank_wins=2".to_string(), "rank_wins=255".to_string()),
            ("generation=4".to_string(), "generation=4294967295".to_string()),
            ("life_mod=-3600".to_string(), "life_mod=-9223372036854775807".to_string()),
            ("wins=7".to_string(), "wins=4294967295".to_string()),
            ("x=0".to_string(), "x=NaN".to_string()),
        ] {
            assert!(text.contains(&from), "fixture lacks {from}");
            assert!(Pet::parse(&text.replace(&from, &to), NOW).is_err(), "{to} should be rejected");
        }
        // A clock set back a few days is still fine (see clock_set_back_is_not_damage...).
        let behind = text.replace(&format!("saved={NOW}"), &format!("saved={}", NOW - 5 * DAY));
        assert!(Pet::parse(&behind, NOW).is_ok());
    }

    #[test]
    fn very_old_saves_get_a_fresh_lifespan() {
        let born = NOW - 30 * DAY; // the first save format had no lifespan at all
        let text = format!("born={born}\nfull=50\nhappy=60\nenergy=70\npoops=\nasleep=0\nnext_poop=0\nx=5\nsaved={NOW}\n");
        let (p, _) = Pet::parse(&text, NOW).unwrap();
        assert!(p.life_left_at(NOW) >= BASE_LIFESPAN, "a 30-day-old legacy pet must not retire on load");
        assert_eq!(p.care_day, 30, "and doesn't get 30 days of back-pay bonuses either");
        let mut q = p;
        q.review_day(NOW);
        assert_eq!(q.life_left_at(NOW), BASE_LIFESPAN);
    }

    #[test]
    fn lights_out_at_full_energy_still_naps() {
        let mut p = sample();
        p.asleep = false;
        p.energy = 100.0;
        p.sleep_at(NOW);
        assert_eq!(p.live_second(NOW + 1, true, Presence::Here), Sleep::Unchanged, "mustn't pop awake at once");
        assert!(p.asleep);
        assert_eq!(p.live_second(NOW + MIN_NAP, true, Presence::Here), Sleep::Woke);
    }

    #[test]
    fn successor_is_born_now_and_generation_never_wraps() {
        let mut p = sample();
        p.generation = u32::MAX;
        let kid = p.successor_at(NOW + 7);
        assert_eq!((kid.born, kid.stage_since, kid.generation), (NOW + 7, NOW + 7, u32::MAX));
    }

    #[test]
    fn hall_of_fame_text_survives_an_ansi_resave() {
        let dir = std::env::temp_dir().join(format!("desklings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("halloffame.txt");
        // "Gen 1 · Raptin ... #123" written back by an editor as Windows-1252: '·' is byte 0xB7.
        std::fs::write(&file, b"Gen 1 \xB7 Raptin (Rookie) #123\n").unwrap();
        let text = read_text(&file).expect("readable");
        assert!(text.lines().any(|l| l.ends_with(" #123")), "dedupe tag still found: {text:?}");
        assert_eq!(read_text(&dir.join("missing.txt")), Some(String::new()), "missing file reads as empty");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_waits_for_you_once() {
        // A 10-day-old pet, saved, then the app stays closed for 30 days.
        let mut p = sample();
        p.born = NOW - 10 * DAY;
        p.life_mod = 0;
        let back = NOW + 30 * DAY;
        let (q, _) = Pet::parse(&p.serialize(0.0, NOW), back).unwrap();
        assert_eq!(q.life_left_at(back), GRACE, "it hung on for a goodbye");
        assert!(q.waited && q.came_back);
        // Away for long again (good days still count, so it takes a while): no second reprieve.
        let later = back + 30 * DAY;
        let (r, _) = Pet::parse(&q.serialize(0.0, back), later).unwrap();
        assert_eq!(r.life_left_at(later), 0);
        assert!(!r.came_back);
        // Even a heavily neglected one (lifespan at its floor) gets the full grace.
        let mut neglected = sample();
        neglected.born = NOW - 2 * DAY; // still alive when you left (4-day floor)
        neglected.life_mod = -100 * DAY as i64;
        assert!(neglected.welcome_back(NOW, NOW + 30 * DAY));
        assert_eq!(neglected.life_left_at(NOW + 30 * DAY), GRACE);
        // A short absence with plenty of life left changes nothing.
        let mut young = sample();
        young.born = NOW - DAY;
        assert!(!young.welcome_back(NOW, NOW + DAY));
        assert!(!young.waited);
    }

    #[test]
    fn a_nap_survives_a_reload() {
        let mut p = sample();
        p.asleep = false;
        p.energy = 100.0;
        p.sleep_at(NOW);
        let (mut q, _) = Pet::parse(&p.serialize(0.0, NOW), NOW + 1).unwrap();
        assert!(q.asleep);
        assert_eq!(q.live_second(NOW + 2, true, Presence::Here), Sleep::Unchanged, "mustn't wake the moment it's loaded");
    }

    /// A fresh, empty folder for one test.
    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("desklings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn save_then_load_from_disk() {
        let dir = temp_dir("save");
        assert!(matches!(Pet::load_from(&dir, NOW), Loaded::Fresh));
        assert!(sample().save_in(&dir, 42.0, NOW));
        assert!(!dir.join("state.tmp").exists(), "temp file swapped in, not left behind");
        match Pet::load_from(&dir, NOW) {
            Loaded::Ok(p, x) => assert_eq!((p.species, p.wins, x), (Species::Mystifur, 7, Some(42.0))),
            _ => panic!("expected the saved pet"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn damaged_saves_are_kept_never_overwritten() {
        let dir = temp_dir("damaged");
        let bad = |n: u8| format!("born=1\ngarbage {n}");
        std::fs::write(dir.join(SAVE_FILE), bad(1)).unwrap();
        let Loaded::Damaged(p, note) = Pet::load_from(&dir, NOW) else { panic!("should be damaged") };
        assert_eq!(p.species, Species::Egg);
        assert!(note.contains("state.bad."), "{note}");
        assert!(!dir.join(SAVE_FILE).exists());
        // A second damaged save in the same second gets its own backup.
        std::fs::write(dir.join(SAVE_FILE), bad(2)).unwrap();
        assert!(matches!(Pet::load_from(&dir, NOW), Loaded::Damaged(..)));
        let mut kept: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
        kept.sort();
        assert_eq!(kept, vec![bad(1), bad(2)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn locked_save_is_unreadable_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_dir("locked");
        assert!(sample().save_in(&dir, 0.0, NOW));
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(SAVE_FILE)).unwrap();
        assert!(matches!(Pet::load_from(&dir, NOW), Loaded::Unreadable(_)));
        drop(lock);
        assert!(matches!(Pet::load_from(&dir, NOW), Loaded::Ok(..)), "the save is untouched");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hall_of_fame_records_each_monster_once() {
        let dir = temp_dir("hall");
        let p = sample();
        assert!(p.enshrine_in(&dir, NOW));
        assert!(p.enshrine_in(&dir, NOW), "a retry is fine...");
        let hall = Pet::hall_of_fame_in(&dir, 10);
        assert_eq!(hall.len(), 1, "...but writes nothing new");
        assert!(hall[0].starts_with("Gen 4 · Mystifur") && !hall[0].contains('#'), "{}", hall[0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn retirees_come_back_as_rivals() {
        let dir = temp_dir("rivals");
        assert!(Pet::rivals_in(&dir).is_empty(), "no Hall of Fame yet");
        let mut p = sample();
        p.rank = 8; // "Rank Master III": a multi-word rank mustn't confuse the reader
        assert!(p.enshrine_in(&dir, NOW));
        let mut q = sample();
        q.born += 1;
        q.species = Species::Infernax;
        q.generation = 5;
        q.stats = [999, 800, 700, 600, 500];
        assert!(q.enshrine_in(&dir, NOW));
        let path = dir.join(HALL_FILE);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text += "a line someone typed in
Gen 9 · Nobodymon (Rookie) · stats 1/2/3/4/5 (total 15) #1
";
        std::fs::write(&path, text).unwrap();
        let rivals = Pet::rivals_in(&dir);
        assert_eq!(rivals, vec![
            Rival { generation: 4, species: Species::Mystifur, stats: [70, 50, 60, 90, 140] },
            Rival { generation: 5, species: Species::Infernax, stats: [999, 800, 700, 600, 500] },
        ]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_folder_is_moved_to_the_new_name() {
        let appdata = temp_dir("appdata");
        std::fs::create_dir_all(appdata.join("digidesktop")).unwrap();
        std::fs::write(appdata.join("digidesktop").join(SAVE_FILE), "x").unwrap();
        let dir = Pet::resolve_dir(&appdata).unwrap();
        assert_eq!(dir, appdata.join("desklings"));
        assert_eq!(std::fs::read_to_string(dir.join(SAVE_FILE)).unwrap(), "x");
        assert!(!appdata.join("digidesktop").exists());
        std::fs::remove_dir_all(&appdata).unwrap();
    }

    #[test]
    fn byte_order_mark_is_ignored() {
        let text = format!("\u{FEFF}{}", sample().serialize(0.0, NOW));
        let (p, _) = Pet::parse(&text, NOW).expect("BOM must not count as damage");
        assert_eq!(p.born, NOW - 3 * DAY);
    }

    #[test]
    fn first_format_poop_count_still_loads() {
        let text = format!("born={}\nfull=50\nhappy=60\nenergy=70\npoops=2\nasleep=0\nnext_poop=0\nx=5\nsaved={NOW}\n", NOW - 600);
        let (p, _) = Pet::parse(&text, NOW).unwrap();
        assert!(p.poops.is_empty());
    }

    #[test]
    fn needs_drain_at_the_documented_rates() {
        let fresh = || {
            let mut p = sample();
            p.asleep = false;
            p.poops.clear();
            p.full = 80.0;
            p.happy = 80.0;
            p.energy = 80.0;
            p.born = NOW; // young, so not elderly
            p.life_mod = 0;
            p
        };
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let drop = |p: &mut Pet| {
            let (f, h, e) = (p.full, p.happy, p.energy);
            p.live_second(NOW, false, Presence::Here);
            (f - p.full, h - p.happy, e - p.energy)
        };

        let (df, dh, de) = drop(&mut fresh());
        assert!(close(df, FULL_RATE) && close(dh, HAPPY_RATE) && close(de, TIRE_RATE));

        let mut messy = fresh();
        messy.poops = vec![(0, 0), (1, 1)];
        assert!(close(drop(&mut messy).1, 3.0 * HAPPY_RATE), "two poops triple the sadness");

        let mut hungry = fresh();
        hungry.full = 10.0;
        assert!(close(drop(&mut hungry).1, 2.0 * HAPPY_RATE), "hunger doubles it");

        let mut sleepy = fresh();
        sleepy.asleep = true;
        let (df, dh, de) = drop(&mut sleepy);
        assert!(close(df, 0.5 * FULL_RATE) && close(dh, 0.5 * HAPPY_RATE) && close(de, -REST_RATE));

        let mut old = fresh();
        old.born = NOW - old.lifespan() * 9 / 10;
        assert!(old.elderly_at(NOW));
        let (_, _, de) = drop(&mut old);
        assert!(close(de, 1.5 * TIRE_RATE), "elderly tire faster");
    }

    #[test]
    fn upkeep_leaves_time_to_train() {
        // An awake hour with four drills: how long it spends eating and playing to keep level.
        let plays = HAPPY_RATE * 3600.0 / PLAY_HAPPY;
        let meals = (FULL_RATE * 3600.0 + 4.0 * 6.0 + plays * PLAY_FULL) / MEAL_FULL;
        let busy = meals * MEAL_SECS as f32 + plays * PLAY_SECS as f32;
        assert!(busy < 900.0, "{:.0} min of every hour spent on upkeep", busy / 60.0);
        // The drills can't overlap with that, and they still have to fit with room to spare.
        let total = busy + 4.0 * TRAIN_SECS as f32;
        assert!(total < 1800.0, "{:.0} min of every hour spoken for", total / 60.0);
    }

    #[test]
    fn grumbloo_lives_shorter() {
        let mut p = Pet::new_at(0, NOW);
        let normal = p.lifespan();
        p.species = Species::Grumbloo;
        assert_eq!(p.lifespan(), normal * 3 / 4);
    }

    #[test]
    fn time_away_drains_gently() {
        let mut p = sample();
        p.full = 90.0;
        p.catch_up(10 * DAY);
        assert_eq!(p.full, 15.0);
        assert_eq!(p.energy, 100.0);
        assert!(!p.asleep);
        let mut low = sample();
        low.happy = 5.0;
        low.catch_up(DAY);
        assert_eq!(low.happy, 5.0, "already below the floor: left alone");
    }

    #[test]
    fn mistakes_spoil_good_days() {
        let mut p = Pet::new_at(0, NOW);
        p.born = NOW - DAY - 5;
        let base = p.lifespan();
        p.mistake();
        p.review_day(NOW);
        assert_eq!(p.lifespan(), base - MISTAKE_COST as u64, "a day with a mistake earns nothing");

        let mut gap = Pet::new_at(0, NOW);
        gap.born = NOW - 4 * DAY - 5;
        let base = gap.lifespan();
        gap.mistake();
        gap.review_day(NOW);
        assert_eq!(gap.lifespan(), base - MISTAKE_COST as u64 + 3 * GOOD_DAY_BONUS as u64, "4 days, 1 spoiled");
    }

    #[test]
    fn mistake_free_day_adds_life() {
        let mut p = Pet::new_at(0, NOW);
        p.born = NOW - DAY - 5;
        let base = p.lifespan();
        p.review_day(NOW);
        assert_eq!(p.lifespan(), base + GOOD_DAY_BONUS as u64);
        p.review_day(NOW); // same day: no double bonus
        assert_eq!(p.lifespan(), base + GOOD_DAY_BONUS as u64);
    }

    #[test]
    fn elderly_in_last_fifteen_percent() {
        let mut p = Pet::new_at(0, NOW);
        let at = |p: &mut Pet, pct: u64| {
            p.born = NOW - p.lifespan() * pct / 100;
            p.elderly_at(NOW)
        };
        assert!(!at(&mut p, 84));
        assert!(at(&mut p, 85));
        assert!(at(&mut p, 86));
    }
}
