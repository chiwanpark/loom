use std::sync::Arc;

use loom_client::proto::{JobInfo, SessionId};
use loom_view_model::jobs;

use crate::agent::{AgentConnection, with_client};
use crate::error::Result;

const OUTPUT_BYTES: u32 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct JobSummary {
    pub id: u64,
    pub session: String,
    pub command: String,
    pub title: String,
    pub state: String,
    pub detail: String,
    pub running: bool,
    pub succeeded: bool,
    pub log: String,
}

impl JobSummary {
    fn of(job: &JobInfo, now: u64) -> Self {
        Self {
            id: job.id,
            session: job.session.0.clone(),
            command: job.command.clone(),
            title: jobs::title(job),
            state: jobs::state_label(job),
            detail: jobs::detail(job, now),
            running: job.is_running(),
            succeeded: jobs::succeeded(job),
            log: job.log.display().to_string(),
        }
    }
}

pub(crate) fn summaries(list: &[JobInfo], now: u64) -> Vec<JobSummary> {
    jobs::sorted(list)
        .iter()
        .map(|job| JobSummary::of(job, now))
        .collect()
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum JobsStop {
    ArchiveSession,
    ClearSession,
    StopCodespace,
    CloseCodespace,
}

impl From<JobsStop> for jobs::JobsStop {
    fn from(stop: JobsStop) -> Self {
        match stop {
            JobsStop::ArchiveSession => Self::ArchiveSession,
            JobsStop::ClearSession => Self::ClearSession,
            JobsStop::StopCodespace => Self::StopCodespace,
            JobsStop::CloseCodespace => Self::CloseCodespace,
        }
    }
}

#[uniffi::export]
pub fn jobs_warning(running: u32, stop: JobsStop) -> Option<String> {
    jobs::stop_warning(running as usize, stop.into())
}

#[uniffi::export]
impl AgentConnection {
    pub fn jobs(&self) -> Vec<JobSummary> {
        summaries(&self.shared.jobs(), now())
    }

    pub fn running_jobs(&self, session: Option<String>) -> u32 {
        let session = session.map(SessionId);
        jobs::running_count(&self.shared.jobs(), session.as_ref()) as u32
    }

    pub async fn list_jobs(self: Arc<Self>) -> Result<Vec<JobSummary>> {
        let list = with_client(&self.shared, move |client| async move {
            Ok(client.jobs().await?)
        })
        .await?;
        Ok(summaries(&list, now()))
    }

    pub async fn stop_job(self: Arc<Self>, id: u64) -> Result<()> {
        with_client(&self.shared, move |client| async move {
            Ok(client.stop_job(id).await?)
        })
        .await
    }

    pub async fn read_job_output(self: Arc<Self>, id: u64) -> Result<String> {
        with_client(&self.shared, move |client| async move {
            let output = client.read_job_output(id, None, OUTPUT_BYTES).await?;
            Ok(jobs::plain_output(&output.data, output.offset == 0))
        })
        .await
    }
}
