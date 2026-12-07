//! In-app schedules (design 5.1).
//!
//! A report's `schedule` (daily or on some weekdays, at one or more local
//! times) runs only on a computer where someone turned it on: the turned-on
//! schedules are kept apart from the project, in `schedules.json` in the app
//! data folder, each with the hash of the definition it was turned on for.
//! A project shared from elsewhere never writes files or calls webhooks just
//! because it was opened, and a definition changed elsewhere (another hash)
//! is not run until someone confirms it again.
//!
//! The app checks every [`TICK`]. Times that went by while the app was closed
//! or the computer asleep are *missed*: written to the history as `missed`,
//! not run, unless the schedule has `catch_up`, in which case the latest
//! missed time of the current day runs once. Clock changes: a time that does
//! not exist that day (skipped by daylight saving) runs at the first minute
//! after the gap; a time that happens twice runs once, the first time.
//!
//! Two failed sign-ins in a row ([`AUTH_FAILURES_TO_PAUSE`]) stop the
//! schedule, so a wrong password is not tried over and over (and an account
//! is not locked).
//!
//! Everything here is plain data and time arithmetic; the app runs the
//! reports and shows the notices.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cellx_core::report::{Repeat, ReportSpec, Schedule, Weekday};
use chrono::{DateTime, Datelike, LocalResult, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use crate::runner::{exit, RunRecord, RunStatus};

/// How often the app checks its schedules.
pub const TICK: Duration = Duration::from_secs(30);
/// A time found this late (in milliseconds) still runs as scheduled; later
/// than this the app was not running at that time (closed, asleep).
pub const GRACE_MS: i64 = 2 * 60 * 1000;
/// Failed sign-ins in a row that stop a schedule.
pub const AUTH_FAILURES_TO_PAUSE: u32 = 2;
/// How far back missed times are counted.
const LOOKBACK_DAYS: i64 = 31;
/// The file of turned-on schedules in the app data folder.
pub const FILE: &str = "schedules.json";
/// Held by the app that runs the schedules, so two open CellX windows do
/// not both run them.
pub const LOCK_FILE: &str = "schedules.lock";

/// `"HH:MM"` (two digits each).
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    if text.len() != 5 || text.as_bytes()[2] != b':' {
        return None;
    }
    NaiveTime::parse_from_str(text, "%H:%M").ok()
}

fn runs_on(schedule: &Schedule, date: NaiveDate) -> bool {
    match &schedule.repeat {
        Repeat::Daily => true,
        Repeat::Weekly { days } => days.contains(&Weekday::from_index(date.weekday().num_days_from_monday())),
    }
}

/// The moment of local `time` on `date` in `tz`. A time skipped by a clock
/// change is moved to the first minute after the gap; a time that happens
/// twice is the first of the two.
pub fn resolve<Tz: TimeZone>(tz: &Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Tz>> {
    let naive = date.and_time(time);
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(t) => Some(t),
        LocalResult::Ambiguous(a, b) => Some(if a <= b { a } else { b }),
        LocalResult::None => {
            // Gaps are an hour, rarely more; look up to a day ahead.
            let mut n = naive;
            for _ in 0..24 * 60 {
                n += chrono::Duration::minutes(1);
                match tz.from_local_datetime(&n) {
                    LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => return Some(t),
                    LocalResult::None => {}
                }
            }
            None
        }
    }
}

/// The schedule's moments on one local date, earliest first, each once.
pub fn occurrences_on<Tz: TimeZone>(schedule: &Schedule, tz: &Tz, date: NaiveDate) -> Vec<DateTime<Tz>> {
    if !runs_on(schedule, date) {
        return Vec::new();
    }
    let mut out: Vec<DateTime<Tz>> = schedule.times.iter().filter_map(|t| parse_time(t)).filter_map(|t| resolve(tz, date, t)).collect();
    out.sort();
    out.dedup();
    out
}

/// The schedule's moments in `(after, until]`, earliest first.
pub fn occurrences_between<Tz: TimeZone>(schedule: &Schedule, after: &DateTime<Tz>, until: &DateTime<Tz>) -> Vec<DateTime<Tz>> {
    if until <= after {
        return Vec::new();
    }
    let tz = until.timezone();
    let first = after.with_timezone(&tz).date_naive() - chrono::Duration::days(1);
    let last = until.date_naive() + chrono::Duration::days(1);
    let mut out = Vec::new();
    let mut date = first;
    while date <= last {
        out.extend(occurrences_on(schedule, &tz, date).into_iter().filter(|t| t > after && t <= until));
        date += chrono::Duration::days(1);
    }
    out.sort();
    out.dedup();
    out
}

