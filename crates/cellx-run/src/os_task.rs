//! Text for registering a report with the operating system's task scheduler.
//!
//! The app never registers anything itself (it would need administrator rights,
//! the Windows password for "run whether logged on or not", and a signed,
//! stable executable path). It only builds the commands and files for this
//! computer's paths and the report's schedule; the person copies or saves them.
//! Everything here is pure text generation, so it is testable on any OS.

use std::path::{Path, PathBuf};
use std::process::Command;

use cellx_core::report::{Repeat, Schedule, Weekday};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    /// The operating system this build runs on.
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }
}

/// What to register.
#[derive(Clone, Debug)]
pub struct TaskSpec {
    /// Report id (used in file and unit names).
    pub id: String,
    /// Shown in the task scheduler (the report's name).
    pub title: String,
    /// Absolute path of the executable that accepts `run` (the app, or `cellx`).
    pub exe: String,
    /// Absolute path of the `.cellx` project.
    pub project: String,
    pub schedule: Schedule,
}

/// A file the person can save.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskFile {
    /// Suggested file name.
    pub name: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskPlan {
    pub os: Os,
    pub files: Vec<TaskFile>,
    /// Commands to run, in order (after saving the files).
    pub commands: Vec<String>,
    /// Cautions about credentials and missed runs, for this OS.
    pub notes: Vec<String>,
    /// The same run with `--dry-run` appended, for 'check registration'.
    pub check_command: String,
}

fn parse_times(schedule: &Schedule) -> Result<Vec<(u32, u32)>, String> {
    if schedule.times.is_empty() {
        return Err("실행 시각이 없습니다".into());
    }
    let mut out = Vec::new();
    for t in &schedule.times {
        let (h, m) = t.split_once(':').ok_or_else(|| format!("시각 형식이 잘못되었습니다: {t}"))?;
        let h: u32 = h.trim().parse().map_err(|_| format!("시각 형식이 잘못되었습니다: {t}"))?;
        let m: u32 = m.trim().parse().map_err(|_| format!("시각 형식이 잘못되었습니다: {t}"))?;
        if h > 23 || m > 59 {
            return Err(format!("시각 범위가 잘못되었습니다: {t}"));
        }
        if !out.contains(&(h, m)) {
            out.push((h, m));
        }
    }
    out.sort();
    Ok(out)
}

fn days(schedule: &Schedule) -> Option<Vec<Weekday>> {
    match &schedule.repeat {
        Repeat::Daily => None,
        Repeat::Weekly { days } => {
            let mut v: Vec<Weekday> = Vec::new();
            for d in [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat, Weekday::Sun] {
                if days.contains(&d) {
                    v.push(d);
                }
            }
            Some(v)
        }
    }
}

fn check_paths(spec: &TaskSpec) -> Result<(), String> {
    for (label, value) in [("실행 파일", &spec.exe), ("프로젝트", &spec.project), ("보고서 id", &spec.id)] {
        if value.trim().is_empty() {
            return Err(format!("{label} 경로가 비었습니다"));
        }
        if value.contains(['\n', '\r', '\0']) {
            return Err(format!("{label}에 줄 바꿈이 있어 등록 문구를 만들 수 없습니다"));
        }
    }
    if spec.exe.contains('"') || spec.project.contains('"') {
        return Err("경로에 큰따옴표(\")가 있어 등록 문구를 만들 수 없습니다".into());
    }
    if let Some(days) = days(&spec.schedule) {
        if days.is_empty() {
            return Err("실행 요일이 없습니다".into());
        }
    }
    Ok(())
}

/// The arguments after the executable.
fn run_args(spec: &TaskSpec, dry_run: bool) -> Vec<String> {
    let mut a = vec!["run".to_string(), spec.project.clone(), "--report".into(), spec.id.clone(), "--trigger".into(), "os-schedule".into()];
    if dry_run {
        a.push("--dry-run".into());
    }
    a
}

/// A file-name-safe version of the report id.
fn slug(text: &str) -> String {
    let s: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "report".into()
    } else {
        s
    }
}

