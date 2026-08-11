use crate::builder::{auth_request, rrn, Sale};
use crate::client::Terminal;
use anyhow::{bail, Result};
use chrono::Utc;
use iso8583::Spec;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// What sustained traffic actually costs, measured at the socket.
///
/// The criterion benchmarks measure the decision in isolation, which is the
/// number that says whether the design can work. This is the number that says
/// what it does, including framing, the tokio scheduler, the loopback stack and
/// everything else a benchmark deliberately excludes. The two differ by roughly
/// an order of magnitude and both are worth knowing.
#[derive(Debug, Clone)]
pub struct Latencies {
    pub sent: usize,
    pub received: usize,
    pub approved: usize,
    pub wall: Duration,
    samples: Vec<Duration>,
}

impl Latencies {
    pub fn percentile(&self, p: f64) -> Duration {
        if self.samples.is_empty() {
            return Duration::ZERO;
        }
        // Nearest rank. With a few thousand samples the interpolation argument is
        // noise, and this is the definition a reader can reproduce by hand.
        let rank = ((p / 100.0) * self.samples.len() as f64).ceil() as usize;
        let idx = rank.clamp(1, self.samples.len()) - 1;
        self.samples.get(idx).copied().unwrap_or_default()
    }

    pub fn p50(&self) -> Duration {
        self.percentile(50.0)
    }
    pub fn p95(&self) -> Duration {
        self.percentile(95.0)
    }
    pub fn p99(&self) -> Duration {
        self.percentile(99.0)
    }

    pub fn throughput(&self) -> f64 {
        if self.wall.as_secs_f64() <= 0.0 {
            return 0.0;
        }
        self.received as f64 / self.wall.as_secs_f64()
    }

    pub fn report(&self) -> String {
        format!(
            "flood: {} sent, {} answered, {} approved in {:.2?}\n\
             p50 {:?}   p95 {:?}   p99 {:?}   max {:?}\n\
             {:.0} messages per second",
            self.sent,
            self.received,
            self.approved,
            self.wall,
            self.p50(),
            self.p95(),
            self.p99(),
            self.percentile(100.0),
            self.throughput(),
        )
    }
}

/// One message at a time, so each sample is a full round trip rather than a
/// share of a pipeline. This is the number that compares to an issuer window.
pub async fn measure(term: &mut Terminal, count: usize) -> Result<Latencies> {
    let sale = Sale {
        mcc: 5999,
        amount_minor: 100,
        ..Sale::default()
    };
    let now = Utc::now();
    let mut samples = Vec::with_capacity(count);
    let mut approved = 0;

    let started = Instant::now();
    for _ in 0..count {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        let request = auth_request(&sale, &stan, &reference, now)?;

        let at = Instant::now();
        let response = term.exchange_matching(&request).await?;
        samples.push(at.elapsed());

        if response.text(39) == Some("00") {
            approved += 1;
        }
    }
    let wall = started.elapsed();

    if samples.len() != count {
        bail!("expected {count} samples, got {}", samples.len());
    }
    samples.sort();

    Ok(Latencies {
        sent: count,
        received: samples.len(),
        approved,
        wall,
        samples,
    })
}

pub async fn run(target: SocketAddr, count: usize) -> Result<()> {
    let spec = Spec::load(crate::paths::config("spec-ascii.toml")?)?;
    let mut term = Terminal::connect(target, spec, "12345678901").await?;
    let l = measure(&mut term, count).await?;
    println!("{}", l.report());
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn fixture(micros: &[u64]) -> Latencies {
        let mut samples: Vec<Duration> = micros.iter().map(|m| Duration::from_micros(*m)).collect();
        samples.sort();
        Latencies {
            sent: samples.len(),
            received: samples.len(),
            approved: samples.len(),
            wall: Duration::from_secs(1),
            samples,
        }
    }

    #[test]
    fn percentiles_are_nearest_rank_and_reproducible_by_hand() {
        let l = fixture(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);
        assert_eq!(l.p50(), Duration::from_micros(50));
        assert_eq!(l.p95(), Duration::from_micros(100));
        assert_eq!(l.p99(), Duration::from_micros(100));
        assert_eq!(l.percentile(10.0), Duration::from_micros(10));
    }

    #[test]
    fn an_empty_run_reports_zero_rather_than_panicking() {
        let l = fixture(&[]);
        assert_eq!(l.p99(), Duration::ZERO);
        assert_eq!(l.throughput(), 0.0);
    }

    #[test]
    fn throughput_counts_what_came_back() {
        let l = fixture(&[1000; 500]);
        assert_eq!(l.throughput(), 500.0);
    }
}
