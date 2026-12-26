use loom_oracle_proto::{UsageDay, UsageRecord, UsageTotals};
use rusqlite::params;

use super::{Store, StoreResult, to_i64, to_u64};

const DAY_SECS: i64 = 86400;
const MAX_VALUE: u64 = 1 << 40;

fn bounded(value: u64) -> i64 {
    to_i64(value.min(MAX_VALUE))
}

impl Store {
    pub fn put_usage(&self, codespace: &str, records: &[UsageRecord]) -> StoreResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO usage (hour, provider, model, codespace, run, requests, failed,
                     cancelled, input, output, cache_read, cache_write, duration_ms,
                     first_chunk_ms, cost_micros)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT (hour, provider, model, codespace, run) DO UPDATE SET
                     requests = MAX(requests, excluded.requests),
                     failed = MAX(failed, excluded.failed),
                     cancelled = MAX(cancelled, excluded.cancelled),
                     input = MAX(input, excluded.input),
                     output = MAX(output, excluded.output),
                     cache_read = MAX(cache_read, excluded.cache_read),
                     cache_write = MAX(cache_write, excluded.cache_write),
                     duration_ms = MAX(duration_ms, excluded.duration_ms),
                     first_chunk_ms = MAX(first_chunk_ms, excluded.first_chunk_ms),
                     cost_micros = COALESCE(
                         MAX(cost_micros, excluded.cost_micros), excluded.cost_micros, cost_micros)",
            )?;
            for record in records {
                let totals = &record.totals;
                insert.execute(params![
                    to_i64(record.hour),
                    record.provider,
                    record.model,
                    codespace,
                    record.run,
                    bounded(totals.requests),
                    bounded(totals.failed),
                    bounded(totals.cancelled),
                    bounded(totals.input),
                    bounded(totals.output),
                    bounded(totals.cache_read),
                    bounded(totals.cache_write),
                    bounded(totals.duration_ms),
                    bounded(totals.first_chunk_ms),
                    totals.cost_micros.map(bounded),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn usage_days(&self, since: u64, offset_secs: i64) -> StoreResult<Vec<UsageDay>> {
        let conn = self.conn();
        let rows = conn
            .prepare(
                "SELECT (hour + ?2) / ?3 * ?3 - ?2 AS day, provider, model,
                     SUM(requests), SUM(failed), SUM(cancelled), SUM(input), SUM(output),
                     SUM(cache_read), SUM(cache_write), SUM(duration_ms), SUM(first_chunk_ms),
                     SUM(cost_micros)
                 FROM usage WHERE hour >= ?1
                 GROUP BY day, provider, model ORDER BY day, provider, model",
            )?
            .query_map(params![to_i64(since), offset_secs, DAY_SECS], |row| {
                Ok(UsageDay {
                    day: to_u64(row.get(0)?),
                    provider: row.get(1)?,
                    model: row.get(2)?,
                    totals: UsageTotals {
                        requests: to_u64(row.get(3)?),
                        failed: to_u64(row.get(4)?),
                        cancelled: to_u64(row.get(5)?),
                        input: to_u64(row.get(6)?),
                        output: to_u64(row.get(7)?),
                        cache_read: to_u64(row.get(8)?),
                        cache_write: to_u64(row.get(9)?),
                        duration_ms: to_u64(row.get(10)?),
                        first_chunk_ms: to_u64(row.get(11)?),
                        cost_micros: row.get::<_, Option<i64>>(12)?.map(to_u64),
                    },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;

    fn record(run: &str, hour: u64, model: &str, requests: u64, cost: Option<u64>) -> UsageRecord {
        UsageRecord {
            run: run.into(),
            hour: hour * HOUR,
            provider: "anthropic".into(),
            model: model.into(),
            totals: UsageTotals {
                requests,
                input: requests * 10,
                cost_micros: cost,
                ..Default::default()
            },
        }
    }

    fn days(store: &Store, since: u64, offset: i64) -> Vec<(u64, String, u64, Option<u64>)> {
        store
            .usage_days(since, offset)
            .unwrap()
            .into_iter()
            .map(|d| (d.day, d.model, d.totals.requests, d.totals.cost_micros))
            .collect()
    }

    #[test]
    fn a_repeated_record_replaces_the_earlier_one() {
        let store = Store::open_in_memory().unwrap();
        store
            .put_usage("c1", &[record("r1", 240, "a", 2, None)])
            .unwrap();
        store
            .put_usage("c1", &[record("r1", 240, "a", 3, Some(7))])
            .unwrap();
        store
            .put_usage("c1", &[record("r1", 240, "a", 2, None)])
            .unwrap();
        assert_eq!(days(&store, 0, 0), [(10 * DAY, "a".into(), 3, Some(7))]);
        store
            .put_usage(
                "c1",
                &[
                    record("r2", 240, "a", 1, Some(1)),
                    record("r2", 240, "b", 1, None),
                ],
            )
            .unwrap();
        store
            .put_usage("c2", &[record("r1", 240, "a", 1, None)])
            .unwrap();
        assert_eq!(
            days(&store, 0, 0),
            [
                (10 * DAY, "a".into(), 5, Some(8)),
                (10 * DAY, "b".into(), 1, None),
            ]
        );
    }

    #[test]
    fn days_start_at_the_midnight_of_the_reader() {
        let store = Store::open_in_memory().unwrap();
        let records = [14, 15].map(|hour| record("r", 240 + hour, "a", 1, None));
        store.put_usage("c", &records).unwrap();
        assert_eq!(days(&store, 0, 0), [(10 * DAY, "a".into(), 2, None)]);
        let seoul = 9 * HOUR;
        let midnight = 11 * DAY - seoul;
        assert_eq!(
            days(&store, 0, seoul as i64),
            [
                (midnight - DAY, "a".into(), 1, None),
                (midnight, "a".into(), 1, None),
            ]
        );
        assert_eq!(
            days(&store, midnight, seoul as i64),
            [(midnight, "a".into(), 1, None)]
        );
    }

    #[test]
    fn huge_values_do_not_break_the_sums() {
        let store = Store::open_in_memory().unwrap();
        for run in ["r1", "r2", "r3"] {
            let mut huge = record(run, 240, "a", 1, Some(u64::MAX));
            huge.totals.input = u64::MAX;
            store.put_usage("c", &[huge]).unwrap();
        }
        assert_eq!(days(&store, 0, 0)[0].3, Some(3 * MAX_VALUE));
    }
}