/// A task title without characters the Windows task scheduler treats as path or markup.
fn clean_title(title: &str) -> String {
    let t: String = title.chars().map(|c| if "\\/:*?\"<>|\n\r\t".contains(c) { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        "보고서".into()
    } else {
        t
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

// ---- Windows ----

/// One argument as the Windows command line parser reads it.
fn win_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t']) {
        return arg.to_string();
    }
    format!("\"{arg}\"")
}

fn win_command(exe: &str, args: &[String]) -> String {
    let mut parts = vec![win_quote(exe)];
    parts.extend(args.iter().map(|a| win_quote(a)));
    parts.join(" ")
}

fn win_day(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "MON",
        Weekday::Tue => "TUE",
        Weekday::Wed => "WED",
        Weekday::Thu => "THU",
        Weekday::Fri => "FRI",
        Weekday::Sat => "SAT",
        Weekday::Sun => "SUN",
    }
}

fn xml_day(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn windows(spec: &TaskSpec, times: &[(u32, u32)]) -> TaskPlan {
    let title = clean_title(&spec.title);
    let task = format!("CellX\\{title}");
    let args = run_args(spec, false);
    let command = win_command(&spec.exe, &args);
    let check_command = win_command(&spec.exe, &run_args(spec, true));
    let day_list = days(&spec.schedule);

    // Task Scheduler XML: every time is a trigger; StartWhenAvailable runs a missed task when possible.
    let mut triggers = String::new();
    for (h, m) in times {
        let start = format!("2026-01-01T{h:02}:{m:02}:00");
        match &day_list {
            None => triggers.push_str(&format!(
                "    <CalendarTrigger>\n      <StartBoundary>{start}</StartBoundary>\n      <ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay>\n    </CalendarTrigger>\n"
            )),
            Some(ds) => {
                let names: String = ds.iter().map(|d| format!("<{}/>", xml_day(*d))).collect();
                triggers.push_str(&format!(
                    "    <CalendarTrigger>\n      <StartBoundary>{start}</StartBoundary>\n      <ScheduleByWeek><WeeksInterval>1</WeeksInterval><DaysOfWeek>{names}</DaysOfWeek></ScheduleByWeek>\n    </CalendarTrigger>\n"
                ));
            }
        }
    }
    let arguments = args.iter().map(|a| win_quote(a)).collect::<Vec<_>>().join(" ");
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n  <RegistrationInfo><Description>{desc}</Description></RegistrationInfo>\n  <Triggers>\n{triggers}  </Triggers>\n  <Settings>\n    <StartWhenAvailable>{catch_up}</StartWhenAvailable>\n    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n    <ExecutionTimeLimit>PT2H</ExecutionTimeLimit>\n  </Settings>\n  <Actions Context=\"Author\">\n    <Exec><Command>{exe}</Command><Arguments>{arguments}</Arguments></Exec>\n  </Actions>\n</Task>\n",
        desc = xml_escape(&format!("CellX 자동 보고서: {}", spec.title)),
        catch_up = spec.schedule.catch_up,
        exe = xml_escape(&spec.exe),
        arguments = xml_escape(&arguments),
    );
    let file_name = format!("CellX-{}.xml", slug(&spec.id));

    let mut commands = Vec::new();
    // schtasks can express one time only; several times need the XML.
    if times.len() == 1 && !spec.schedule.catch_up {
        let (h, m) = times[0];
        let when = match &day_list {
            None => "/SC DAILY".to_string(),
            Some(ds) => format!("/SC WEEKLY /D {}", ds.iter().map(|d| win_day(*d)).collect::<Vec<_>>().join(",")),
        };
        let tr = command.replace('"', "\\\"");
        commands.push(format!("schtasks /Create /TN \"{task}\" {when} /ST {h:02}:{m:02} /TR \"{tr}\""));
    } else {
        commands.push(format!("schtasks /Create /TN \"{task}\" /XML \"{file_name}\""));
    }
    TaskPlan {
        os: Os::Windows,
        files: vec![TaskFile { name: file_name, content: xml }],
        commands,
        notes: vec![
            "'로그온한 때만 실행'으로 등록하면 자격 증명 관리자의 비밀번호를 읽을 수 있습니다. '로그온 여부와 관계없이 실행'(암호 저장)은 자격 증명 관리자를 못 읽을 수 있으므로 환경 변수(`CELLX_SECRET_<키>`) 방식을 쓰세요(직접 확인하지 못했습니다).".into(),
            "XML의 놓친 실행 설정(StartWhenAvailable)은 '놓친 작업 실행'을 켠 때만 켜집니다. 여러 시각은 XML로만 등록됩니다.".into(),
            "마지막 실행 결과는 작업 스케줄러의 '마지막 실행 결과'에 종료 코드로 보입니다(0 성공).".into(),
            "XML 파일은 '파일 저장'으로 만드세요(작업 스케줄러가 읽는 UTF-16으로 저장합니다).".into(),
        ],
        check_command,
    }
}