/// The schedule's first moment after `after`, or `None` when it has none
/// (no valid time, or no weekday).
pub fn next_after<Tz: TimeZone>(schedule: &Schedule, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    let tz = after.timezone();
    let start = after.date_naive();
    (0..=8).find_map(|d| occurrences_on(schedule, &tz, start + chrono::Duration::days(d)).into_iter().find(|t| t > after))
}

/// What to do about the schedule's moments since it was last looked at.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan<Tz: TimeZone> {
    /// The moment to run now.
    pub run: Option<DateTime<Tz>>,
    /// `run` is a late time run because of `catch_up`.
    pub caught_up: bool,
    /// Moments that went by without a run, earliest first.
    pub missed: Vec<DateTime<Tz>>,
}

/// Decides about the moments in `(last_checked, now]`: the latest runs if
/// it is no more than [`GRACE_MS`] old; otherwise all are missed, except that
/// with `catch_up` the latest of today runs once.
pub fn plan<Tz: TimeZone>(schedule: &Schedule, last_checked: &DateTime<Tz>, now: &DateTime<Tz>) -> Plan<Tz> {
    let mut out = Plan { run: None, caught_up: false, missed: Vec::new() };
    let oldest = now.clone() - chrono::Duration::days(LOOKBACK_DAYS);
    let from = if *last_checked < oldest { oldest } else { last_checked.clone() };
    let mut due = occurrences_between(schedule, &from, now);
    let Some(latest) = due.pop() else { return out };
    let late_ms = (now.clone() - latest.clone()).num_milliseconds();
    if late_ms <= GRACE_MS {
        out.run = Some(latest);
    } else if schedule.catch_up && latest.date_naive() == now.date_naive() {
        out.run = Some(latest);
        out.caught_up = true;
    } else {
        due.push(latest);
    }
    out.missed = due;
    out
}

/// Why a turned-on schedule does not run.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Paused {
    /// Sign-in failed [`AUTH_FAILURES_TO_PAUSE`] times in a row.
    Credentials { message: String },
    /// The definition is not the one the schedule was turned on for.
    Changed,
    /// The project no longer has the report, or it has no schedule.
    Removed,
}

/// A schedule turned on on this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ScheduleEntry {
    /// The project file's full path.
    pub project: String,
    pub report_id: String,
    pub report_name: String,
    /// [`ReportSpec::spec_hash`] of the definition it was turned on for.
    pub spec_hash: String,
    /// A copy of the definition's schedule (the hash covers it).
    pub schedule: Schedule,
    pub enabled_at_ms: i64,
    /// Moments up to this were dealt with (run, skipped or missed).
    pub last_checked_ms: i64,
    #[serde(default)]
    pub auth_failures: u32,
    #[serde(default)]
    pub paused: Option<Paused>,
}

impl ScheduleEntry {
    pub fn is_for(&self, project: &Path, report_id: &str) -> bool {
        self.report_id == report_id && same_project(Path::new(&self.project), project)
    }

    /// Counts a finished run: a refused or missing credential twice in a
    /// row pauses the schedule. Returns true when this run paused it.
    /// Runs that did not start (another run had the project) change nothing.
    pub fn after_run(&mut self, exit_code: i32, error: Option<&str>) -> bool {
        match exit_code {
            exit::CREDENTIAL => {
                self.auth_failures += 1;
                if self.auth_failures >= AUTH_FAILURES_TO_PAUSE && self.paused.is_none() {
                    self.paused = Some(Paused::Credentials { message: error.unwrap_or_default().to_string() });
                    return true;
                }
                false
            }
            exit::BUSY => false,
            _ => {
                self.auth_failures = 0;
                false
            }
        }
    }

    /// The report definition this entry may run, or why not.
    pub fn check<'a>(&self, reports: &'a [ReportSpec]) -> Result<&'a ReportSpec, Paused> {
        let spec = reports.iter().find(|r| r.id == self.report_id).ok_or(Paused::Removed)?;
        if spec.schedule.is_none() {
            return Err(Paused::Removed);
        }
        if spec.spec_hash() != self.spec_hash {
            return Err(Paused::Changed);
        }
        Ok(spec)
    }
}

/// The same project file (Windows paths ignore case).
pub fn same_project(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().to_string();
    let (a, b) = (full(a), full(b));
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

fn full_path(project: &Path) -> String {
    std::path::absolute(project).unwrap_or_else(|_| project.to_path_buf()).display().to_string()
}

/// A run the app should start now.
#[derive(Debug, Clone, PartialEq)]
pub struct DueRun {
    pub project: PathBuf,
    pub report_id: String,
    /// The scheduled moment (ms since the epoch).
    pub at_ms: i64,
    pub caught_up: bool,
}

/// The result of one check.
#[derive(Debug, Default)]
pub struct Tick {
    pub runs: Vec<DueRun>,
    /// History lines to write: missed times, and times skipped because the
    /// previous run had not finished.
    pub records: Vec<RunRecord>,
    /// The store changed and should be saved.
    pub changed: bool,
}

/// Every schedule turned on on this computer (`schedules.json`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ScheduleStore {
    #[serde(default)]
    pub entries: Vec<ScheduleEntry>,
}

