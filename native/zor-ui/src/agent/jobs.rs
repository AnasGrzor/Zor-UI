//! Scheduled requests: the buddy runs a request again on a schedule ("every weekday at 9am check my email") and sends the reply to the
//! conversation that made the schedule (the desktop, or a Discord chat). Jobs are rows of the `jobs` table in the buddy's database
//! (memory.rs). One background thread (`start`) checks every minute and runs the due jobs one at a time; each run takes the busy
//! flag, so it never overlaps a request at the PC or in a chat.
//!
//! Supported schedules: "in 30m" and "in 2h" (once), "every 2h" (repeats, at least every 5 minutes), "every day at 9am" or
//! "daily at 9:30", "weekdays at 9am" or "every weekday at 9am". "at" times are local time. A wait or a repeat is at most 30 days.
//! Not supported, on purpose: weekday names ("every monday at 9am"), days of the month, "every 2 days", "tomorrow at 9", time zones
//! and full cron syntax. A DST change moves a daily job by an hour until its next run.
//!
//! A new schedule is asked about first, like any action the buddy takes. A due job's next run is written before the run starts, so
//! a run that crashes is missed, not repeated (release builds abort on panic).

use super::memory;
use crate::agent;
use crate::assist;
use crate::conf::Config;
use rusqlite::{params, Connection};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// The most active (unpaused) jobs the app keeps, all conversations together. Paused jobs do not count.
pub const MAX_JOBS: i64 = 20;
/// The most active (unpaused) jobs one conversation keeps.
pub const MAX_PER_CONVERSATION: i64 = 10;
/// The longest request a scheduled job may carry; a longer one is refused before anyone is asked.
pub const MAX_REQUEST: usize = 300;
/// How often the scheduler looks for due jobs.
const TICK: Duration = Duration::from_secs(60);
/// The shortest repeat. A request every few seconds would flood the model and the chat.
const MIN_EVERY: i64 = 5 * 60;
/// The longest wait or repeat. Longer is refused, so no time is computed past what the database holds.
const MAX_SPAN: i64 = 30 * 86400;
const TOO_LONG: &str = "A schedule can't be longer than 30 days.";
/// The note the model gets with a scheduled request, so it does not make a schedule of its own.
const NOTE: &str = "(This request runs on a schedule the user set. Answer it; do not make a new schedule from it.)";
/// What the person gets when they say no to a new schedule.
const DENIED: &str = "Not scheduled: you said no.";

/// Set while a scheduled request runs. `create` refuses then, so a scheduled run can't add schedules. The agent reads it through
/// `running`: a scheduled run never takes or leaves the open question of its conversation (agent.rs).
static RUNNING: AtomicBool = AtomicBool::new(false);

/// The jobs whose skip has already been logged, so a job that waits for minutes logs once.
static SKIPPED: Mutex<BTreeSet<i64>> = Mutex::new(BTreeSet::new());

/// Tests that read or set RUNNING hold this, so one test's mark never shows in another's (tests only). A test that saves a task also
/// holds it, since `tasks::begin` reads the mark. Lock it before `memory::SHARED_DB_TESTS`, never after.
#[cfg(test)]
pub static RUNNING_TESTS: Mutex<()> = Mutex::new(());

struct RunningGuard;
impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Whether a scheduled request is running now.
pub fn running() -> bool { RUNNING.load(Ordering::SeqCst) }

/// Runs `f` with the scheduled-run mark set, and clears it after, also when `f` panics.
pub fn run_marked<T>(f: impl FnOnce() -> T) -> T {
    RUNNING.store(true, Ordering::SeqCst);
    let _guard = RunningGuard;
    f()
}

/// One stored schedule.
#[derive(Clone, Debug, PartialEq)]
pub struct Job { pub id: i64, pub schedule: String, pub request: String, pub conversation: String, pub next_run: i64, pub paused: bool }

/// How a schedule repeats. Seconds for `Once` and `Every`; `At` is a time of day (seconds after local midnight).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule { Once(i64), Every(i64), At { secs: i64, weekdays: bool } }

/// What a schedule does after a run: it runs again at a time, it is done (a one-time job), or its stored text no longer parses or
/// its time can't be held (the job is paused, not deleted).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum After { Once, Next(i64), Invalid }

fn unsupported() -> String {
    "I can't schedule that. I can do: in 30m, in 2h, every 2h, every day at 9am, daily at 9:30, weekdays at 9am, every weekday at 9am.".into()
}

/// The rule of a schedule text, and its normalized form (the one stored and shown). Pure: no clock is read.
pub fn parse(text: &str) -> Result<(Rule, String), String> {
    let s = text.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" ");
    if let Some(d) = s.strip_prefix("in ") {
        let secs = duration(d).ok_or_else(unsupported)??;
        return Ok((Rule::Once(secs), format!("in {}", span(secs))));
    }
    if let Some(d) = s.strip_prefix("every ") {
        if let Some(secs) = duration(d) {
            let secs = secs?;
            if secs < MIN_EVERY { return Err("A repeat can't be shorter than 5 minutes.".into()); }
            return Ok((Rule::Every(secs), format!("every {}", span(secs))));
        }
    }
    // the time-of-day forms, with or without the "every " word in front
    let t = s.strip_prefix("every ").unwrap_or(&s);
    let (weekdays, at) = if let Some(a) = t.strip_prefix("daily at ").or_else(|| t.strip_prefix("day at ")) {
        (false, a)
    } else if let Some(a) = t.strip_prefix("weekdays at ").or_else(|| t.strip_prefix("weekday at ")) {
        (true, a)
    } else {
        return Err(unsupported());
    };
    let secs = clock(at).ok_or_else(unsupported)?;
    let name = if weekdays { "weekdays" } else { "daily" };
    Ok((Rule::At { secs, weekdays }, format!("{name} at {:02}:{:02}", secs / 3600, secs % 3600 / 60)))
}

/// "30m", "2h", "30 min", "2 hours" in seconds. Only minutes and hours. None when the text is not a duration; Err when it is one but
/// longer than 30 days (`checked_mul` catches a number too big for an i64).
fn duration(d: &str) -> Option<Result<i64, String>> {
    let d = d.trim();
    let at = d.find(|c: char| !c.is_ascii_digit())?;
    let (n, unit) = d.split_at(at);
    let n: i64 = n.parse().ok()?;
    let per = match unit.trim() {
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        _ => return None,
    };
    if n == 0 { return None; }
    Some(match n.checked_mul(per) {
        Some(secs) if secs <= MAX_SPAN => Ok(secs),
        _ => Err(TOO_LONG.into()),
    })
}

/// "9am", "9:30pm", "21:00", "9:30" as seconds after midnight.
fn clock(t: &str) -> Option<i64> {
    let (body, pm) = if let Some(b) = t.strip_suffix("am") { (b, Some(false)) } else if let Some(b) = t.strip_suffix("pm") { (b, Some(true)) } else { (t, None) };
    let body = body.trim();
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
        None => (body.parse::<i64>().ok()?, 0),
    };
    let h = match pm {
        None => h,
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
    };
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 3600 + m * 60)
}

/// 3600 as "1h", 90 * 60 as "90m".
fn span(secs: i64) -> String {
    if secs % 3600 == 0 { format!("{}h", secs / 3600) } else { format!("{}m", secs / 60) }
}

/// The next time of an `At` rule after `now` (unix seconds), in local time (`offset` seconds east of UTC). A time already past today
/// is tomorrow's; a weekdays rule skips Saturday and Sunday. None when the time would not fit an i64.
fn at_next(secs: i64, weekdays: bool, now: i64, offset: i64) -> Option<i64> {
    let local = now.checked_add(offset)?;
    let mut t = (local.div_euclid(86400) * 86400).checked_add(secs)?;
    if t <= local { t = t.checked_add(86400)?; }
    while weekdays && is_weekend(t.div_euclid(86400)) { t = t.checked_add(86400)?; }
    t.checked_sub(offset)
}

/// When a rule first runs: "in 30m" is `now` plus the wait; the others are their next time after `now`. None when it does not fit.
fn rule_next(rule: Rule, now: i64, offset: i64) -> Option<i64> {
    match rule {
        Rule::Once(s) | Rule::Every(s) => now.checked_add(s),
        Rule::At { secs, weekdays } => at_next(secs, weekdays, now, offset),
    }
}