// ---- macOS ----

/// launchd weekday: 1 = Monday ... 7 = Sunday (0 and 7 both mean Sunday).
fn launchd_day(d: Weekday) -> u32 {
    match d {
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
        Weekday::Sun => 7,
    }
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-=:@,+".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn macos(spec: &TaskSpec, times: &[(u32, u32)]) -> TaskPlan {
    let label = format!("com.card1001.cellx.report.{}", slug(&spec.id));
    let mut program = String::new();
    program.push_str(&format!("    <string>{}</string>\n", xml_escape(&spec.exe)));
    for a in run_args(spec, false) {
        program.push_str(&format!("    <string>{}</string>\n", xml_escape(&a)));
    }
    let mut intervals = String::new();
    let day_list = days(&spec.schedule);
    for (h, m) in times {
        match &day_list {
            None => intervals.push_str(&format!("    <dict><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>{m}</integer></dict>\n")),
            Some(ds) => {
                for d in ds {
                    intervals.push_str(&format!(
                        "    <dict><key>Weekday</key><integer>{}</integer><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>{m}</integer></dict>\n",
                        launchd_day(*d)
                    ));
                }
            }
        }
    }
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>{label}</string>\n  <key>ProgramArguments</key>\n  <array>\n{program}  </array>\n  <key>StartCalendarInterval</key>\n  <array>\n{intervals}  </array>\n  <key>StandardErrorPath</key>\n  <string>/tmp/{label}.log</string>\n</dict>\n</plist>\n"
    );
    let file_name = format!("{label}.plist");
    let check_command = std::iter::once(shell_quote(&spec.exe)).chain(run_args(spec, true).iter().map(|a| shell_quote(a))).collect::<Vec<_>>().join(" ");
    TaskPlan {
        os: Os::Macos,
        commands: vec![
            format!("cp {file_name} ~/Library/LaunchAgents/{file_name}"),
            format!("launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/{file_name}"),
            format!("# uninstall: launchctl bootout gui/$(id -u)/{label}"),
        ],
        files: vec![TaskFile { name: file_name, content: plist }],
        notes: vec![
            "앱 실행 파일 자체(`CellX.app/Contents/MacOS/CellX`)를 부르세요: 키체인 접근이 앱에 묶여 있습니다. 서명하지 않은 빌드는 키체인 허용 창이 뜰 수 있습니다(직접 확인하지 못했습니다).".into(),
            "잠자기 중 놓친 실행은 깨어날 때 한 번 실행됩니다(launchd 동작). 로그인한 사용자 세션에서만 돕니다.".into(),
        ],
        check_command,
    }
}

// ---- Linux ----

/// One word of a systemd `ExecStart=` line.
fn systemd_quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!("\"{escaped}\"")
}

fn systemd_day(d: Weekday) -> &'static str {
    match d {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}

fn cron_day(d: Weekday) -> u32 {
    match d {
        Weekday::Sun => 0,
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 3,
        Weekday::Thu => 4,
        Weekday::Fri => 5,
        Weekday::Sat => 6,
    }
}

