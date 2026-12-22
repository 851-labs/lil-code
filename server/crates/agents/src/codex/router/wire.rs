//! Drain stdout independently of stdin. A slow peer may not consume
//! unbounded memory or strand the other half of the connection.
use super::{Shared, Token, closed, invalid};
use serde_json::Value;
use std::{
    io::{self, ErrorKind},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch},
};
use zeroize::Zeroizing;

const IN_LIMIT: usize = 2 * 1024 * 1024;
const OUT_LIMIT: usize = 4 * 1024 * 1024;
type Receipt = (Token, oneshot::Sender<io::Result<()>>);

pub(super) struct Packet {
    line: Zeroizing<Vec<u8>>,
    receipt: Option<Receipt>,
    callback: Option<Value>,
    _budget: OwnedSemaphorePermit,
}

impl Packet {
    pub(super) fn new(
        value: &Value,
        budget: &Arc<Semaphore>,
        receipt: Option<Receipt>,
    ) -> io::Result<Self> {
        let mut line = Zeroizing::new(serde_json::to_vec(value).map_err(|_| invalid())?);
        line.push(b'\n');
        if line.len() > OUT_LIMIT {
            return Err(invalid());
        }
        let permit = budget
            .clone()
            .try_acquire_many_owned(line.len() as u32)
            .map_err(|_| ErrorKind::WouldBlock)?;
        let callback =
            (receipt.is_some() && value.get("method").is_none()).then(|| value["id"].clone());
        Ok(Self {
            line,
            receipt,
            callback,
            _budget: permit,
        })
    }
}

pub(super) fn start(
    input: impl AsyncWrite + Unpin + Send + 'static,
    reader: impl AsyncBufRead + Unpin + Send + 'static,
    queue: mpsc::Receiver<Packet>,
    mut stop: watch::Receiver<bool>,
    shared: &Arc<Shared>,
) {
    let mut stop_writer = stop.clone();
    let writer = shared.clone();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = stop_writer.changed() => {}
            Err(error) = write(input, queue, &writer) => writer.lock().stop(error.kind()),
        }
    });
    let shared = shared.clone();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = stop.changed() => {}
            Err(error) = read(reader, &shared) => shared.lock().stop(error.kind()),
        }
    });
}

async fn write(
    mut input: impl AsyncWrite + Unpin,
    mut queue: mpsc::Receiver<Packet>,
    shared: &Shared,
) -> io::Result<()> {
    while let Some(packet) = queue.recv().await {
        if let Some((token, _)) = packet.receipt.as_ref()
            && !shared.lock().claim_write(*token, packet.callback.as_ref())
        {
            continue;
        }
        tokio::time::timeout(Duration::from_secs(5), async {
            input.write_all(&packet.line).await?;
            input.flush().await
        })
        .await
        .map_err(|_| ErrorKind::TimedOut)??;
        if let Some((_, ack)) = packet.receipt {
            let _ = ack.send(Ok(()));
        }
    }
    Err(closed())
}

async fn read(mut reader: impl AsyncBufRead + Unpin, shared: &Arc<Shared>) -> io::Result<()> {
    let mut bytes = Zeroizing::new(Vec::new());
    loop {
        bytes.clear();
        (&mut reader)
            .take(IN_LIMIT as u64)
            .read_until(b'\n', &mut bytes)
            .await?;
        if bytes.last() != Some(&b'\n') {
            return Err(if bytes.len() == IN_LIMIT {
                invalid()
            } else {
                ErrorKind::UnexpectedEof.into()
            });
        }
        let value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let overflow = shared.lock().receive(value, bytes.len())?;
        if let Some(token) = overflow {
            shared.retire(token, false);
        }
    }
}
