use anyhow::{anyhow, Result};
use futures::{SinkExt, StreamExt};
use iso8583::{Message, Spec};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::LazyLock;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;

/// An acquirer link, from the terminal side.
pub struct Terminal {
    framed: Framed<TcpStream, tokio_util::codec::LengthDelimitedCodec>,
    spec: Spec,
    /// Messages read while looking for a particular reply.
    ///
    /// The switch sends 0420 advices unprompted, so a read that is waiting for a
    /// specific STAN will sometimes see one first. Dropping it would lose the
    /// only notice the acquirer gets that an approval it holds is worthless, so
    /// it waits here instead and the next recv finds it.
    pending: std::collections::VecDeque<Message>,
    pub acquirer_id: String,
}

/// The STAN counter belongs to the acquirer, not to a connection.
///
/// Two terminals each starting at one would issue the same STANs, and since the
/// RRN is built from the STAN they would issue the same RRNs too. The switch
/// would rightly see the second as a replay of the first.
///
/// It starts somewhere random rather than at one for the same reason. A real
/// acquirer persists this counter across restarts; a simulator that reset to one
/// every time it was invoked would collide with its own previous run, which is
/// exactly what happened before this was added.
static ACQUIRER_STAN: LazyLock<AtomicU32> =
    LazyLock::new(|| AtomicU32::new(rand::random::<u32>() % 900_000));

impl Terminal {
    pub async fn connect(addr: SocketAddr, spec: Spec, acquirer_id: &str) -> Result<Self> {
        let sock = TcpStream::connect(addr).await?;
        sock.set_nodelay(true)?;
        Ok(Terminal {
            framed: Framed::new(sock, switch::frame::codec()),
            spec,
            pending: std::collections::VecDeque::new(),
            acquirer_id: acquirer_id.to_string(),
        })
    }

    /// DE 11. Six digits, wraps at 999999 the way a real acquirer counter does.
    pub fn next_stan(&self) -> String {
        let n = ACQUIRER_STAN.fetch_add(1, Ordering::SeqCst) % 1_000_000;
        format!("{n:06}")
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    pub async fn send(&mut self, m: &Message) -> Result<()> {
        let bytes = m.encode(&self.spec)?;
        self.framed.send(bytes).await?;
        Ok(())
    }

    pub async fn recv(&mut self) -> Result<Message> {
        if let Some(m) = self.pending.pop_front() {
            return Ok(m);
        }
        self.read_one().await
    }

    async fn read_one(&mut self) -> Result<Message> {
        let raw = self
            .framed
            .next()
            .await
            .ok_or_else(|| anyhow!("switch closed the link"))??;
        Ok(Message::decode(&raw, &self.spec)?)
    }

    /// Anything read out of order and not yet consumed.
    pub fn pending(&self) -> &std::collections::VecDeque<Message> {
        &self.pending
    }

    /// Send and wait for the next message back.
    ///
    /// Only correct with one message in flight. The switch handles messages
    /// concurrently and answers in whatever order they finish, so with several
    /// outstanding this would hand back somebody else's reply. Use
    /// `exchange_matching` when pipelining.
    pub async fn exchange(&mut self, m: &Message) -> Result<Message> {
        self.send(m).await?;
        self.recv().await
    }

    /// Send, then read until the reply carrying this STAN turns up.
    ///
    /// DE 11 is the correlation key and the switch echoes it, which is what
    /// makes out of order responses safe to pipeline.
    pub async fn exchange_matching(&mut self, m: &Message) -> Result<Message> {
        let stan = m
            .text(11)
            .ok_or_else(|| anyhow!("cannot correlate a message with no STAN"))?
            .to_string();
        self.send(m).await?;

        // Check anything already set aside before reading more.
        if let Some(i) = self
            .pending
            .iter()
            .position(|p| p.text(11) == Some(stan.as_str()))
        {
            if let Some(found) = self.pending.remove(i) {
                return Ok(found);
            }
        }

        loop {
            let r = self.read_one().await?;
            if r.text(11) == Some(stan.as_str()) {
                return Ok(r);
            }
            // Somebody else's reply, or an unprompted advice. Keep it.
            self.pending.push_back(r);
        }
    }

    /// Bounded wait, so a scenario that expects no reply fails fast rather than
    /// hanging the whole suite.
    pub async fn recv_within(&mut self, d: std::time::Duration) -> Result<Message> {
        tokio::time::timeout(d, self.recv())
            .await
            .map_err(|_| anyhow!("no response within {d:?}"))?
    }
}