fn linux(spec: &TaskSpec, times: &[(u32, u32)]) -> TaskPlan {
    let name = format!("cellx-report-{}", slug(&spec.id));
    let exec = std::iter::once(systemd_quote(&spec.exe)).chain(run_args(spec, false).iter().map(|a| systemd_quote(a))).collect::<Vec<_>>().join(" ");
    let service = format!(
        "[Unit]\nDescription=CellX 자동 보고서 {}\n\n[Service]\nType=oneshot\nExecStart={exec}\n",
        spec.title.replace(['\n', '\r'], " ")
    );
    let day_part = match days(&spec.schedule) {
        None => String::new(),
        Some(ds) => format!("{} ", ds.iter().map(|d| systemd_day(*d)).collect::<Vec<_>>().join(",")),
    };
    let calendar: String = times.iter().map(|(h, m)| format!("OnCalendar={day_part}*-*-* {h:02}:{m:02}:00\n")).collect();
    let timer = format!(
        "[Unit]\nDescription=CellX 자동 보고서 {} 예약\n\n[Timer]\n{calendar}Persistent={}\n\n[Install]\nWantedBy=timers.target\n",
        spec.title.replace(['\n', '\r'], " "),
        spec.schedule.catch_up
    );
    let dow = match days(&spec.schedule) {
        None => "*".to_string(),
        Some(ds) => ds.iter().map(|d| cron_day(*d).to_string()).collect::<Vec<_>>().join(","),
    };
    let cron_cmd = std::iter::once(shell_quote(&spec.exe)).chain(run_args(spec, false).iter().map(|a| shell_quote(a))).collect::<Vec<_>>().join(" ").replace('%', "\\%");
    let crontab: String = times.iter().map(|(h, m)| format!("{m} {h} * * {dow} {cron_cmd}\n")).collect();
    let check_command = std::iter::once(shell_quote(&spec.exe)).chain(run_args(spec, true).iter().map(|a| shell_quote(a))).collect::<Vec<_>>().join(" ");
    TaskPlan {
        os: Os::Linux,
        files: vec![
            TaskFile { name: format!("{name}.service"), content: service },
            TaskFile { name: format!("{name}.timer"), content: timer },
            TaskFile { name: format!("{name}.crontab"), content: crontab },
        ],
        commands: vec![
            format!("mkdir -p ~/.config/systemd/user && cp {name}.service {name}.timer ~/.config/systemd/user/"),
            "systemctl --user daemon-reload".into(),
            format!("systemctl --user enable --now {name}.timer"),
            format!("# cron: (crontab -l 2>/dev/null; cat {name}.crontab) | crontab -"),
            format!("# status: systemctl --user status {name}.timer"),
            format!("# log: journalctl --user -u {name}.service"),
        ],
        notes: vec![
            "저장된 비밀번호(Secret Service 키링)는 로그인 세션에서만 잠금 해제되어 cron에서는 보통 읽을 수 없습니다. systemd 사용자 타이머를 쓰거나 환경 변수(`CELLX_SECRET_<키>`)를 쓰세요. 환경 변수 파일은 권한 600으로 두세요.".into(),
            "로그아웃 후에도 돌리려면 `loginctl enable-linger $USER`가 필요합니다. systemd 타이머는 '놓친 작업 실행'을 켠 때만 놓친 실행을 따라잡고(Persistent), cron은 놓친 실행을 따라잡지 않습니다.".into(),
        ],
        check_command,
    }
}

/// Builds the registration text for `os`.
pub fn plan(os: Os, spec: &TaskSpec) -> Result<TaskPlan, String> {
    check_paths(spec)?;
    let times = parse_times(&spec.schedule)?;
    Ok(match os {
        Os::Windows => windows(spec, &times),
        Os::Macos => macos(spec, &times),
        Os::Linux => linux(spec, &times),
    })
}

/// The executable the scheduler should call. An AppImage runs from a mount
/// that disappears with the app, so its own file is named instead.
pub fn scheduler_exe(current: PathBuf, appimage: Option<std::ffi::OsString>) -> PathBuf {
    match appimage {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => current,
    }
}

