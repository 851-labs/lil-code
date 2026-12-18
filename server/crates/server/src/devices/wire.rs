//! One request and one reply per authenticated transport exchange. The
//! sender identity comes from the transport, never a field in the packet.
//! The variant and field names below are the v1 JSON format.

use super::{
    Signed, Update,
    pairing::{admit, pairing_failed},
    sync,
};
use crate::{
    App,
    api::MAX_BODY,
    db::replica::Batch,
    devices::remote,
    error::{Error, Result},
};
use serde::{Deserialize, Serialize};
use std::{net::SocketAddr, sync::Arc};

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Remote(Box<remote::Packet>),
    Join {
        secret: String,
        address: SocketAddr,
    },
    Pull {
        membership: Signed,
        after: i64,
    },
    Push {
        generation: u64,
        after: i64,
        batch: Batch,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) enum Reply {
    Remote(remote::Reply),
    Members(Signed),
    Page {
        generation: u64,
        after: i64,
        batch: Batch,
    },
    Stored,
}

impl App {
    pub(super) async fn exchange(
        &self,
        id: &str,
        address: SocketAddr,
        msg: Request,
    ) -> Result<Reply> {
        let pk = id.parse().map_err(|_| pairing_failed())?;
        let bytes = self
            .transport()?
            .request(pk, address, serde_json::to_vec(&msg)?)
            .await
            .map_err(|_| pairing_failed())?;
        serde_json::from_slice(&bytes).map_err(|_| pairing_failed())
    }

    pub(crate) async fn send_remote(
        &self,
        id: &str,
        address: SocketAddr,
        request: remote::Packet,
    ) -> Result<remote::Reply> {
        self.transport()?;
        match self
            .exchange(id, address, Request::Remote(Box::new(request)))
            .await
        {
            Ok(Reply::Remote(reply)) => Ok(reply),
            _ => Err(remote::unavailable()),
        }
    }

    pub(super) fn incoming(self: &Arc<Self>, peer: String, packet: &[u8]) -> Result<Vec<u8>> {
        let reply = match serde_json::from_slice::<Request>(packet)? {
            Request::Remote(command) => {
                // Live commands use the ordinary local receipt transaction.
                // They must enter dispatch without a sync transaction or guard.
                if packet.len() > MAX_BODY + 1024 {
                    return Err(Error::invalid("Oversized remote command"));
                }
                let result = self
                    .receive_remote(&peer, *command)
                    .map_err(|error| error.code.to_owned());
                Reply::Remote(result)
            }
            Request::Join { secret, address } => self.peer_transaction(|db| {
                let welcome = admit(db, peer, address, &secret)?;
                Ok(Update {
                    value: Reply::Members(welcome),
                    changed: true,
                })
            })?,
            Request::Pull { membership, after } => {
                self.peer_transaction(|db| sync::pull(db, &peer, membership, after))?
            }
            Request::Push {
                generation,
                after,
                batch,
            } => self.peer_transaction(|db| {
                let changed = sync::receive(db, &peer, generation, after, batch)?;
                Ok(Update {
                    value: Reply::Stored,
                    changed,
                })
            })?,
        };
        Ok(serde_json::to_vec(&reply)?)
    }
}
