use crate::frame;
use crate::handler::{dispatch, Context};
use futures::{SinkExt, StreamExt};
use iso8583::Message;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::codec::Framed;
use tracing::{debug, error, info, warn};

/// One acquirer link.
///
/// Reads run concurrently with writes and each message is handled on its own
/// task, so a slow authorization does not hold up the echo behind it. Responses
/// funnel through a single writer, which is what keeps the framing coherent.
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
                Err(e) => {
                    error!(error = %e, "accept failed");
                    return;
                }
            }
        }
    }
}

/// STANs currently being worked on, so a repeat while the first is still in
/// flight is answered rather than processed twice.
#[derive(Debug, Default)]
struct InFlight(Mutex<HashSet<String>>);

impl InFlight {
    fn claim(&self, stan: &str) -> bool {
        match self.0.lock() {
            Ok(mut set) => set.insert(stan.to_string()),
            // A poisoned lock means a handler panicked. Refusing new work on this
            // connection is safer than guessing at the state.
            Err(_) => false,
        }
    }

    fn release(&self, stan: &str) {
        if let Ok(mut set) = self.0.lock() {
            set.remove(stan);
        }
    }
}

pub async fn serve_connection(sock: TcpStream, ctx: Arc<Context>) -> std::io::Result<()> {
    let _ = sock.set_nodelay(true);
    let framed = Framed::new(sock, frame::codec());
    let (mut sink, mut stream) = framed.split();

    let (tx, mut rx) = mpsc::channel::<bytes::Bytes>(64);
    let writer = tokio::spawn(async move {
        while let Some(bytes) = rx.recv().await {
            if let Err(e) = sink.send(bytes).await {
                debug!(error = %e, "write failed, dropping link");
                return;
            }
        }
    });

    let in_flight = Arc::new(InFlight::default());

    while let Some(next) = stream.next().await {
        let raw = match next {
            Ok(b) => b,
            Err(e) => {
                // A framing error means the link is desynchronised. There is no
                // safe way to resume mid-stream, so the link goes.
                warn!(error = %e, "framing error, closing link");
                break;
            }
        };

        let ctx = Arc::clone(&ctx);
        let tx = tx.clone();
        let in_flight = Arc::clone(&in_flight);

        tokio::spawn(async move {
            let request = match Message::decode(&raw, &ctx.spec) {
                Ok(m) => m,
                Err(e) => {
                    // Nothing to reply to: without a valid MTI and STAN we cannot
                    // build a response the acquirer could match.
                    warn!(error = %e, bytes = raw.len(), "undecodable message dropped");
                    return;
                }
            };

            let stan = request.text(11).unwrap_or_default().to_string();
            if !stan.is_empty() && !in_flight.claim(&stan) {
                warn!(stan, "duplicate STAN already in flight, dropped");
                return;
            }

            let outcome = dispatch(&ctx, &request);

            if !stan.is_empty() {
                in_flight.release(&stan);
            }

            let response = match outcome {
                Ok(Some(r)) => r,
                Ok(None) => return,
                Err(e) => {
                    error!(error = %e, %request, "handler failed");
                    return;
                }
            };

            match response.encode(&ctx.spec) {
                Ok(bytes) => {
                    debug!(%response, "replying");
                    let _ = tx.send(bytes).await;
                }
                Err(e) => error!(error = %e, "could not encode response"),
            }
        });
    }

    drop(tx);
    let _ = writer.await;
    Ok(())
}