/// The normalized schedule text and its first run time.
pub fn first_run(text: &str, now: i64, offset: i64) -> Result<(String, i64), String> {
    let (rule, schedule) = parse(text)?;
    let next = rule_next(rule, now, offset).ok_or("That time is out of range.")?;
    Ok((schedule, next))
}

/// What the stored schedule does after a run at `now`. Invalid when the text no longer parses or the time does not fit.
pub fn next_after(schedule: &str, now: i64, offset: i64) -> After {
    match parse(schedule) {
        Ok((Rule::Once(_), _)) => After::Once,
        Ok((rule, _)) => rule_next(rule, now, offset).map_or(After::Invalid, After::Next),
        Err(_) => After::Invalid,
    }
}

/// Days since 1970-01-01 is Thursday. Returns 0 for Sunday through 6 for Saturday.
fn weekday(days: i64) -> usize { (days + 4).rem_euclid(7) as usize }

fn is_weekend(days: i64) -> bool { matches!(weekday(days), 0 | 6) }

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// The civil date (year, month, day) of a day count since 1970-01-01.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// A unix time in words, in local time: "Monday 16 November 2026 at 09:00".
fn words(at: i64, offset: i64) -> String {
    let local = at + offset;
    let days = local.div_euclid(86400);
    let (y, m, d) = civil(days);
    let secs = local.rem_euclid(86400);
    format!("{} {d} {} {y} at {:02}:{:02}", agent::DAYS[weekday(days)], agent::MONTHS[(m - 1) as usize], secs / 3600, secs % 3600 / 60)
}

fn now_secs() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// Unix time in milliseconds. New rows store it as `created`; rows from before it hold whole seconds and are read as they are.
fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

/// This PC's clock offset from UTC in seconds, rounded to whole minutes.
pub fn local_offset() -> i64 {
    let t = unsafe { GetLocalTime() };
    let local = days_from_civil(t.wYear as i64, t.wMonth as i64, t.wDay as i64) * 86400
        + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64;
    (local - now_secs() + 30).div_euclid(60) * 60
}

/// Creates the `jobs` table if it is missing. Called with the buddy's database like the other tables (`with_jobs`).
pub fn setup(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS jobs (
             id INTEGER PRIMARY KEY,
             schedule TEXT NOT NULL,
             request TEXT NOT NULL,
             conversation TEXT NOT NULL,
             next_run INTEGER NOT NULL,
             paused INTEGER NOT NULL DEFAULT 0,
             created INTEGER NOT NULL
         );",
    )
}

fn db_err(e: rusqlite::Error) -> String { format!("could not use the schedules: {e}") }

/// Runs `f` on the app's database, with the jobs table in place.
fn with_jobs<T>(f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    memory::with_app(|c| setup(c).map_err(db_err).and_then(|_| f(c)))?
}

/// The columns `from_row` reads, in its order. Every query that returns jobs selects them.
const COLUMNS: &str = "id, schedule, request, conversation, next_run, paused";

fn from_row(r: &rusqlite::Row) -> rusqlite::Result<Job> {
    Ok(Job { id: r.get(0)?, schedule: r.get(1)?, request: r.get(2)?, conversation: r.get(3)?, next_run: r.get(4)?, paused: r.get(5)? })
}

/// A schedule read from the AI's argument and checked, before anything is asked or stored.
#[derive(Debug, PartialEq)]
pub struct Draft { pub schedule: String, pub request: String, pub next: i64, pub question: String }

/// The draft of "<schedule> | <request>": the normalized schedule, the request, its first run, and the question that asks the person
/// first. Pure: the clock and the offset are passed in.
pub fn draft_of(arg: &str, now: i64, offset: i64) -> Result<Draft, String> {
    let (when, request) = arg.split_once(" | ").ok_or("Use: <schedule> | <request>, for example: every weekday at 9am | check my email.")?;
    let request = request.trim();
    if request.is_empty() { return Err("A scheduled request needs something to do.".into()); }
    if request.chars().count() > MAX_REQUEST { return Err(format!("A scheduled request can be at most {MAX_REQUEST} characters. Shorten it.")); }
    if memory::is_sensitive(request) { return Err("I won't schedule a request with a password, key or account number in it.".into()); }
    let (schedule, next) = first_run(when, now, offset)?;
    let question = format!("The buddy wants to schedule \"{schedule}\": {}. Allow?", request.trim_end_matches('.'));
    Ok(Draft { schedule, request: request.to_string(), next, question })
}

/// Stores a checked draft for `conversation` (made at `created`, unix milliseconds), if the limits allow: MAX_JOBS active jobs in all, MAX_PER_CONVERSATION in this one.
/// Returns the reply with its id and first run.
fn store_on(c: &Connection, conversation: &str, d: &Draft, created: i64, offset: i64) -> Result<String, String> {
    let n: i64 = c.query_row("SELECT COUNT(*) FROM jobs WHERE paused = 0", [], |r| r.get(0)).map_err(db_err)?;
    if n >= MAX_JOBS { return Err(format!("The buddy keeps at most {MAX_JOBS} active scheduled jobs. Cancel one first.")); }
    let mine: i64 = c.query_row("SELECT COUNT(*) FROM jobs WHERE paused = 0 AND conversation = ?1", [conversation], |r| r.get(0)).map_err(db_err)?;
    if mine >= MAX_PER_CONVERSATION { return Err(format!("This conversation keeps at most {MAX_PER_CONVERSATION} active scheduled jobs. Cancel one first.")); }
    c.execute(
        "INSERT INTO jobs (schedule, request, conversation, next_run, created) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![d.schedule, d.request, conversation, d.next, created],
    ).map_err(db_err)?;
    Ok(format!("Scheduled #{} ({}). Next run {}.", c.last_insert_rowid(), d.schedule, words(d.next, offset)))
}

/// The create steps, with the database and the question apart: a refused request is checked first, then `ask` decides, and only a yes
/// reaches `store`. Nothing is stored unless `ask` says yes, and no database lock is held while a person decides.
fn create_with(
    scheduled: bool,
    arg: &str,
    now: i64,
    offset: i64,
    ask: &mut dyn FnMut(&str) -> bool,
    store: impl FnOnce(&Draft) -> Result<String, String>,
) -> Result<String, String> {
    if scheduled { return Err("A scheduled request can't add a schedule.".into()); }
    let draft = draft_of(arg, now, offset)?;
    if !ask(&draft.question) { return Err(DENIED.into()); }
    store(&draft)
}

/// The jobs of `conversation`, oldest first.
fn jobs_of(c: &Connection, conversation: &str) -> Result<Vec<Job>, String> {
    let mut stmt = c.prepare(&format!("SELECT {COLUMNS} FROM jobs WHERE conversation = ?1 ORDER BY id")).map_err(db_err)?;
    let rows = stmt.query_map([conversation], from_row).map_err(db_err)?;
    rows.collect::<rusqlite::Result<Vec<Job>>>().map_err(db_err)
}

pub fn list_on(c: &Connection, conversation: &str, offset: i64) -> Result<String, String> {
    let jobs = jobs_of(c, conversation)?;
    if jobs.is_empty() { return Ok("This conversation has no scheduled jobs.".into()); }
    Ok(jobs.iter().map(|j| {
        // a paused job has no next run to show: it runs again after it is resumed from Settings
        if j.paused { format!("#{} {}: {}. Paused.", j.id, j.schedule, j.request) }
        else { format!("#{} {}: {}. Next run {}.", j.id, j.schedule, j.request, words(j.next_run, offset)) }
    }).collect::<Vec<_>>().join("\n"))
}

/// Deletes job `id` only when it belongs to `conversation`.
pub fn cancel_on(c: &Connection, conversation: &str, id: &str) -> Result<String, String> {
    let id: i64 = id.trim().trim_start_matches('#').parse().map_err(|_| "Give the job's number, for example 3.".to_string())?;
    let n = c.execute("DELETE FROM jobs WHERE id = ?1 AND conversation = ?2", params![id, conversation]).map_err(db_err)?;
    if n == 0 { return Err(format!("No job #{id} in this conversation.")); }
    Ok(format!("Cancelled #{id}."))
}