pub fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

impl ScheduleStore {
    /// Reads `schedules.json`; none yet is an empty store. A file that
    /// cannot be read is set aside as `schedules.json.bad` (so it is not
    /// overwritten unseen) and the store starts empty.
    pub fn load(data_dir: &Path) -> ScheduleStore {
        let path = store_path(data_dir);
        let Ok(text) = fs::read_to_string(&path) else { return ScheduleStore::default() };
        match serde_json::from_str(&text) {
            Ok(store) => store,
            Err(_) => {
                let _ = fs::rename(&path, path.with_extension("json.bad"));
                ScheduleStore::default()
            }
        }
    }

    /// Writes `schedules.json` through a temporary file, so a crash never
    /// leaves half a file.
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(data_dir)?;
        let path = store_path(data_dir);
        let tmp = path.with_extension("json-tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)?;
        fs::rename(&tmp, &path)
    }

    pub fn find(&self, project: &Path, report_id: &str) -> Option<&ScheduleEntry> {
        self.entries.iter().find(|e| e.is_for(project, report_id))
    }

    pub fn find_mut(&mut self, project: &Path, report_id: &str) -> Option<&mut ScheduleEntry> {
        self.entries.iter_mut().find(|e| e.is_for(project, report_id))
    }

    /// Turns the report's schedule on (or on again, for its definition as it
    /// is now). Times before `now_ms` are not missed runs.
    pub fn enable(&mut self, project: &Path, spec: &ReportSpec, now_ms: i64) -> Result<(), String> {
        let schedule = spec.schedule.clone().ok_or("보고서에 예약이 없습니다")?;
        if schedule.times.iter().all(|t| parse_time(t).is_none()) {
            return Err("예약 시각이 없습니다".into());
        }
        if matches!(&schedule.repeat, Repeat::Weekly { days } if days.is_empty()) {
            return Err("요일을 하나 이상 고르세요".into());
        }
        let entry = ScheduleEntry {
            project: full_path(project),
            report_id: spec.id.clone(),
            report_name: spec.name.clone(),
            spec_hash: spec.spec_hash(),
            schedule,
            enabled_at_ms: now_ms,
            last_checked_ms: now_ms,
            auth_failures: 0,
            paused: None,
        };
        match self.find_mut(project, &spec.id) {
            Some(e) => *e = entry,
            None => self.entries.push(entry),
        }
        Ok(())
    }

