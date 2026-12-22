//! One authenticated v1 exchange. Device identity always comes from the
//! transport. Live commands enter the ordinary owner transaction.

use super::{Impact, Update, pairing::admit, remote, sync};
use crate::{
    App,
    api::MAX_BODY,
    error::{Error, Result},
};
use lil_code_sync::Error as SyncError;
use std::{net::SocketAddr, sync::Arc};

pub(super) type Request = lil_code_sync::Request<sync::Page, remote::Packet>;
pub(super) type Reply = lil_code_sync::Reply<sync::Page, remote::Reply>;

impl App {
    pub(super) async fn exchange(
        &self,
        id: &str,
        address: SocketAddr,
        msg: Request,
    ) -> Result<Reply> {
        let pk = id.parse().map_err(|_| SyncError::PairingFailed)?;
        let bytes = self
            .transport()?
            .request(pk, address, serde_json::to_vec(&msg)?)
            .await
            .map_err(|_| SyncError::PairingFailed)?;
        serde_json::from_slice(&bytes).map_err(|_| SyncError::PairingFailed.into())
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
            Request::Join(request) => self.peer_transaction(|db| {
                let welcome = admit(db, &peer, request)?;
                Ok(Update {
                    value: Reply::Members(welcome),
                    impact: Impact::Authority,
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
                let impact = sync::receive(db, &peer, generation, after, batch)?.impact;
                Ok(Update {
                    value: Reply::Stored,
                    impact,
                })
            })?,
        };
        Ok(serde_json::to_vec(&reply)?)
    }
}
