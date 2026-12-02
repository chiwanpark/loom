use loom_proto::{JobInfo, JobState, SessionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobsStop {
    ArchiveSession,
    ClearSession,
    StopCodespace,
    CloseCodespace,
}

pub fn state_label(job: &JobInfo) -> String {
    match job.state {
        JobState::Running => "running".into(),
        JobState::Exited { code } => format!("exit code {code}"),
        JobState::Signaled { signal } => format!("killed by signal {signal}"),
        JobState::Stopped => "stopped".into(),
        JobState::TimedOut => "stopped at its time limit".into(),
        JobState::Lost => "lost".into(),
    }
}

pub fn succeeded(job: &JobInfo) -> bool {
    job.state == JobState::Exited { code: 0 }
}

pub fn title(job: &JobInfo) -> String {
    let first = job.command.trim().lines().next().unwrap_or_default();
    if job.command.trim().lines().nth(1).is_some() {
        format!("{first} …")
    } else {
        first.to_owned()
    }
}

pub fn elapsed_text(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m {}s", secs / 60, secs % 60),
        3600..86_400 => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
        _ => format!("{}d {}h", secs / 86_400, secs % 86_400 / 3600),
    }
}

pub fn detail(job: &JobInfo, now: u64) -> String {
    match job.ended_at {
        Some(ended) if !job.is_running() => format!(
            "Job {} · {} · ran {} · {}",
            job.id,
            state_label(job),
            elapsed_text(ended.saturating_sub(job.started_at)),
            crate::settings::age(now, ended)
        ),
        _ if job.is_running() => format!(
            "Job {} · running for {}",
            job.id,
            elapsed_text(now.saturating_sub(job.started_at))
        ),
        _ => format!("Job {} · {}", job.id, state_label(job)),
    }
}

pub fn short_label(job: &JobInfo) -> String {
    format!("job {} · {}", job.id, state_label(job))
}

pub fn sorted(jobs: &[JobInfo]) -> Vec<JobInfo> {
    let mut jobs = jobs.to_vec();
    jobs.sort_by_key(|job| (!job.is_running(), std::cmp::Reverse(job.id)));
    jobs
}

pub fn running_count(jobs: &[JobInfo], session: Option<&SessionId>) -> usize {
    jobs.iter()
        .filter(|job| job.is_running() && session.is_none_or(|s| job.session == *s))
        .count()
}

pub fn stop_warning(count: usize, stop: JobsStop) -> Option<String> {
    if count == 0 {
        return None;
    }
    let (place, action) = match stop {
        JobsStop::ArchiveSession => ("session", "Archiving the session"),
        JobsStop::ClearSession => ("session", "Clearing the conversation"),
        JobsStop::StopCodespace => ("codespace", "Stopping the codespace"),
        JobsStop::CloseCodespace => ("codespace", "Closing the codespace"),
    };
    Some(if count == 1 {
        format!("1 background job runs in this {place}. {action} stops it.")
    } else {
        format!("{count} background jobs run in this {place}. {action} stops them.")
    })
}

pub fn plain_output(data: &[u8], from_start: bool) -> String {
    let text = String::from_utf8_lossy(data);
    let text = if from_start {
        &text[..]
    } else {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    };
    let mut out = String::with_capacity(text.len());
    for line in text.split('\n') {
        let line = strip_escapes(line.strip_suffix('\r').unwrap_or(line));
        let line = line.rsplit('\r').next().unwrap_or_default();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

fn strip_escapes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            if !c.is_control() || c == '\t' || c == '\r' {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') | Some('P') | Some('_') | Some('^') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn job(id: u64, session: &str, state: JobState) -> JobInfo {
        JobInfo {
            id,
            session: SessionId(session.into()),
            command: "cargo build\n--release".into(),
            state,
            started_at: 1000,
            ended_at: (state != JobState::Running).then_some(1130),
            log: PathBuf::from("/tmp/job.log"),
        }
    }

    #[test]
    fn jobs_have_labels() {
        let running = job(2, "a", JobState::Running);
        let failed = job(1, "a", JobState::Exited { code: 2 });
        assert_eq!(title(&running), "cargo build …");
        assert_eq!(detail(&running, 1075), "Job 2 · running for 1m 15s");
        assert_eq!(
            detail(&failed, 1200),
            "Job 1 · exit code 2 · ran 2m 10s · 1 min ago"
        );
        assert_eq!(short_label(&failed), "job 1 · exit code 2");
        assert!(!succeeded(&failed));
        assert_eq!(elapsed_text(3 * 3600 + 120), "3h 2m");
    }

    #[test]
    fn running_jobs_come_first_and_are_counted() {
        let jobs = [
            job(1, "a", JobState::Running),
            job(2, "b", JobState::Stopped),
            job(3, "b", JobState::Running),
        ];
        let ids: Vec<u64> = sorted(&jobs).iter().map(|j| j.id).collect();
        assert_eq!(ids, [3, 1, 2]);
        assert_eq!(running_count(&jobs, None), 2);
        assert_eq!(running_count(&jobs, Some(&SessionId("b".into()))), 1);
        assert_eq!(stop_warning(0, JobsStop::ArchiveSession), None);
        assert_eq!(
            stop_warning(1, JobsStop::ArchiveSession).unwrap(),
            "1 background job runs in this session. Archiving the session stops it."
        );
        assert_eq!(
            stop_warning(2, JobsStop::StopCodespace).unwrap(),
            "2 background jobs run in this codespace. Stopping the codespace stops them."
        );
    }

    #[test]
    fn output_is_plain_text() {
        assert_eq!(
            plain_output(
                b"\x1b[32mok\x1b[0m\r\n10%\r50%\r100%\n\x1b]0;title\x07done\n",
                true
            ),
            "ok\n100%\ndone"
        );
        assert_eq!(plain_output(b"lf line\nnext\n", false), "next");
    }
}