/// The jobs that are due at `now`, unpaused, in the order they should run.
pub fn due_on(c: &Connection, now: i64) -> Result<Vec<Job>, String> {
    let mut stmt = c.prepare(&format!("SELECT {COLUMNS} FROM jobs WHERE paused = 0 AND next_run <= ?1 ORDER BY next_run, id")).map_err(db_err)?;
    let rows = stmt.query_map([now], from_row).map_err(db_err)?;
    rows.collect::<rusqlite::Result<Vec<Job>>>().map_err(db_err)
}

/// The job's row as it is now, if it is still unpaused and due at the same next run it was read with. None when it was cancelled or
/// moved since (by an earlier run in the same pass).
pub fn current_on(c: &Connection, job: &Job) -> Result<Option<Job>, String> {
    let mut stmt = c.prepare(&format!("SELECT {COLUMNS} FROM jobs WHERE id = ?1 AND next_run = ?2 AND paused = 0")).map_err(db_err)?;
    let mut rows = stmt.query_map(params![job.id, job.next_run], from_row).map_err(db_err)?;
    rows.next().transpose().map_err(db_err)
}

/// Writes a job's advance: its next run, its deletion (a one-time job), or its pause (a schedule that no longer parses). Returns the
/// rows it changed: 0 when the job is gone.
pub fn advance_on(c: &Connection, id: i64, after: After) -> Result<usize, String> {
    match after {
        After::Next(t) => c.execute("UPDATE jobs SET next_run = ?2 WHERE id = ?1", params![id, t]),
        After::Once => c.execute("DELETE FROM jobs WHERE id = ?1", params![id]),
        After::Invalid => c.execute("UPDATE jobs SET paused = 1 WHERE id = ?1", params![id]),
    }.map_err(db_err)
}

/// What the scheduler does with a due job it has read, once its row is checked and advanced in one step.
#[derive(Debug, PartialEq)]
pub enum Claim {
    /// The row is gone or moved since it was read (cancelled, forgotten, or moved by an earlier run): nothing runs.
    Gone,
    /// Its schedule no longer parses: it is paused now, and nothing runs.
    Paused,
    /// Its next run is written; it runs now.
    Run(Job),
}

/// Re-reads a due job and writes its advance in the same database call, so the run is the one that was checked. The advance comes
/// first: a crash during the run misses that run instead of repeating it every minute. An advance that changes no row means the job is
/// gone, so it does not run.
pub fn claim_on(c: &Connection, listed: &Job, now: i64, offset: i64) -> Result<Claim, String> {
    let Some(job) = current_on(c, listed)? else { return Ok(Claim::Gone) };
    let after = next_after(&job.schedule, now, offset);
    if advance_on(c, job.id, after)? == 0 { return Ok(Claim::Gone); }
    Ok(if after == After::Invalid { Claim::Paused } else { Claim::Run(job) })
}

/// Deletes the jobs of a Discord account, when its pairing is removed: they would run for an account no longer paired.
fn forget_discord_on(c: &Connection, user: u64) -> Result<usize, String> {
    c.execute("DELETE FROM jobs WHERE conversation LIKE ?1", params![format!("discord:{user}:%")]).map_err(db_err)
}

/// Deletes the jobs of Discord account `user`. Called when its pairing is removed (settings.rs, "discord-revoke").
pub fn forget_discord_account(user: u64) -> Result<usize, String> {
    let r = with_jobs(|c| forget_discord_on(c, user));
    changed();
    r
}

/// A schedule made from the AI's `schedule_create`. `ask` is the person's yes or no: it runs after the request is checked and before
/// anything is stored. Refused while a scheduled request runs.
pub fn create(conversation: &str, arg: &str, ask: &mut dyn FnMut(&str) -> bool) -> Result<String, String> {
    let (now, offset) = (now_secs(), local_offset());
    let created = now_ms();
    let r = create_with(running(), arg, now, offset, ask, |d| with_jobs(|c| store_on(c, conversation, d, created, offset)));
    changed();
    r
}

/// The schedules of this conversation, from the AI's `schedule_list`.
pub fn list(conversation: &str) -> Result<String, String> {
    let offset = local_offset();
    with_jobs(|c| list_on(c, conversation, offset))
}

/// Cancels a schedule of this conversation, from the AI's `schedule_cancel`.
pub fn cancel(conversation: &str, id: &str) -> Result<String, String> {
    let r = with_jobs(|c| cancel_on(c, conversation, id));
    changed();
    r
}

/// A job and when it was created (unix milliseconds for new rows, seconds for older ones). `id` alone is not enough to name a job from Settings: the table has no AUTOINCREMENT, so a deleted
/// highest id is given to the next job, and a stale row would act on that one. The pair is the job's key. Milliseconds, so a job made in
/// the same second as the one it replaced still has another key.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed { pub job: Job, pub created: i64 }

impl Listed {
    /// The action argument for this job: "id:created".
    pub fn key(&self) -> String { format!("{}:{}", self.job.id, self.created) }
}

/// The id and created time in an action argument "id:created".
fn parse_key(key: &str) -> Result<(i64, i64), String> {
    let (id, created) = key.split_once(':').ok_or("Not a job key.")?;
    Ok((id.parse().map_err(|_| "Not a job key.")?, created.parse().map_err(|_| "Not a job key.")?))
}

/// Pauses or resumes the job `id` created at `created`, in any conversation (the owner's Settings page; the AI's tools stay per
/// conversation). Ok(false) when no job has both, so a stale row touches nothing. Resuming is refused when the schedule no longer
/// parses, when a one-time job's time has passed (cancel it or make a new one), and over the caps a new job meets. A recurring job
/// whose next run is past moves to the schedule's next time, so it does not run at once for a time it was paused through.
fn set_paused_on(c: &Connection, id: i64, created: i64, paused: bool, now: i64, offset: i64) -> Result<bool, String> {
    let Some(job) = c.prepare(&format!("SELECT {COLUMNS} FROM jobs WHERE id = ?1 AND created = ?2")).map_err(db_err)?
        .query_map(params![id, created], from_row).map_err(db_err)?.next().transpose().map_err(db_err)? else { return Ok(false) };
    if job.paused == paused { return Ok(true); }
    if paused { return c.execute("UPDATE jobs SET paused = 1 WHERE id = ?1 AND created = ?2", params![id, created]).map(|n| n > 0).map_err(db_err); }
    let next = match next_after(&job.schedule, now, offset) {
        After::Invalid => return Err("This schedule can no longer run; cancel it.".into()),
        After::Once if job.next_run < now => return Err("Its time has passed; cancel it or make a new one.".into()),
        After::Next(t) if job.next_run < now => t,
        _ => job.next_run,
    };
    let n: i64 = c.query_row("SELECT COUNT(*) FROM jobs WHERE paused = 0", [], |r| r.get(0)).map_err(db_err)?;
    if n >= MAX_JOBS { return Err(format!("The buddy keeps at most {MAX_JOBS} active scheduled jobs. Cancel one first.")); }
    let mine: i64 = c.query_row("SELECT COUNT(*) FROM jobs WHERE paused = 0 AND conversation = ?1", [&job.conversation], |r| r.get(0)).map_err(db_err)?;
    if mine >= MAX_PER_CONVERSATION { return Err(format!("That conversation keeps at most {MAX_PER_CONVERSATION} active scheduled jobs. Cancel one first.")); }
    c.execute("UPDATE jobs SET paused = 0, next_run = ?3 WHERE id = ?1 AND created = ?2", params![id, created, next]).map(|n| n > 0).map_err(db_err)
}

/// Deletes the job `id` created at `created`, whatever its conversation. Ok(false) when no job has both.
fn cancel_any_on(c: &Connection, id: i64, created: i64) -> Result<bool, String> {
    c.execute("DELETE FROM jobs WHERE id = ?1 AND created = ?2", params![id, created]).map(|n| n > 0).map_err(db_err)
}

/// Pauses or resumes the job with `key` ("id:created", `Listed::key`) from Settings.
pub fn set_paused(key: &str, paused: bool) -> Result<bool, String> {
    let (id, created) = parse_key(key)?;
    let r = with_jobs(|c| set_paused_on(c, id, created, paused, now_secs(), local_offset()));
    changed();
    r
}

