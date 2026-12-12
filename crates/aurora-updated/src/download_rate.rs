use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use zbus::{Connection, Proxy, Task, proxy::MethodFlags, zvariant::OwnedValue};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(500);
const QUERY_TIMEOUT: Duration = Duration::from_millis(250);

pub(super) struct DownloadRate {
    latest: Arc<Mutex<Option<u64>>>,
    // Dropping the child also cancels this task and discards its last rate.
    _task: Task<()>,
}

impl DownloadRate {
    pub(super) fn start(connection: Connection) -> Self {
        let latest = Arc::new(Mutex::new(None));
        let rate = Arc::clone(&latest);
        let executor = connection.executor().clone();
        let task = executor.spawn(
            async move {
                let Ok(properties) = Proxy::new(
                    &connection,
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1/unit/aurora_2dupdated_2eservice",
                    "org.freedesktop.DBus.Properties",
                )
                .await
                else {
                    return;
                };
                let mut previous = None;
                loop {
                    let current = ingress_bytes(&properties)
                        .await
                        .map(|bytes| (Instant::now(), bytes));
                    *rate.lock().unwrap() = bytes_per_second(previous, current);
                    previous = current;
                    async_io::Timer::after(SAMPLE_INTERVAL).await;
                }
            },
            "sample Aurora update ingress",
        );
        Self {
            latest,
            _task: task,
        }
    }

    pub(super) fn bytes_per_second(&self) -> Option<u64> {
        *self.latest.lock().unwrap()
    }
}

async fn ingress_bytes(properties: &Proxy<'_>) -> Option<u64> {
    let query = async {
        // Sampling is optional. Never start a manager on a development bus.
        let value: OwnedValue = properties
            .call_with_flags(
                "Get",
                MethodFlags::NoAutoStart.into(),
                &("org.freedesktop.systemd1.Service", "IPIngressBytes"),
            )
            .await
            .ok()??;
        let bytes = u64::try_from(value).ok()?;
        // systemd returns UINT64_MAX when IP accounting is unavailable.
        (bytes != u64::MAX).then_some(bytes)
    };
    futures_lite::future::race(query, async {
        async_io::Timer::after(QUERY_TIMEOUT).await;
        None
    })
    .await
}

fn bytes_per_second(
    previous: Option<(Instant, u64)>,
    current: Option<(Instant, u64)>,
) -> Option<u64> {
    let (before, received_before) = previous?;
    let (now, received_now) = current?;
    let delta = received_now.checked_sub(received_before)?;
    let nanos = now.checked_duration_since(before)?.as_nanos();
    let rate = (u128::from(delta) * 1_000_000_000).checked_div(nanos)?;
    Some(u64::try_from(rate).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_rate_reports_increment_and_stall() {
        let start = Instant::now();
        let later = start + SAMPLE_INTERVAL;
        assert_eq!(
            bytes_per_second(Some((start, 30_000)), Some((later, 130_000))),
            Some(200_000)
        );
        assert_eq!(
            bytes_per_second(Some((start, 30_000)), Some((later, 30_000))),
            Some(0)
        );
    }

    #[test]
    fn download_rate_requires_two_monotonic_samples() {
        let start = Instant::now();
        let baseline = Some((start, 30_000));
        assert_eq!(bytes_per_second(None, baseline), None);
        assert_eq!(bytes_per_second(baseline, None), None);
        assert_eq!(bytes_per_second(baseline, baseline), None);
        assert_eq!(
            bytes_per_second(baseline, Some((start + SAMPLE_INTERVAL, 50))),
            None
        );
    }
}