/// The bytes to save for one file. The Windows task scheduler rejects task
/// XML declared as UTF-8, so that file is written as UTF-16 with a BOM
/// (the form it exports; not tried on Windows here).
pub fn file_bytes(os: Os, file: &TaskFile) -> Vec<u8> {
    if os != Os::Windows || !file.name.ends_with(".xml") {
        return file.content.as_bytes().to_vec();
    }
    let text = file.content.replacen("encoding=\"UTF-8\"", "encoding=\"UTF-16\"", 1);
    let mut out = vec![0xFF, 0xFE];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

/// Writes the plan's files into `dir` (replacing files of the same name) and
/// returns their paths.
pub fn write_files(plan: &TaskPlan, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    plan.files
        .iter()
        .map(|f| {
            let path = dir.join(&f.name);
            std::fs::write(&path, file_bytes(plan.os, f))?;
            Ok(path)
        })
        .collect()
}

/// 'Check registration': the registered command with `--dry-run`, printing
/// its run record as JSON.
pub fn check_process(spec: &TaskSpec) -> Command {
    let mut c = Command::new(&spec.exe);
    c.args(run_args(spec, true)).arg("--json");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(repeat: Repeat, times: &[&str], catch_up: bool) -> TaskSpec {
        TaskSpec {
            id: "daily".into(),
            title: "매출 보고서".into(),
            exe: "C:\\Program Files\\CellX\\CellX.exe".into(),
            project: "D:\\보고서\\매출 2026.cellx".into(),
            schedule: Schedule { repeat, times: times.iter().map(|t| t.to_string()).collect(), catch_up },
        }
    }

    fn weekdays() -> Repeat {
        Repeat::Weekly { days: vec![Weekday::Fri, Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu] }
    }

    #[test]
    fn windows_single_time_uses_schtasks() {
        let p = plan(Os::Windows, &spec(weekdays(), &["07:00"], false)).unwrap();
        assert_eq!(
            p.commands[0],
            "schtasks /Create /TN \"CellX\\매출 보고서\" /SC WEEKLY /D MON,TUE,WED,THU,FRI /ST 07:00 /TR \"\\\"C:\\Program Files\\CellX\\CellX.exe\\\" run \\\"D:\\보고서\\매출 2026.cellx\\\" --report daily --trigger os-schedule\""
        );
        assert!(p.check_command.ends_with("--dry-run"));
    }

    #[test]
    fn windows_catch_up_or_many_times_use_xml() {
        let p = plan(Os::Windows, &spec(Repeat::Daily, &["07:00", "13:30"], true)).unwrap();
        assert_eq!(p.commands[0], "schtasks /Create /TN \"CellX\\매출 보고서\" /XML \"CellX-daily.xml\"");
        let xml = &p.files[0].content;
        assert_eq!(xml.matches("<CalendarTrigger>").count(), 2);
        assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));
        assert!(xml.contains("T13:30:00"));
        assert!(xml.contains("<Arguments>run &quot;D:\\보고서\\매출 2026.cellx&quot; --report daily"));
        let one = plan(Os::Windows, &spec(Repeat::Daily, &["07:00"], true)).unwrap();
        assert!(one.commands[0].contains("/XML"));
    }

    #[test]
    fn macos_plist_has_one_interval_per_day_and_time() {
        let p = plan(Os::Macos, &spec(Repeat::Weekly { days: vec![Weekday::Sun, Weekday::Mon] }, &["07:05", "18:00"], false)).unwrap();
        let plist = &p.files[0].content;
        assert_eq!(p.files[0].name, "com.card1001.cellx.report.daily.plist");
        assert_eq!(plist.matches("<key>Weekday</key>").count(), 4);
        assert!(plist.contains("<key>Weekday</key><integer>7</integer><key>Hour</key><integer>7</integer><key>Minute</key><integer>5</integer>"));
        assert!(plist.contains("<string>--trigger</string>"));
        assert!(p.commands[1].starts_with("launchctl bootstrap gui/$(id -u)"));
        let daily = plan(Os::Macos, &spec(Repeat::Daily, &["07:00"], false)).unwrap();
        assert!(!daily.files[0].content.contains("Weekday"));
    }

    #[test]
    fn linux_timer_and_cron() {
        let mut s = spec(weekdays(), &["07:00", "12:00"], true);
        s.exe = "/opt/cell x/cellx".into();
        s.project = "/home/a/100%/매출.cellx".into();
        let p = plan(Os::Linux, &s).unwrap();
        let service = &p.files[0].content;
        assert!(service.contains("ExecStart=\"/opt/cell x/cellx\" \"run\" \"/home/a/100%%/매출.cellx\""));
        let timer = &p.files[1].content;
        assert!(timer.contains("OnCalendar=Mon,Tue,Wed,Thu,Fri *-*-* 07:00:00\n"));
        assert!(timer.contains("OnCalendar=Mon,Tue,Wed,Thu,Fri *-*-* 12:00:00\n"));
        assert!(timer.contains("Persistent=true"));
        let cron = &p.files[2].content;
        assert_eq!(cron.lines().count(), 2);
        assert!(cron.starts_with("0 7 * * 1,2,3,4,5 '/opt/cell x/cellx' run '/home/a/100\\%/매출.cellx' --report daily"));
        assert!(p.notes.iter().any(|n| n.contains("Secret Service")));
    }

    #[test]
    fn saved_windows_xml_is_utf16() {
        let p = plan(Os::Windows, &spec(Repeat::Daily, &["07:00"], true)).unwrap();
        let dir = std::env::temp_dir().join(format!("cellx-os-task-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths = write_files(&p, &dir).unwrap();
        let bytes = std::fs::read(&paths[0]).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(&bytes[..2], [0xFF, 0xFE]);
        let units: Vec<u16> = bytes[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let text = String::from_utf16(&units).unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>"));
        assert!(text.contains("매출 2026.cellx"));
        // Other files keep UTF-8.
        let linux = plan(Os::Linux, &spec(Repeat::Daily, &["07:00"], false)).unwrap();
        assert_eq!(file_bytes(Os::Linux, &linux.files[0]), linux.files[0].content.as_bytes());
    }

    #[test]
    fn check_process_is_a_dry_run() {
        let c = check_process(&spec(Repeat::Daily, &["07:00"], false));
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["run", "D:\\보고서\\매출 2026.cellx", "--report", "daily", "--trigger", "os-schedule", "--dry-run", "--json"]);
        assert_eq!(scheduler_exe("/tmp/.mount_x/cellx".into(), Some("/opt/CellX.AppImage".into())), PathBuf::from("/opt/CellX.AppImage"));
        assert_eq!(scheduler_exe("/opt/cellx".into(), None), PathBuf::from("/opt/cellx"));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(plan(Os::Linux, &spec(Repeat::Daily, &[], false)).is_err());
        assert!(plan(Os::Linux, &spec(Repeat::Daily, &["24:00"], false)).is_err());
        assert!(plan(Os::Linux, &spec(Repeat::Daily, &["7"], false)).is_err());
        assert!(plan(Os::Linux, &spec(Repeat::Weekly { days: vec![] }, &["07:00"], false)).is_err());
        let mut s = spec(Repeat::Daily, &["07:00"], false);
        s.project = "a\"b.cellx".into();
        assert!(plan(Os::Windows, &s).is_err());
        s.project = "a\nb.cellx".into();
        assert!(plan(Os::Linux, &s).is_err());
    }

    #[test]
    fn titles_and_ids_are_cleaned() {
        let mut s = spec(Repeat::Daily, &["07:00", "07:00"], false);
        s.title = "a\\b:c*\"d".into();
        s.id = "한글 id".into();
        let p = plan(Os::Windows, &s).unwrap();
        assert!(p.commands[0].contains("/TN \"CellX\\a b c d\""));
        assert_eq!(p.files[0].name, "CellX-id.xml");
        assert_eq!(plan(Os::Windows, &s).unwrap().files[0].content.matches("<CalendarTrigger>").count(), 1);
    }
}