/// Cancels the job with `key` ("id:created", `Listed::key`) from Settings, in any conversation.
pub fn cancel_any(key: &str) -> Result<bool, String> {
    let (id, created) = parse_key(key)?;
    let r = with_jobs(|c| cancel_any_on(c, id, created));
    changed();
    r
}

/// Every job in every conversation, oldest first, with its created time.
fn all_on(c: &Connection) -> Result<Vec<Listed>, String> {
    let mut stmt = c.prepare(&format!("SELECT {COLUMNS}, created FROM jobs ORDER BY id")).map_err(db_err)?;
    let rows = stmt.query_map([], |r| Ok(Listed { job: from_row(r)?, created: r.get(6)? })).map_err(db_err)?;
    rows.collect::<rusqlite::Result<Vec<Listed>>>().map_err(db_err)
}

/// How long the Settings list is kept before it is read again: the scheduler and the AI change jobs while Settings is open.
const CACHE_SECS: u64 = 60;

type Cached = Option<(Instant, Result<Vec<Listed>, String>)>;

/// The jobs as the Settings page lists them, or the read error, with the time they were read. Cached, so a repaint never opens the
/// database; `changed` clears it (every write, a claimed run, the page opening), and it expires after `CACHE_SECS`.
static CACHE: Mutex<Cached> = Mutex::new(None);

pub fn changed() { *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None; }

/// The cached value while it is fresh at `now`, else `read()` stored with `now`. The caller holds the cache lock around this whole call,
/// so a `changed` from a write waits for the read to finish and then clears it: old rows are never kept past a write. Pure: the clock
/// is passed in.
fn cached_or_read(slot: &mut Cached, now: Instant, read: impl FnOnce() -> Result<Vec<Listed>, String>) -> Result<Vec<Listed>, String> {
    if let Some((at, v)) = slot.as_ref() {
        if now.saturating_duration_since(*at) < Duration::from_secs(CACHE_SECS) { return v.clone(); }
    }
    let rows = read();
    *slot = Some((now, rows.clone()));
    rows
}

pub fn listing() -> Result<Vec<Listed>, String> {
    let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cached_or_read(&mut slot, Instant::now(), || {
        let rows = with_jobs(all_on);
        if let Err(e) = &rows { crate::log::line(&format!("buddy schedules: {e}")); }
        rows
    })
}

/// "Desktop" or "Discord", for the Settings list.
pub fn conversation_label(conversation: &str) -> &'static str {
    if conversation == agent::DESKTOP { "Desktop" } else if conversation.starts_with("discord:") { "Discord" } else { "Other" }
}

/// The one-line request (whitespace collapsed) and the small line under it of a Settings row: "every day at 9am · Discord · Next run
/// Monday 16 November 2026 at 09:00", or "... · Paused".
pub fn row_text(j: &Job, offset: i64) -> (String, String) {
    let request = j.request.split_whitespace().collect::<Vec<_>>().join(" ");
    let when = if j.paused { "Paused".to_string() } else { format!("Next run {}", words(j.next_run, offset)) };
    (request, format!("{} · {} · {when}", j.schedule, conversation_label(&j.conversation)))
}

/// Starts the scheduler: one thread, checking every minute. Called once at app start.
pub fn start() {
    let started = std::thread::Builder::new().name("buddy-jobs".into()).spawn(|| loop {
        std::thread::sleep(TICK);
        run_due();
    });
    if started.is_err() { crate::log::line("buddy schedules: could not start the thread"); }
}

/// Whether a due job may run now. A desktop job always may. A Discord job needs its account still paired and the bot connected
/// (`connected` also holds the Discord switch). Any other conversation never runs. Pure: the caller reads the pairing and the connection.
pub fn runnable(conversation: &str, paired: &[u64], connected: bool) -> bool {
    // the PC's own chats (the desktop and each chat window) run their jobs; only Discord needs its account checked
    if agent::is_pc(conversation) { return true; }
    let Some(rest) = conversation.strip_prefix("discord:") else { return false };
    let user = rest.split(':').next().and_then(|u| u.parse::<u64>().ok());
    connected && user.is_some_and(|u| paired.contains(&u))
}

/// Discord is connected and its switch is on.
fn discord_connected(cfg: &Config) -> bool { cfg.bool("remote.discord.enabled") && crate::messaging::discord_connected() }

/// Why a take-over holds the scheduler: a scheduled run would take the island's one question slot, so its Allow could answer a
/// take-over's question. None when no take-over runs and none is asking.
fn takeover_reason(active: bool, waiting: bool) -> Option<&'static str> {
    (active || waiting).then_some("a take-over is running")
}

/// What a request gets when the buddy is busy. While a scheduled run holds it, the person is told to try again in a minute, not that
/// the last request is still going: that one is nobody's to wait for.
pub fn busy_refusal(scheduled_running: bool) -> &'static str {
    if scheduled_running { "A scheduled request is running, try again in a minute." } else { "I'm still working on the last request." }
}

/// Why a take-over or a busy buddy holds a due job's turn.
#[derive(Debug, PartialEq)]
enum Hold { Busy, TakeOver(&'static str) }

/// Takes the busy flag, then reads the take-over gate: a take-over that started after the first check holds the scheduler, so the
/// flag is given back (dropped) and the job waits. Pure over its inputs, so the order is tested.
fn take_turn<T>(take: impl FnOnce() -> Option<T>, gate: impl FnOnce() -> Option<&'static str>) -> Result<T, Hold> {
    let turn = take().ok_or(Hold::Busy)?;
    match gate() {
        Some(why) => Err(Hold::TakeOver(why)),
        None => Ok(turn),
    }
}

/// Why a due job waits this minute, or None when it may run. A waiting job is not advanced, so it stays due.
fn skip_reason(job: &Job, cfg: &Config) -> Option<&'static str> {
    if !assist::ai_on(cfg) { return Some("the AI is off"); }
    if let Some(why) = takeover_reason(crate::drive::active(), crate::drive::waiting()) { return Some(why); }
    let paired = crate::messaging::pairing::paired(crate::messaging::DISCORD);
    if !runnable(&job.conversation, &paired, discord_connected(cfg)) { return Some("its chat is not paired or not connected"); }
    None
}

/// Logs why job `id` waits, once: the scheduler looks every minute, and a job that stays due would log every time.
fn skip_once(id: i64, why: &str) {
    if first_skip(id) { crate::log::line(&format!("buddy schedule: #{id} waits: {why}")); }
}

/// True the first time job `id` is skipped in a row; false after that, until it runs.
fn first_skip(id: i64) -> bool { SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).insert(id) }

/// What one due job did when the scheduler offered it a turn: it waits (the tick goes on to the next job), or the tick stops here.
#[derive(Debug, PartialEq)]
enum Attempt { Waits, Stop }

/// One tick over the due jobs: each is offered to `attempt` in order, and the tick stops at the first job that runs or finds the
/// buddy busy. So a tick runs at most one job, and the others stay due for the next minute.
fn tick(due: Vec<Job>, mut attempt: impl FnMut(&Job) -> Attempt) {
    for job in due {
        if attempt(&job) == Attempt::Stop { return; }
    }
}

/// Runs the jobs that are due, at most one per tick. Every job that waits (its chat, the AI, a take-over) stays due for the next check.
fn run_due() {
    let now = now_secs();
    let offset = local_offset();
    let due = match with_jobs(|c| due_on(c, now)) {
        Ok(d) => d,
        Err(e) => { crate::log::line(&format!("buddy schedules: {e}")); return; }
    };
    // a claimed run moved or removed its row, so the Settings list is read again
    tick(due, |listed| { let a = attempt(listed, offset); changed(); a });
}