    /// Turns the schedule off. True when there was one.
    pub fn disable(&mut self, project: &Path, report_id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !e.is_for(project, report_id));
        self.entries.len() != before
    }

    /// Follows edits made in this app: a schedule turned on for the old
    /// definition (`before`) moves to the new one (`after`); if the report
    /// was deleted or its schedule removed, it is turned off. Schedules that
    /// did not match the old definition either (changed elsewhere) stay
    /// waiting for a confirmation. True when anything changed.
    pub fn follow_edit(&mut self, project: &Path, before: &[ReportSpec], after: &[ReportSpec]) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < self.entries.len() {
            let e = &self.entries[i];
            if !same_project(Path::new(&e.project), project) {
                i += 1;
                continue;
            }
            let old = before.iter().find(|r| r.id == e.report_id);
            if old.is_none_or(|o| o.spec_hash() != e.spec_hash) {
                i += 1;
                continue;
            }
            match after.iter().find(|r| r.id == e.report_id) {
                Some(new) if new.schedule.is_some() => {
                    let hash = new.spec_hash();
                    let e = &mut self.entries[i];
                    if hash != e.spec_hash {
                        e.spec_hash = hash;
                        e.schedule = new.schedule.clone().unwrap_or_else(|| e.schedule.clone());
                        e.report_name = new.name.clone();
                        changed = true;
                    }
                    i += 1;
                }
                _ => {
                    self.entries.remove(i);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Looks at every running schedule at `now`: which run now, which times
    /// were missed. `busy` tells whether the report's previous run is still
    /// going (its time is then skipped). Paused schedules are left alone.
    pub fn collect<Tz: TimeZone>(&mut self, now: &DateTime<Tz>, busy: impl Fn(&ScheduleEntry) -> bool) -> Tick
    where
        Tz::Offset: std::fmt::Display,
    {
        let mut tick = Tick::default();
        let tz = now.timezone();
        let now_ms = now.timestamp_millis();
        for e in &mut self.entries {
            if e.paused.is_some() {
                continue;
            }
            if e.last_checked_ms > now_ms {
                // The clock was set back: start over from now.
                e.last_checked_ms = now_ms;
                tick.changed = true;
                continue;
            }
            let Some(last) = Utc.timestamp_millis_opt(e.last_checked_ms).single() else { continue };
            let p = plan(&e.schedule, &last.with_timezone(&tz), now);
            if p.run.is_none() && p.missed.is_empty() {
                continue;
            }
            e.last_checked_ms = now_ms;
            tick.changed = true;
            if !p.missed.is_empty() {
                tick.records.push(missed_record(e, &p.missed));
            }
            if let Some(at) = p.run {
                if busy(e) {
                    let mut r = schedule_record(e, &at, RunStatus::Skipped);
                    r.exit_code = exit::BUSY;
                    r.error = Some("이전 예약 실행이 아직 끝나지 않아 건너뛰었습니다".into());
                    tick.records.push(r);
                } else {
                    tick.runs.push(DueRun { project: PathBuf::from(&e.project), report_id: e.report_id.clone(), at_ms: at.timestamp_millis(), caught_up: p.caught_up });
                }
            }
        }
        tick
    }
}

fn schedule_record<Tz: TimeZone>(e: &ScheduleEntry, at: &DateTime<Tz>, status: RunStatus) -> RunRecord
where
    Tz::Offset: std::fmt::Display,
{
    let mut r = RunRecord::new(Path::new(&e.project), crate::runner::Trigger::AppSchedule.as_str(), false);
    r.report_id = e.report_id.clone();
    r.report_name = e.report_name.clone();
    r.started_at = at.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    r.started_at_ms = at.timestamp_millis().max(0) as u64;
    r.finished_at_ms = r.started_at_ms;
    r.status = status;
    r
}

/// One history line for the times that went by without a run.
pub fn missed_record<Tz: TimeZone>(e: &ScheduleEntry, missed: &[DateTime<Tz>]) -> RunRecord
where
    Tz::Offset: std::fmt::Display,
{
    let last = missed.last().expect("at least one missed time");
    let mut r = schedule_record(e, last, RunStatus::Missed);
    let shown: Vec<String> = missed.iter().rev().take(5).map(|t| t.format("%Y-%m-%d %H:%M").to_string()).collect();
    let more = if missed.len() > shown.len() { format!(" 외 {}번", missed.len() - shown.len()) } else { String::new() };
    r.error = Some(format!("앱이 꺼져 있었거나 PC가 잠들어 있어 예약 시각을 놓쳤습니다: {}{more}", shown.join(", ")));
    r
}

/// The history line of a time that was not run because the definition
/// changed or was removed.
pub fn paused_record<Tz: TimeZone>(e: &ScheduleEntry, at: &DateTime<Tz>, why: &Paused) -> RunRecord
where
    Tz::Offset: std::fmt::Display,
{
    let mut r = schedule_record(e, at, RunStatus::Skipped);
    r.exit_code = exit::INVALID;
    r.error = Some(
        match why {
            Paused::Changed => "보고서 정의가 이 PC에서 예약을 켠 뒤 바뀌어 실행하지 않았습니다. 자동 보고서에서 예약을 다시 켜세요",
            Paused::Removed => "프로젝트에 이 보고서나 예약이 없어 실행하지 않았습니다",
            Paused::Credentials { .. } => "자격 증명 실패로 예약이 멈춰 있습니다",
        }
        .into(),
    );
    r
}

/// Takes the schedules lock in the data folder: only the app that holds it
/// runs schedules. `None`: another CellX has it. The lock goes with the file
/// (and with the process, if it ends).
pub fn claim(data_dir: &Path) -> std::io::Result<Option<File>> {
    fs::create_dir_all(data_dir)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// The command that runs a report of a project the app does not have open:
/// the app's own executable with `run`.
pub fn child_command(exe: &Path, project: &Path, report_id: &str) -> Command {
    let mut c = Command::new(exe);
    c.arg("run").arg(project).args(["--report", report_id, "--trigger", "app-schedule", "--json"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// The run record a `run --json` child printed (the last JSON object in its
/// output), if it printed one.
pub fn parse_child_output(stdout: &str) -> Option<RunRecord> {
    let start = stdout.find('{')?;
    serde_json::from_str(stdout[start..].trim()).ok()
}

/// The record of a child that ended without printing one (crashed, killed).
/// The app writes it to the history itself.
pub fn child_failed_record(e: &ScheduleEntry, code: Option<i32>, stderr: &str) -> RunRecord {
    let mut r = RunRecord::new(Path::new(&e.project), crate::runner::Trigger::AppSchedule.as_str(), false);
    r.report_id = e.report_id.clone();
    r.report_name = e.report_name.clone();
    r.status = RunStatus::Failed;
    r.exit_code = code.unwrap_or(exit::STEP_FAILED);
    let tail: String = stderr.trim().chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
    r.error = Some(match code {
        Some(c) => format!("예약 실행 프로세스가 결과 없이 끝났습니다 (종료 코드 {c}){}", if tail.is_empty() { String::new() } else { format!(": {tail}") }),
        None => "예약 실행 프로세스가 결과 없이 끝났습니다".into(),
    });
    r
}

/// Whether a finished scheduled run should be shown as an OS notice.
pub fn worth_notice(r: &RunRecord) -> bool {
    matches!(r.status, RunStatus::Failed | RunStatus::Partial)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Local, NaiveDateTime};
    use chrono_tz::America::New_York;
    use chrono_tz::Asia::Seoul;

    fn daily(times: &[&str]) -> Schedule {
        Schedule { repeat: Repeat::Daily, times: times.iter().map(|t| t.to_string()).collect(), catch_up: false }
    }

    fn weekly(days: &[Weekday], times: &[&str]) -> Schedule {
        Schedule { repeat: Repeat::Weekly { days: days.to_vec() }, ..daily(times) }
    }

    fn at<Tz: TimeZone>(tz: &Tz, text: &str) -> DateTime<Tz> {
        let n = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap();
        tz.from_local_datetime(&n).earliest().unwrap()
    }

    fn show<Tz: TimeZone>(t: &DateTime<Tz>) -> String
    where
        Tz::Offset: std::fmt::Display,
    {
        t.format("%Y-%m-%d %H:%M %:z").to_string()
    }

    #[test]
    fn times_parse_strictly() {
        assert_eq!(parse_time("07:05"), NaiveTime::from_hms_opt(7, 5, 0));
        assert_eq!(parse_time("23:59"), NaiveTime::from_hms_opt(23, 59, 0));
        for bad in ["7:05", "24:00", "07:60", "0705", "07:05:00", ""] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn next_daily_time_and_several_times_a_day() {
        let s = daily(&["18:00", "07:00"]);
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-07 06:59")).unwrap()), "2026-12-07 07:00 +09:00");
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-07 07:00")).unwrap()), "2026-12-07 18:00 +09:00", "a time is not 'next' once it is now");
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-07 18:30")).unwrap()), "2026-12-08 07:00 +09:00");
        // Year end.
        assert_eq!(show(&next_after(&daily(&["00:00"]), &at(&Seoul, "2026-12-31 23:59")).unwrap()), "2027-01-01 00:00 +09:00");
    }

    #[test]
    fn next_weekly_time_picks_the_listed_days() {
        // 2026-12-07 is a Monday.
        let s = weekly(&[Weekday::Wed, Weekday::Fri], &["09:30"]);
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-07 10:00")).unwrap()), "2026-12-09 09:30 +09:00");
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-09 09:30")).unwrap()), "2026-12-11 09:30 +09:00");
        assert_eq!(show(&next_after(&s, &at(&Seoul, "2026-12-11 12:00")).unwrap()), "2026-12-16 09:30 +09:00", "next week's Wednesday");
        let only_monday = weekly(&[Weekday::Mon], &["07:00"]);
        assert_eq!(show(&next_after(&only_monday, &at(&Seoul, "2026-12-07 07:01")).unwrap()), "2026-12-14 07:00 +09:00", "a full week ahead");
        assert_eq!(next_after(&weekly(&[], &["07:00"]), &at(&Seoul, "2026-12-07 07:01")), None);
        assert_eq!(next_after(&daily(&["7:00"]), &at(&Seoul, "2026-12-07 07:01")), None, "no valid time");
    }

    #[test]
    fn a_time_skipped_by_daylight_saving_runs_after_the_gap() {
        // New York, 2026-03-08: 02:00 → 03:00.
        let s = daily(&["02:30"]);
        let next = next_after(&s, &at(&New_York, "2026-03-08 00:00")).unwrap();
        assert_eq!(show(&next), "2026-03-08 03:00 -04:00");
        assert_eq!(show(&next_after(&s, &next).unwrap()), "2026-03-09 02:30 -04:00");
        // 02:30 and 03:00 both land on 03:00: once.
        let both = daily(&["02:30", "03:00"]);
        let day = occurrences_on(&both, &New_York, NaiveDate::from_ymd_opt(2026, 3, 8).unwrap());
        assert_eq!(day.iter().map(show).collect::<Vec<_>>(), ["2026-03-08 03:00 -04:00"]);
    }

    #[test]
    fn a_time_that_happens_twice_runs_once() {
        // New York, 2026-11-01: 02:00 → 01:00, so 01:30 happens twice.
        let s = daily(&["01:30"]);
        let first = next_after(&s, &at(&New_York, "2026-11-01 00:00")).unwrap();
        assert_eq!(show(&first), "2026-11-01 01:30 -04:00");
        let second_pass = first.clone() + chrono::Duration::hours(1); // 01:30 -05:00
        assert_eq!(show(&second_pass), "2026-11-01 01:30 -05:00");
        assert_eq!(show(&next_after(&s, &first).unwrap()), "2026-11-02 01:30 -05:00", "not again an hour later");
        let all = occurrences_between(&s, &at(&New_York, "2026-11-01 00:00"), &(second_pass + chrono::Duration::minutes(5)));
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn korea_has_no_clock_changes() {
        let s = daily(&["02:30"]);
        for date in ["2026-03-08", "2026-03-29", "2026-11-01", "2026-10-25"] {
            let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
            assert_eq!(occurrences_on(&s, &Seoul, d).iter().map(show).collect::<Vec<_>>(), [format!("{date} 02:30 +09:00")]);
        }
    }

    #[test]
    fn on_time_runs_and_missed_runs() {
        let s = daily(&["07:00", "12:00"]);
        // Checked every 30 seconds: 07:00 found at 07:00:20 runs.
        let p = plan(&s, &at(&Seoul, "2026-12-07 06:59"), &(at(&Seoul, "2026-12-07 07:00") + chrono::Duration::seconds(20)));
        assert_eq!(p.run.as_ref().map(show).as_deref(), Some("2026-12-07 07:00 +09:00"));
        assert!(p.missed.is_empty() && !p.caught_up);
        // Nothing due.
        let p = plan(&s, &at(&Seoul, "2026-12-07 07:01"), &at(&Seoul, "2026-12-07 08:00"));
        assert_eq!(p, Plan { run: None, caught_up: false, missed: Vec::new() });
        // The app started at 13:00 after being closed since yesterday evening: missed, not run.
        let p = plan(&s, &at(&Seoul, "2026-12-06 20:00"), &at(&Seoul, "2026-12-07 13:00"));
        assert_eq!(p.run, None);
        assert_eq!(p.missed.iter().map(show).collect::<Vec<_>>(), ["2026-12-07 07:00 +09:00", "2026-12-07 12:00 +09:00"]);
        // Asleep for three minutes over 12:00: missed too.
        let p = plan(&s, &at(&Seoul, "2026-12-07 11:59"), &at(&Seoul, "2026-12-07 12:03"));
        assert_eq!((p.run, p.missed.len()), (None, 1));
    }

    #[test]
    fn catch_up_runs_the_latest_missed_time_of_today_once() {
        let s = Schedule { catch_up: true, ..daily(&["07:00", "12:00"]) };
        let p = plan(&s, &at(&Seoul, "2026-12-05 20:00"), &at(&Seoul, "2026-12-07 13:00"));
        assert_eq!(p.run.as_ref().map(show).as_deref(), Some("2026-12-07 12:00 +09:00"));
        assert!(p.caught_up);
        assert_eq!(p.missed.len(), 3, "two of yesterday and 07:00 of today are only written down");
        // Nothing of today was missed: yesterday's are not caught up.
        let p = plan(&s, &at(&Seoul, "2026-12-06 20:00"), &at(&Seoul, "2026-12-07 06:00"));
        assert_eq!((p.run, p.missed.len()), (None, 0));
        let p = plan(&s, &at(&Seoul, "2026-12-06 11:00"), &at(&Seoul, "2026-12-07 06:00"));
        assert_eq!((p.run, p.missed.len()), (None, 1));
    }

    #[test]
    fn a_long_absence_counts_a_month_at_most() {
        let s = daily(&["07:00"]);
        let p = plan(&s, &at(&Seoul, "2025-12-07 08:00"), &at(&Seoul, "2026-12-07 06:00"));
        assert_eq!(p.missed.len(), LOOKBACK_DAYS as usize);
    }

    fn spec(id: &str, times: &[&str]) -> ReportSpec {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": format!("{id} 보고서"),
            "outputs": [{"kind": "workbook", "path": "out.xlsx"}],
            "schedule": {"repeat": {"kind": "daily"}, "times": times}
        }))
        .unwrap()
    }

    fn temp_dir() -> PathBuf {
        cellx_core::project::new_work_dir().unwrap()
    }

    #[test]
    fn store_is_kept_in_the_data_folder() {
        let dir = temp_dir();
        let project = dir.join("매출.cellx");
        let mut store = ScheduleStore::load(&dir);
        assert!(store.entries.is_empty());
        store.enable(&project, &spec("daily", &["07:00"]), 1_000).unwrap();
        store.save(&dir).unwrap();
        let back = ScheduleStore::load(&dir);
        assert_eq!(back, store);
        assert!(back.find(&project, "daily").is_some());
        assert!(back.find(&dir.join("other.cellx"), "daily").is_none(), "only the project it was turned on for");
        // Turned on again: one entry.
        store.enable(&project, &spec("daily", &["08:00"]), 2_000).unwrap();
        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].schedule.times, ["08:00"]);
        assert!(store.disable(&project, "daily"));
        assert!(!store.disable(&project, "daily"));
        // A broken file is set aside, not overwritten unseen.
        fs::write(store_path(&dir), "{broken").unwrap();
        assert!(ScheduleStore::load(&dir).entries.is_empty());
        assert!(dir.join("schedules.json.bad").exists());
        // No schedule, or no time: cannot be turned on.
        let mut none = spec("x", &["07:00"]);
        none.schedule = None;
        assert!(store.enable(&project, &none, 0).is_err());
        assert!(store.enable(&project, &spec("x", &[]), 0).is_err());
    }

    #[test]
    fn a_definition_changed_elsewhere_needs_a_new_confirmation() {
        let dir = temp_dir();
        let project = dir.join("p.cellx");
        let mut store = ScheduleStore::default();
        let original = spec("daily", &["07:00"]);
        store.enable(&project, &original, 0).unwrap();
        let entry = store.entries[0].clone();
        assert_eq!(entry.check(std::slice::from_ref(&original)).map(|s| s.id.as_str()), Ok("daily"));
        // Someone changed the output on another computer.
        let mut changed = original.clone();
        changed.outputs.push(serde_json::from_value(serde_json::json!({"kind": "workbook", "path": "\\\\server\\share\\x.xlsx"})).unwrap());
        assert_eq!(entry.check(std::slice::from_ref(&changed)), Err(Paused::Changed));
        assert_eq!(entry.check(&[]), Err(Paused::Removed));
        let mut unscheduled = original.clone();
        unscheduled.schedule = None;
        assert_eq!(entry.check(&[unscheduled]), Err(Paused::Removed));
    }

    #[test]
    fn edits_in_this_app_carry_the_schedule_along() {
        let dir = temp_dir();
        let project = dir.join("p.cellx");
        let mut store = ScheduleStore::default();
        let a = spec("a", &["07:00"]);
        let b = spec("b", &["08:00"]);
        store.enable(&project, &a, 0).unwrap();
        store.enable(&project, &b, 0).unwrap();
        store.enable(&dir.join("other.cellx"), &a, 0).unwrap();
        let mut a2 = a.clone();
        a2.schedule.as_mut().unwrap().times = vec!["09:00".into()];
        // b deleted, a edited.
        assert!(store.follow_edit(&project, &[a.clone(), b.clone()], std::slice::from_ref(&a2)));
        let e = store.find(&project, "a").unwrap();
        assert_eq!(e.spec_hash, a2.spec_hash());
        assert_eq!(e.schedule.times, ["09:00"]);
        assert!(store.find(&project, "b").is_none());
        assert_eq!(store.find(&dir.join("other.cellx"), "a").unwrap().spec_hash, a.spec_hash(), "another project is untouched");
        // Already changed elsewhere: an edit here does not confirm it.
        let mut elsewhere = a2.clone();
        elsewhere.name = "다른 곳에서 바꿈".into();
        let mut edited = elsewhere.clone();
        edited.quality = cellx_core::report::QualityPolicy::Fail;
        assert!(!store.follow_edit(&project, &[elsewhere], &[edited.clone()]));
        assert_eq!(store.find(&project, "a").unwrap().check(&[edited]), Err(Paused::Changed));
    }

    #[test]
    fn two_credential_failures_in_a_row_pause_the_schedule() {
        let mut store = ScheduleStore::default();
        store.enable(Path::new("p.cellx"), &spec("daily", &["07:00"]), 0).unwrap();
        let e = &mut store.entries[0];
        assert!(!e.after_run(exit::CREDENTIAL, Some("401")));
        assert!(!e.after_run(exit::OK, None), "a success in between starts over");
        assert_eq!(e.auth_failures, 0);
        assert!(!e.after_run(exit::CREDENTIAL, Some("401")));
        assert!(!e.after_run(exit::BUSY, None), "a run that did not start does not count");
        assert!(e.after_run(exit::CREDENTIAL, Some("서버가 자격 증명을 거부했습니다 (HTTP 401)")));
        assert_eq!(e.paused, Some(Paused::Credentials { message: "서버가 자격 증명을 거부했습니다 (HTTP 401)".into() }));
        assert!(!e.after_run(exit::CREDENTIAL, None), "already paused");
        // A paused schedule is not looked at; turning it on again starts over.
        let now = at(&Seoul, "2026-12-07 07:00");
        assert!(store.collect(&now, |_| false).runs.is_empty());
        store.enable(Path::new("p.cellx"), &spec("daily", &["07:00"]), now.timestamp_millis() - 1000).unwrap();
        assert_eq!(store.entries[0].auth_failures, 0);
        assert_eq!(store.collect(&now, |_| false).runs.len(), 1);
    }

    #[test]
    fn collect_runs_due_reports_and_writes_down_missed_ones() {
        let dir = temp_dir();
        let project = dir.join("p.cellx");
        let mut store = ScheduleStore::default();
        let enabled = at(&Seoul, "2026-12-06 06:00");
        store.enable(&project, &spec("daily", &["07:00"]), enabled.timestamp_millis()).unwrap();
        store.enable(&project, &spec("noon", &["12:00"]), enabled.timestamp_millis()).unwrap();

        // The app was closed all of yesterday and starts at 07:00:10 today.
        let now = at(&Seoul, "2026-12-07 07:00") + chrono::Duration::seconds(10);
        let tick = store.collect(&now, |_| false);
        assert!(tick.changed);
        assert_eq!(tick.runs, [DueRun { project: PathBuf::from(full_path(&project)), report_id: "daily".into(), at_ms: at(&Seoul, "2026-12-07 07:00").timestamp_millis(), caught_up: false }]);
        let statuses: Vec<_> = tick.records.iter().map(|r| (r.report_id.as_str(), r.status, r.started_at.as_str())).collect();
        assert_eq!(statuses, [("daily", RunStatus::Missed, "2026-12-06T07:00:00+09:00"), ("noon", RunStatus::Missed, "2026-12-06T12:00:00+09:00")]);
        assert!(tick.records[0].error.as_deref().unwrap().contains("2026-12-06 07:00"));
        assert_eq!(tick.records[0].trigger, "app-schedule");

        // Thirty seconds later: nothing new.
        let tick = store.collect(&(now.clone() + chrono::Duration::seconds(30)), |_| false);
        assert!(tick.runs.is_empty() && tick.records.is_empty() && !tick.changed);

        // At noon the previous noon run is still going: skipped, written down.
        let noon = at(&Seoul, "2026-12-07 12:00");
        let tick = store.collect(&noon, |e| e.report_id == "noon");
        assert!(tick.runs.is_empty());
        assert_eq!(tick.records.len(), 1);
        assert_eq!((tick.records[0].status, tick.records[0].exit_code), (RunStatus::Skipped, exit::BUSY));

        // The clock was set back a day: nothing runs, checking starts again from then.
        let back = at(&Seoul, "2026-12-06 12:00");
        let tick = store.collect(&back, |_| false);
        assert!(tick.runs.is_empty() && tick.records.is_empty() && tick.changed);
        assert!(store.entries.iter().all(|e| e.last_checked_ms == back.timestamp_millis()));
    }

    #[test]
    fn collect_works_in_the_computers_zone() {
        // Smoke test with the real local zone and a fixed one.
        let mut store = ScheduleStore::default();
        let now = Local::now();
        let t = now.format("%H:%M").to_string();
        store.enable(Path::new("p.cellx"), &spec("now", &[t.as_str()]), (now - chrono::Duration::minutes(2)).timestamp_millis()).unwrap();
        let tick = store.collect(&now, |_| false);
        assert_eq!(tick.runs.len() + tick.records.len(), 1);
        let fixed = FixedOffset::east_opt(-3 * 3600).unwrap();
        let _ = store.collect(&now.with_timezone(&fixed), |_| false);
    }

    #[test]
    fn records_for_changed_definitions_and_children() {
        let mut store = ScheduleStore::default();
        store.enable(Path::new("p.cellx"), &spec("daily", &["07:00"]), 0).unwrap();
        let e = &store.entries[0];
        let r = paused_record(e, &at(&Seoul, "2026-12-07 07:00"), &Paused::Changed);
        assert_eq!((r.status, r.exit_code), (RunStatus::Skipped, exit::INVALID));
        assert!(r.error.unwrap().contains("다시 켜세요"));

        let failed = child_failed_record(e, Some(101), "thread 'main' panicked");
        assert_eq!((failed.status, failed.exit_code), (RunStatus::Failed, 101));
        assert!(worth_notice(&failed));
        assert!(failed.error.unwrap().contains("panicked"));

        let mut ok = RunRecord::new(Path::new("p.cellx"), "app-schedule", false);
        ok.report_id = "daily".into();
        let printed = format!("noise before\n{}\n", serde_json::to_string_pretty(&ok).unwrap());
        assert_eq!(parse_child_output(&printed).map(|r| r.run_id), Some(ok.run_id.clone()));
        assert_eq!(parse_child_output("no json"), None);
        assert!(!worth_notice(&ok));

        let cmd = child_command(Path::new("/opt/CellX"), Path::new("/p/매출.cellx"), "daily");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(args, ["run", "/p/매출.cellx", "--report", "daily", "--trigger", "app-schedule", "--json"]);
    }

    #[test]
    fn one_app_runs_the_schedules() {
        let dir = temp_dir();
        let first = claim(&dir).unwrap();
        assert!(first.is_some());
        assert!(claim(&dir).unwrap().is_none(), "a second CellX waits");
        drop(first);
        assert!(claim(&dir).unwrap().is_some());
    }
}
