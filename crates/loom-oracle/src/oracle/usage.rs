use loom_oracle_proto::{MAX_USAGE_RECORDS, OracleError, USAGE_HOUR_SECS, UsageDays, UsageRecord};

use super::{Oracle, bad_request};
use crate::store::now_unix;

const MAX_NAME: usize = 256;
const MAX_AHEAD_SECS: u64 = 24 * 3600;
const MAX_OFFSET_SECS: i32 = 24 * 3600;

fn validate(record: &UsageRecord, now: u64) -> Result<(), OracleError> {
    for name in [&record.run, &record.provider, &record.model] {
        if name.is_empty() || name.len() > MAX_NAME {
            return Err(bad_request(format!(
                "the names in a usage record have 1 to {MAX_NAME} bytes"
            )));
        }
    }
    if !record.hour.is_multiple_of(USAGE_HOUR_SECS) || record.hour > now + MAX_AHEAD_SECS {
        return Err(bad_request("a usage record has a wrong hour"));
    }
    Ok(())
}

impl Oracle {
    pub fn report_usage(&self, peer: u64, records: &[UsageRecord]) -> Result<(), OracleError> {
        let row = self.codespace_of_peer(peer)?;
        if records.len() > MAX_USAGE_RECORDS {
            return Err(bad_request(format!(
                "a usage report has up to {MAX_USAGE_RECORDS} records"
            )));
        }
        let now = now_unix();
        for record in records {
            validate(record, now)?;
        }
        Ok(self.store.put_usage(&row.id, records)?)
    }

    pub fn usage(&self, since: u64, offset_secs: i32) -> Result<UsageDays, OracleError> {
        let offset = offset_secs.clamp(-MAX_OFFSET_SECS, MAX_OFFSET_SECS);
        Ok(UsageDays {
            days: self.store.usage_days(since, i64::from(offset))?,
        })
    }
}