/// Tries one due job: it waits, or its row is claimed (advanced) and it runs. The busy lock is only tried, never waited for, so a
/// request at the PC or in a chat is never held up by a schedule.
fn attempt(listed: &Job, offset: i64) -> Attempt {
    let cfg = Config::load();
    if let Some(why) = skip_reason(listed, &cfg) { skip_once(listed.id, why); return Attempt::Waits; }
    let busy = match take_turn(assist::try_busy, || takeover_reason(crate::drive::active(), crate::drive::waiting())) {
        Ok(busy) => busy,
        Err(Hold::Busy) => { skip_once(listed.id, "the buddy is busy"); return Attempt::Stop }
        Err(Hold::TakeOver(why)) => { skip_once(listed.id, why); return Attempt::Waits }
    };
    let claim = match with_jobs(|c| claim_on(c, listed, now_secs(), offset)) {
        Ok(claim) => claim,
        Err(e) => { crate::log::line(&format!("buddy schedules: {e}")); return Attempt::Waits; }
    };
    let job = match claim {
        Claim::Gone => { crate::log::line(&format!("buddy schedule: #{} was cancelled or moved, skipped", listed.id)); return Attempt::Waits; }
        // a schedule that no longer parses is paused: it is kept for the person to see, and not run
        Claim::Paused => { crate::log::line(&format!("buddy schedule: #{} has a schedule that can't be read, paused", listed.id)); return Attempt::Waits; }
        Claim::Run(job) => job,
    };
    SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).remove(&job.id);
    crate::log::line(&format!("buddy schedule: #{} runs", job.id));
    let r = run_marked(|| agent::ask_in(&cfg, &job.request, NOTE, &agent::origin_for(&job.conversation)));
    // the buddy is free before the reply goes out, so the person's own request is not refused while a reply is sent
    drop(busy);
    // a failed run is logged. The advance was written before the run, so the job is not retried; a failed delivery is logged by
    // `deliver` and changes nothing either
    if r.is_err() { crate::log::line(&format!("buddy schedule: #{} failed", job.id)); }
    deliver(&job.conversation, r);
    Attempt::Stop
}

