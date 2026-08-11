use crate::frame;
use crate::handler::{dispatch, Context};
use crate::settle::settle;
use futures::{SinkExt, StreamExt};
use iso8583::Message;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio_util::codec::Framed;
use tracing::{debug, error, info, warn};

/// How many messages one acquirer link may have in flight at once.
///
/// Every frame gets its own task so a slow authorization does not hold up the
/// echo behind it, but a peer that pipelines without reading would otherwise
/// spawn tasks until the process dies. The permit is taken before the task is
/// spawned, so hitting the limit stalls the read loop rather than growing the
/// queue: the backpressure lands on the socket, where the peer can see it.
pub const MAX_IN_FLIGHT_PER_LINK: usize = 64;

/// Responses queued for writing before a handler waits.
const WRITE_QUEUE: usize = 64;

/// One acquirer link.
///
/// Reads run concurrently with writes and each message is handled on its own
/// task, so a slow authorization does not hold up the echo behind it. Responses
/// funnel through a single writer, which is what keeps the framing coherent.
///
/// There is no deduplication by STAN here. A STAN is a rolling counter that
/// wraps, so it is a correlation key rather than an identity, and the response
/// carries it back in DE 11 for exactly that purpose. Replay protection belongs
/// where the money is: HoldBook refuses a second reservation for an
/// authorization it has already answered, and the vault refuses a second lock on
/// the same authId.
pub struct Server {
    listener: TcpListener,
    ctx: Arc<Context>,
}

impl Server {
    pub async fn bind(addr: SocketAddr, ctx: Arc<Context>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(addr).await?;
        Ok(Server { listener, ctx })
    }

    /// Useful when the caller asked for port 0 and needs to know what it got.
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub async fn run(self) {
        info!(addr = ?self.local_addr().ok(), "switch listening");
        loop {
            match self.listener.accept().await {
                Ok((sock, peer)) => {
                    let ctx = Arc::clone(&self.ctx);
                    tokio::spawn(async move {
                        if let Err(e) = serve_connection(sock, ctx).await {
                            warn!(%peer, error = %e, "connection ended");
                        }
                    });
                }
                // One bad connection, or briefly running out of descriptors, is
                // not a reason to stop answering card traffic. Returning here
                // would take the switch down without anyone noticing, which is
                // worse than the errors themselves.
                Err(e) if transient_accept_error(&e) => {
                    warn!(error = %e, "accept failed, continuing");
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => {
                    error!(error = %e, "listener is unusable, stopping");
                    return;
                }
            }
        }
    }
}

fn transient_accept_error(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::Interrupted
            | ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            // Where "too many open files" lands on most platforms. Recoverable
            // as soon as something closes.
            | ErrorKind::Other
    )
}

pub async fn serve_connection(sock: TcpStream, ctx: Arc<Context>) -> std::io::Result<()> {
    let _ = sock.set_nodelay(true);
    let framed = Framed::new(sock, frame::codec());
    let (mut sink, mut stream) = framed.split();

    let (tx, mut rx) = mpsc::channel::<bytes::Bytes>(WRITE_QUEUE);
    let writer = tokio::spawn(async move {
        while let Some(bytes) = rx.recv().await {
            if let Err(e) = sink.send(bytes).await {
                debug!(error = %e, "write failed, dropping link");
                return;
            }
        }
    });

    let permits = Arc::new(Semaphore::new(MAX_IN_FLIGHT_PER_LINK));

    while let Some(next) = stream.next().await {
        let raw = match next {
            Ok(b) => b,
            Err(e) => {
                // A framing error means the link is desynchronised. There is no
                // safe way to resume mid stream, so the link goes.
                warn!(error = %e, "framing error, closing link");
                break;
            }
        };

        // Taken before spawning, so the read loop stalls at the limit instead of
        // queueing work without bound.
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            break;
        };

        let ctx = Arc::clone(&ctx);
        let tx = tx.clone();

        tokio::spawn(async move {
            let _permit = permit;

            let request = match Message::decode(&raw, &ctx.spec) {
                Ok(m) => m,
                Err(e) => {
                    // Without a valid MTI and STAN there is nothing the acquirer
                    // could match a reply against, so there is no reply to send.
                    warn!(error = %e, bytes = raw.len(), "undecodable message dropped");
                    return;
                }
            };

            let outcome = match dispatch(&ctx, &request) {
                Ok(o) => o,
                Err(e) => {
                    error!(error = %e, %request, "handler failed");
                    return;
                }
            };

            // Response first. Spec section 5.2 is explicit that the 0110 is on
            // the wire before anything touches the chain, and the shape of
            // Outcome is what makes that true rather than remembered: dispatch
            // hands back work to do after this point and has no way to submit
            // anything itself.
            if let Some(response) = outcome.response {
                match response.encode(&ctx.spec) {
                    Ok(bytes) => {
                        debug!(%response, "replying");
                        if tx.send(bytes).await.is_err() {
                            // The link is gone. The chain work still has to run:
                            // the acquirer may already hold the approval.
                            warn!("response could not be queued, link closed");
                        }
                    }
                    Err(e) => error!(error = %e, "could not encode response"),
                }
            }

            // Hand settlement off rather than waiting for it. The permit this
            // task holds gates how many messages the link may have in flight,
            // and a chain write is a thousand times a decision: holding the
            // permit through one would make authorization throughput a function
            // of chain throughput.
            for job in outcome.after {
                match &ctx.settle_tx {
                    Some(q) => {
                        if q.send((job, tx.clone())).await.is_err() {
                            error!("settlement queue is closed, chain work dropped");
                        }
                    }
                    // No queue configured, so settle here. Tests use this.
                    None => settle(&ctx, job, &tx).await,
                }
            }
        });
    }

    drop(tx);
    let _ = writer.await;
    Ok(())
}