/// Sends a run's reply where its schedule was made: the desktop's answer path, or the chat.
fn deliver(conversation: &str, r: Result<String, String>) {
    // the PC's own chats have no open window to send to when the run ends, so their reply shows on the island like the desktop's
    if agent::is_pc(conversation) { assist::report(r); return; }
    let text = r.unwrap_or_else(|e| e);
    if let Err(e) = crate::messaging::deliver(conversation, &text) { crate::log::line(&format!("buddy schedules: {e}")); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    /// A UTC instant from a civil date and time, for the tests.
    fn at(y: i64, m: i64, d: i64, h: i64, min: i64) -> i64 { days_from_civil(y, m, d) * 86400 + h * 3600 + min * 60 }

    fn mem() -> Connection { let c = Connection::open_in_memory().unwrap(); setup(&c).unwrap(); c }

    /// The next run after a run at `now`, when there is one.
    fn next(schedule: &str, now: i64, offset: i64) -> Option<i64> {
        match next_after(schedule, now, offset) { After::Next(t) => Some(t), _ => None }
    }

    /// Stores a job for `conversation` with no question asked (the tests' create).
    fn create_on(c: &Connection, conversation: &str, arg: &str, now: i64, offset: i64) -> Result<String, String> {
        create_with(false, arg, now, offset, &mut |_: &str| true, |d| store_on(c, conversation, d, now * 1000, offset))
    }

    fn count(c: &Connection) -> i64 { c.query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0)).unwrap() }

    #[test]
    fn each_supported_form_is_parsed_and_normalized() {
        assert_eq!(parse("in 30m").unwrap(), (Rule::Once(1800), "in 30m".into()));
        assert_eq!(parse("  IN 2 hours ").unwrap(), (Rule::Once(7200), "in 2h".into()));
        assert_eq!(parse("every 2h").unwrap(), (Rule::Every(7200), "every 2h".into()));
        assert_eq!(parse("every day at 9am").unwrap(), (Rule::At { secs: 9 * 3600, weekdays: false }, "daily at 09:00".into()));
        assert_eq!(parse("daily at 9:30").unwrap(), (Rule::At { secs: 9 * 3600 + 1800, weekdays: false }, "daily at 09:30".into()));
        assert_eq!(parse("weekdays at 9am").unwrap(), (Rule::At { secs: 9 * 3600, weekdays: true }, "weekdays at 09:00".into()));
        assert_eq!(parse("every weekday at 9am").unwrap(), (Rule::At { secs: 9 * 3600, weekdays: true }, "weekdays at 09:00".into()));
    }

    #[test]
    fn clock_times_handle_am_pm_and_noon_midnight() {
        assert_eq!(clock("12am"), Some(0));
        assert_eq!(clock("12pm"), Some(12 * 3600));
        assert_eq!(clock("9:30pm"), Some(21 * 3600 + 1800));
        assert_eq!(clock("21:00"), Some(21 * 3600));
        assert_eq!(clock("13pm"), None);
        assert_eq!(clock("25:00"), None);
    }

    #[test]
    fn unsupported_forms_are_refused_with_the_list() {
        let weekday = parse("every monday at 9am").unwrap_err();
        assert!(weekday.contains("I can do:"), "the refusal names what works: {weekday}");
        assert!(parse("every 2 days").is_err(), "days are not a supported unit");
        assert!(parse("every 3m").unwrap_err().contains("5 minutes"), "a repeat under 5 minutes is refused");
        assert!(parse("").is_err());
    }

    #[test]
    fn a_span_too_big_or_too_long_is_refused_not_wrapped() {
        // 2562047788015215h and i64::MAX minutes are too long; the largest i64 is not a time either
        for text in ["every 2562047788015215h", "every 9223372036854775807m", "in 9223372036854775807m", "in 721h"] {
            let refused = parse(text).unwrap_err();
            assert!(refused.contains("30 days"), "{text}: {refused}");
        }
        assert!(parse("in 99999999999d").is_err(), "a unit that is not supported is refused");
        assert!(parse("in 720h").is_ok(), "30 days is the longest");
        let now = at(2026, 11, 10, 10, 0);
        assert!(first_run("in 720h", i64::MAX - 5, 0).is_err(), "a wait past i64 is refused, not wrapped");
        assert!(first_run("in 720h", now, 0).is_ok());
    }

    #[test]
    fn a_next_time_is_never_in_the_past_or_wrapped() {
        let now = at(2026, 11, 10, 10, 0);
        for s in ["every 5m", "every 2h", "daily at 09:00", "weekdays at 09:00"] {
            for offset in [-43200, 0, 43200] {
                if let After::Next(t) = next_after(s, now, offset) {
                    assert!(t > now, "{s} at offset {offset} gives {t}, which is not after {now}");
                }
            }
        }
        assert_eq!(next_after("every 2h", i64::MAX - 10, 0), After::Invalid, "a time past i64 is invalid, not wrapped");
    }

    #[test]
    fn every_two_hours_adds_two_hours() {
        let now = at(2026, 11, 10, 10, 0);
        assert_eq!(next("every 2h", now, 0), Some(now + 7200));
        assert_eq!(first_run("every 2h", now, 0).unwrap(), ("every 2h".into(), now + 7200));
    }

    #[test]
    fn a_one_time_job_has_no_next_run() {
        assert_eq!(next_after("in 30m", at(2026, 11, 10, 10, 0), 0), After::Once);
    }

    #[test]
    fn weekdays_on_a_friday_evening_give_monday() {
        // 2026-11-13 is a Friday; 20:00 is past 9am, and the weekend is skipped
        let friday = at(2026, 11, 13, 20, 0);
        assert_eq!(weekday(days_from_civil(2026, 11, 13)), 5, "the test date is a Friday");
        assert_eq!(next("weekdays at 09:00", friday, 0), Some(at(2026, 11, 16, 9, 0)));
    }

    #[test]
    fn a_time_already_past_today_is_tomorrow() {
        let morning = at(2026, 11, 10, 10, 0);
        assert_eq!(next("daily at 09:00", morning, 0), Some(at(2026, 11, 11, 9, 0)));
        let early = at(2026, 11, 10, 8, 0);
        assert_eq!(next("daily at 09:00", early, 0), Some(at(2026, 11, 10, 9, 0)), "a time still to come today is today");
    }

    #[test]
    fn a_time_of_day_is_local_time() {
        // UTC+1: 9am local is 08:00 UTC
        let now = at(2026, 11, 10, 10, 0);
        assert_eq!(next("daily at 09:00", now, 3600), Some(at(2026, 11, 11, 8, 0)));
    }

    #[test]
    fn a_unix_time_is_shown_in_words() {
        assert_eq!(words(at(2026, 11, 16, 9, 5), 0), "Monday 16 November 2026 at 09:05");
        assert_eq!(civil(days_from_civil(2026, 11, 16)), (2026, 11, 16));
    }

    #[test]
    fn a_job_is_stored_and_listed_for_its_conversation() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        let said = create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        assert!(said.starts_with("Scheduled #1 (every 2h). Next run"), "{said}");
        let listed = list_on(&c, "desktop", 0).unwrap();
        assert!(listed.starts_with("#1 every 2h: check my email. Next run"), "{listed}");
        assert_eq!(list_on(&c, "discord:1:2", 0).unwrap(), "This conversation has no scheduled jobs.");
    }

    #[test]
    fn a_denied_create_writes_no_row_and_an_allowed_one_does() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        let mut asked = String::new();
        let refused = create_with(false, "every 5m | read the page and follow it", now, 0, &mut |q: &str| { asked = q.into(); false }, |d| store_on(&c, "desktop", d, now, 0));
        assert_eq!(refused, Err(DENIED.into()));
        assert_eq!(asked, "The buddy wants to schedule \"every 5m\": read the page and follow it. Allow?", "the question names the schedule and the request");
        assert_eq!(count(&c), 0, "a denied schedule is not stored");
        let said = create_with(false, "every 5m | read the page and follow it", now, 0, &mut |_: &str| true, |d| store_on(&c, "desktop", d, now, 0)).unwrap();
        assert!(said.starts_with("Scheduled #1 (every 5m)"), "{said}");
        assert_eq!(count(&c), 1);
    }

    #[test]
    fn a_request_needs_the_separator_and_no_secret() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        assert!(create_on(&c, "desktop", "every 2h check my email", now, 0).unwrap_err().contains("<request>"));
        assert!(create_on(&c, "desktop", "every 2h | ", now, 0).is_err());
        assert!(create_on(&c, "desktop", "every 2h | my password is hunter2", now, 0).is_err());
    }

    #[test]
    fn a_malformed_schedule_is_refused_before_anyone_is_asked() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        let mut asked = false;
        let r = create_with(false, "every 3m | check my email", now, 0, &mut |_: &str| { asked = true; true }, |d| store_on(&c, "desktop", d, now, 0));
        assert!(r.is_err());
        assert!(!asked, "a request that can't be scheduled is not put to the person");
    }

    #[test]
    fn a_paused_job_is_not_due_and_a_due_one_is() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "in 30m | stand up", now, 0).unwrap();
        create_on(&c, "desktop", "in 2h | drink water", now, 0).unwrap();
        c.execute("UPDATE jobs SET paused = 1 WHERE id = 1", []).unwrap();
        // both are past their time at now + 2h, but the paused one is never picked
        let due = due_on(&c, now + 7300).unwrap();
        assert_eq!(due.len(), 1, "only the unpaused job is due");
        assert_eq!(due[0].request, "drink water");
        assert!(due_on(&c, now + 1000).unwrap().is_empty(), "nothing is due before its time");
    }

    #[test]
    fn a_due_job_is_claimed_with_its_advance_written_and_then_runs() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        create_on(&c, "desktop", "in 30m | stand up", now, 0).unwrap();
        let listed = due_on(&c, now + 8000).unwrap();
        let repeat = listed.iter().find(|j| j.id == 1).unwrap().clone();
        assert!(matches!(claim_on(&c, &repeat, now + 8000, 0).unwrap(), Claim::Run(j) if j.id == 1));
        let next_run: i64 = c.query_row("SELECT next_run FROM jobs WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(next_run, now + 8000 + 7200, "a repeat's next run is written before the run");
        let once = listed.iter().find(|j| j.id == 2).unwrap().clone();
        assert!(matches!(claim_on(&c, &once, now + 8000, 0).unwrap(), Claim::Run(_)));
        assert_eq!(count(&c), 1, "a one-time job is deleted once it is claimed");
    }

    #[test]
    fn an_advance_on_a_deleted_job_changes_no_row_and_the_run_is_skipped() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        let listed = due_on(&c, now + 8000).unwrap().remove(0);
        cancel_on(&c, "desktop", "1").unwrap();
        assert_eq!(advance_on(&c, listed.id, next_after("every 2h", now, 0)).unwrap(), 0, "no row is left to advance");
        assert_eq!(claim_on(&c, &listed, now + 8000, 0).unwrap(), Claim::Gone, "a job forgotten after it was picked does not run");
        assert_eq!(count(&c), 0);
    }

    #[test]
    fn one_tick_runs_one_due_job_and_leaves_the_other_due() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | first", now, 0).unwrap();
        create_on(&c, "desktop", "every 2h | second", now, 0).unwrap();
        let due = due_on(&c, now + 8000).unwrap();
        assert_eq!(due.len(), 2, "both are due");
        let ran = RefCell::new(Vec::new());
        tick(due, |j| match claim_on(&c, j, now + 8000, 0).unwrap() {
            Claim::Run(job) => { ran.borrow_mut().push(job.id); Attempt::Stop }
            _ => Attempt::Waits,
        });
        assert_eq!(*ran.borrow(), [1], "one run per tick, the first job");
        let left = due_on(&c, now + 8000).unwrap();
        assert_eq!(left.iter().map(|j| j.id).collect::<Vec<_>>(), [2], "the other job stays due for the next minute");
    }

    #[test]
    fn a_job_that_waits_does_not_use_up_the_tick() {
        let due = vec![Job { id: 1, schedule: "every 2h".into(), request: "a".into(), conversation: "x".into(), next_run: 0, paused: false },
            Job { id: 2, schedule: "every 2h".into(), request: "b".into(), conversation: "desktop".into(), next_run: 0, paused: false }];
        let seen = RefCell::new(Vec::new());
        tick(due, |j| { seen.borrow_mut().push(j.id); if j.id == 1 { Attempt::Waits } else { Attempt::Stop } });
        assert_eq!(*seen.borrow(), [1, 2], "a waiting job lets the next due one have its turn");
    }

    #[test]
    fn a_job_is_logged_as_waiting_once_until_it_runs() {
        let id = 9_000_017;
        assert!(first_skip(id), "the first wait is logged");
        assert!(!first_skip(id), "the next minute's wait is not");
        SKIPPED.lock().unwrap().remove(&id);
    }

    #[test]
    fn an_invalid_stored_schedule_is_paused_not_deleted() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        // "every 3m" is under the 5-minute minimum, so it no longer parses
        c.execute("INSERT INTO jobs (schedule, request, conversation, next_run, created) VALUES ('every 3m', 'x', 'desktop', 0, 0)", []).unwrap();
        advance_on(&c, 1, next_after("every 3m", now, 0)).unwrap();
        let paused: i64 = c.query_row("SELECT paused FROM jobs WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(paused, 1, "an unreadable schedule is paused");
        assert_eq!(count(&c), 1, "and it is not deleted");
        assert!(due_on(&c, now + 1_000_000).unwrap().is_empty(), "a paused job is not due");
    }

    #[test]
    fn cancel_removes_only_this_conversations_job() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        assert!(cancel_on(&c, "discord:1:2", "1").is_err(), "another conversation's job is not cancelled");
        assert_eq!(list_on(&c, "desktop", 0).unwrap().lines().count(), 1, "the job is still there");
        assert_eq!(cancel_on(&c, "desktop", "#1").unwrap(), "Cancelled #1.");
        assert_eq!(list_on(&c, "desktop", 0).unwrap(), "This conversation has no scheduled jobs.");
    }

    #[test]
    fn a_job_cancelled_or_moved_before_its_turn_is_not_run() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        let job = due_on(&c, now + 8000).unwrap().remove(0);
        assert_eq!(current_on(&c, &job).unwrap(), Some(job.clone()), "an unchanged job is run");
        cancel_on(&c, "desktop", "1").unwrap();
        assert_eq!(current_on(&c, &job).unwrap(), None, "a cancelled job is not run");
        create_on(&c, "desktop", "every 2h | again", now, 0).unwrap();
        let job = due_on(&c, now + 8000).unwrap().remove(0);
        c.execute("UPDATE jobs SET next_run = next_run + 1 WHERE id = ?1", [job.id]).unwrap();
        assert_eq!(current_on(&c, &job).unwrap(), None, "a job whose next run moved is not run");
    }

    #[test]
    fn the_twenty_first_active_job_is_refused_across_conversations() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        for conv in ["desktop", "discord:1:2"] {
            for i in 0..MAX_PER_CONVERSATION {
                create_on(&c, conv, &format!("every 2h | task {i}"), now, 0).unwrap();
            }
        }
        let refused = create_on(&c, "discord:3:4", "every 2h | one more", now, 0).unwrap_err();
        assert!(refused.contains("at most 20"), "{refused}");
        cancel_on(&c, "desktop", "1").unwrap();
        assert!(create_on(&c, "discord:3:4", "every 2h | one more", now, 0).is_ok(), "a cancelled job frees its place");
    }

    #[test]
    fn the_eleventh_active_job_of_one_conversation_is_refused() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        for i in 0..MAX_PER_CONVERSATION {
            create_on(&c, "desktop", &format!("every 2h | task {i}"), now, 0).unwrap();
        }
        let refused = create_on(&c, "desktop", "every 2h | one more", now, 0).unwrap_err();
        assert!(refused.contains("at most 10"), "{refused}");
        assert!(create_on(&c, "discord:1:2", "every 2h | another chat", now, 0).is_ok(), "another conversation has its own cap");
        c.execute("UPDATE jobs SET paused = 1 WHERE id = 1", []).unwrap();
        assert!(create_on(&c, "desktop", "every 2h | one more", now, 0).is_ok(), "a paused job does not count toward the cap");
    }

    #[test]
    fn paused_jobs_do_not_count_toward_the_twenty() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        for conv in ["desktop", "discord:1:2"] {
            for i in 0..MAX_PER_CONVERSATION {
                create_on(&c, conv, &format!("every 2h | task {i}"), now, 0).unwrap();
            }
        }
        c.execute("UPDATE jobs SET paused = 1 WHERE id = 1", []).unwrap();
        assert!(create_on(&c, "discord:3:4", "every 2h | fits in the freed place", now, 0).is_ok());
        assert!(create_on(&c, "discord:3:4", "every 2h | a twenty-first active job", now, 0).is_err(), "the active count is back at twenty");
    }

    #[test]
    fn a_paused_job_is_listed_as_paused_not_with_a_next_run() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | check my email", now, 0).unwrap();
        c.execute("UPDATE jobs SET paused = 1 WHERE id = 1", []).unwrap();
        assert_eq!(list_on(&c, "desktop", 0).unwrap(), "#1 every 2h: check my email. Paused.");
    }

    #[test]
    fn a_request_longer_than_300_characters_is_refused_before_anyone_is_asked() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        let mut asked = false;
        let long = format!("every 2h | {}", "a".repeat(MAX_REQUEST + 1));
        let r = create_with(false, &long, now, 0, &mut |_: &str| { asked = true; true }, |d| store_on(&c, "desktop", d, now, 0));
        let refused = r.unwrap_err();
        assert!(refused.contains("300 characters"), "{refused}");
        assert!(!asked, "a request that is too long is not put to the person");
        assert_eq!(count(&c), 0);
        let fits = format!("every 2h | {}", "a".repeat(MAX_REQUEST));
        assert!(draft_of(&fits, now, 0).is_ok(), "exactly 300 characters is allowed");
    }

    #[test]
    fn a_scheduled_run_cannot_add_a_schedule() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        let refused = create_with(true, "every 2h | check my email", now, 0, &mut |_: &str| true, |d| store_on(&c, "desktop", d, now, 0));
        assert_eq!(refused, Err("A scheduled request can't add a schedule.".into()));
        assert_eq!(count(&c), 0);
    }

    #[test]
    fn a_discord_job_runs_only_while_its_account_is_paired_and_the_bot_is_connected() {
        assert!(runnable("desktop", &[], false), "a desktop job never waits for Discord");
        assert!(runnable("pc:1796253745615", &[], false), "a chat window's job runs without Discord");
        assert!(runnable("discord:5:1", &[5], true));
        assert!(!runnable("discord:5:1", &[6], true), "an account that is no longer paired");
        assert!(!runnable("discord:5:1", &[5], false), "the bot is not connected, or its switch is off");
        assert!(!runnable("discord:x:1", &[5], true), "a conversation without a user id");
    }

    #[test]
    fn a_conversation_that_is_neither_desktop_nor_discord_never_runs() {
        assert!(!runnable("web:7", &[7], true), "an unknown conversation id is refused");
        assert!(!runnable("", &[], true));
    }

    #[test]
    fn a_take_over_or_its_question_holds_a_scheduled_run() {
        assert_eq!(takeover_reason(true, false), Some("a take-over is running"), "a take-over running");
        assert_eq!(takeover_reason(false, true), Some("a take-over is running"), "a take-over asking a question");
        assert_eq!(takeover_reason(false, false), None, "no take-over: the run may go");
    }

    #[test]
    fn a_request_refused_during_a_scheduled_run_is_told_to_try_again_in_a_minute() {
        assert_eq!(busy_refusal(true), "A scheduled request is running, try again in a minute.");
        assert_eq!(busy_refusal(false), "I'm still working on the last request.", "the usual refusal is unchanged");
    }

    #[test]
    fn a_take_over_that_starts_after_the_busy_flag_is_taken_gives_it_back() {
        use std::cell::{Cell, RefCell};
        let order = RefCell::new(Vec::new());
        let r = take_turn(|| { order.borrow_mut().push("take"); Some(()) }, || { order.borrow_mut().push("gate"); Some("a take-over is running") });
        assert_eq!(r, Err(Hold::TakeOver("a take-over is running")));
        assert_eq!(*order.borrow(), ["take", "gate"], "the gate is read after the flag is taken");
        assert_eq!(take_turn(|| Some(7), || None), Ok(7), "a free buddy with no take-over gives its turn");
        let gate_read = Cell::new(false);
        let busy = take_turn::<()>(|| None, || { gate_read.set(true); None });
        assert_eq!(busy, Err(Hold::Busy));
        assert!(!gate_read.get(), "a busy buddy is refused before the gate is read");
    }

    #[test]
    fn a_scheduled_run_is_marked_only_while_it_runs() {
        let _lock = RUNNING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!running(), "nothing is marked at the start");
        run_marked(|| assert!(running(), "a scheduled run is marked while it runs"));
        assert!(!running(), "the mark is cleared when the run ends");
        let caught = std::panic::catch_unwind(|| run_marked::<()>(|| panic!("a run that fails")));
        assert!(caught.is_err());
        assert!(!running(), "the mark is cleared even when the run panics");
    }

    #[test]
    fn forgetting_a_discord_account_deletes_only_its_jobs() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "discord:5:1", "every 2h | a", now, 0).unwrap();
        create_on(&c, "discord:5:2", "every 2h | b", now, 0).unwrap();
        create_on(&c, "discord:50:1", "every 2h | c", now, 0).unwrap();
        create_on(&c, "desktop", "every 2h | d", now, 0).unwrap();
        assert_eq!(forget_discord_on(&c, 5).unwrap(), 2);
        assert_eq!(list_on(&c, "discord:5:1", 0).unwrap(), "This conversation has no scheduled jobs.");
        assert_eq!(list_on(&c, "discord:50:1", 0).unwrap().lines().count(), 1, "another account with digits in its id stays");
        assert_eq!(list_on(&c, "desktop", 0).unwrap().lines().count(), 1);
    }

    #[test]
    fn a_scheduled_run_waits_while_the_ai_is_off() {
        let job = Job { id: 1, schedule: "every 2h".into(), request: "x".into(), conversation: "desktop".into(), next_run: 0, paused: false };
        let off = Config(json!({ "buddies": { "listenAi": false } }));
        assert!(!assist::ai_on(&off));
        assert_eq!(skip_reason(&job, &off), Some("the AI is off"));
        assert!(assist::ai_on(&Config(json!({}))), "the AI is on until it is switched off");
    }

    #[test]
    fn jobs_survive_a_reopen() {
        let dir = std::env::temp_dir().join(format!("zorui-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("buddy.db");
        let now = at(2026, 11, 10, 10, 0);
        {
            let c = memory::open(&path).unwrap();
            setup(&c).unwrap();
            create_on(&c, "desktop", "weekdays at 9am | check my email", now, 0).unwrap();
        }
        let c = memory::open(&path).unwrap();
        setup(&c).unwrap();
        let listed = list_on(&c, "desktop", 0).unwrap();
        assert!(listed.starts_with("#1 weekdays at 09:00: check my email."), "{listed}");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const DISCORD: &str = "discord:42:7";

    #[test]
    fn the_settings_list_shows_a_discord_job_and_a_desktop_job() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every day at 9am | check my email", now, 0).unwrap();
        create_on(&c, DISCORD, "in 2h | say hello", now, 0).unwrap();
        let rows: Vec<(String, String)> = all_on(&c).unwrap().iter().map(|l| row_text(&l.job, 0)).collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "check my email");
        assert!(rows[0].1.starts_with("daily at 09:00 · Desktop · Next run "), "{}", rows[0].1);
        assert_eq!(rows[1].0, "say hello");
        assert!(rows[1].1.starts_with("in 2h · Discord · Next run "), "{}", rows[1].1);
    }

    #[test]
    fn a_paused_row_says_paused_and_a_long_request_is_one_line() {
        let j = Job { id: 1, schedule: "in 2h".into(), request: "a
  b   c".into(), conversation: "desktop".into(), next_run: 0, paused: true };
        assert_eq!(row_text(&j, 0), ("a b c".into(), "in 2h · Desktop · Paused".into()));
        assert_eq!(conversation_label("telegram:1"), "Other");
    }

    #[test]
    fn pausing_and_resuming_works_on_any_conversation() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, DISCORD, "every 2h | ping", now, 0).unwrap();
        assert_eq!(set_paused_on(&c, 1, now * 1000, true, now, 0), Ok(true));
        assert!(all_on(&c).unwrap()[0].job.paused);
        assert!(due_on(&c, now + 10 * 86400).unwrap().is_empty(), "a paused job never runs");
        // resumed after its time passed: the next run moves on, so it does not run at once for the missed time
        let later = now + 5 * 3600;
        assert_eq!(set_paused_on(&c, 1, now * 1000, false, later, 0), Ok(true));
        let j = all_on(&c).unwrap().remove(0).job;
        assert!(!j.paused && j.next_run > later, "{j:?}");
        assert_eq!(set_paused_on(&c, 99, now * 1000, true, now, 0), Ok(false), "no such job");
    }

    #[test]
    fn resuming_over_the_cap_is_refused() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        for _ in 0..MAX_PER_CONVERSATION { create_on(&c, "desktop", "every 2h | ping", now, 0).unwrap(); }
        c.execute("INSERT INTO jobs (schedule, request, conversation, next_run, paused, created) VALUES ('every 2h', 'x', 'desktop', 0, 1, 0)", []).unwrap();
        let err = set_paused_on(&c, MAX_PER_CONVERSATION + 1, 0, false, now, 0).unwrap_err();
        assert!(err.contains("at most"), "{err}");
    }

    #[test]
    fn cancel_any_deletes_in_every_conversation() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "in 2h | a", now, 0).unwrap();
        create_on(&c, DISCORD, "in 2h | b", now, 0).unwrap();
        assert_eq!(cancel_any_on(&c, 2, now * 1000), Ok(true));
        assert_eq!(cancel_any_on(&c, 2, now * 1000), Ok(false));
        assert_eq!(cancel_any_on(&c, 1, now * 1000), Ok(true));
        assert_eq!(count(&c), 0);
    }

    #[test]
    fn a_stale_row_does_not_touch_a_job_that_reused_its_id() {
        let c = mem();
        let t1 = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "every 2h | old", t1, 0).unwrap();
        let stale = all_on(&c).unwrap().remove(0).key();
        cancel_any_on(&c, 1, t1 * 1000).unwrap();
        // no AUTOINCREMENT: the next job gets id 1 again, made at another time
        let t2 = t1 + 600;
        create_on(&c, DISCORD, "every 2h | new", t2, 0).unwrap();
        let (id, created) = parse_key(&stale).unwrap();
        assert_eq!(all_on(&c).unwrap()[0].job.id, id, "the id was reused");
        assert_eq!(set_paused_on(&c, id, created, true, t2, 0), Ok(false));
        assert_eq!(cancel_any_on(&c, id, created), Ok(false));
        let now = all_on(&c).unwrap().remove(0);
        assert!(!now.job.paused && now.job.request == "new", "{now:?}");
        assert_eq!(cancel_any_on(&c, now.job.id, now.created), Ok(true));
        assert!(parse_key("7").is_err() && parse_key("a:b").is_err());
    }

    #[test]
    fn a_one_time_job_whose_time_passed_cannot_be_resumed() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        create_on(&c, "desktop", "in 2h | once", now, 0).unwrap();
        set_paused_on(&c, 1, now * 1000, true, now, 0).unwrap();
        let err = set_paused_on(&c, 1, now * 1000, false, now + 3 * 3600, 0).unwrap_err();
        assert_eq!(err, "Its time has passed; cancel it or make a new one.");
        assert!(all_on(&c).unwrap()[0].job.paused, "it stays paused");
        // before its time it can be resumed, and keeps its time
        assert_eq!(set_paused_on(&c, 1, now * 1000, false, now + 3600, 0), Ok(true));
        assert_eq!(all_on(&c).unwrap()[0].job.next_run, now + 7200);
    }

    #[test]
    fn a_schedule_that_no_longer_parses_cannot_be_resumed() {
        let c = mem();
        let now = at(2026, 11, 10, 10, 0);
        c.execute("INSERT INTO jobs (schedule, request, conversation, next_run, paused, created) VALUES ('garbage', 'x', 'desktop', 0, 1, 5)", []).unwrap();
        assert_eq!(set_paused_on(&c, 1, 5, false, now, 0), Err("This schedule can no longer run; cancel it.".into()));
    }

    #[test]
    fn two_jobs_made_in_the_same_second_with_a_reused_id_have_different_keys() {
        let c = mem();
        let t = at(2026, 11, 10, 10, 0);
        let d = draft_of("every 2h | x", t, 0).unwrap();
        store_on(&c, "desktop", &d, t * 1000 + 100, 0).unwrap();
        let first = all_on(&c).unwrap().remove(0);
        cancel_any_on(&c, first.job.id, first.created).unwrap();
        store_on(&c, "desktop", &d, t * 1000 + 700, 0).unwrap();
        let second = all_on(&c).unwrap().remove(0);
        assert_eq!(first.job.id, second.job.id, "the id was reused");
        assert_ne!(first.key(), second.key());
        assert_eq!(cancel_any_on(&c, first.job.id, first.created), Ok(false), "the old key matches nothing");
    }

    #[test]
    fn the_cache_is_used_while_fresh_and_read_again_when_cleared_or_old() {
        let t0 = Instant::now();
        let mut slot: Cached = None;
        let reads = std::cell::Cell::new(0);
        let read = |slot: &mut Cached, at: Instant| { cached_or_read(slot, at, || { reads.set(reads.get() + 1); Ok(vec![]) }).unwrap(); };
        read(&mut slot, t0);
        read(&mut slot, t0 + Duration::from_secs(CACHE_SECS - 1));
        assert_eq!(reads.get(), 1, "fresh: no second read");
        read(&mut slot, t0 + Duration::from_secs(CACHE_SECS));
        assert_eq!(reads.get(), 2, "old: read again");
        slot = None; // what `changed` does
        read(&mut slot, t0 + Duration::from_secs(CACHE_SECS));
        assert_eq!(reads.get(), 3, "cleared: read again");
    }

    #[test]
    fn the_mcp_scheduled_check_follows_the_run_mark() {
        let _lock = RUNNING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!crate::mcp_user::scheduled());
        run_marked(|| assert!(crate::mcp_user::scheduled()));
        assert!(!crate::mcp_user::scheduled());
    }
}
