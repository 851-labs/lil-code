/// Membership and exchange failures. No variant carries an invitation,
/// untrusted peer text, device key or replicated data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// Invalid signature, missing membership or insufficient authority.
    #[error("Device is not authorized")]
    Forbidden,
    /// The founder cannot remove its own identity.
    #[error("The founder cannot remove itself")]
    FounderRemoval,
    /// The requested device is absent from the active roster.
    #[error("No matching device")]
    Missing,
    /// The current group already has the maximum number of active peers.
    #[error("Group is full")]
    GroupFull,
    /// The signed membership would exceed the v1 size limit.
    #[error("Membership record exceeds 2 MiB")]
    RosterTooLarge,
    /// The signed address of a paired device changed.
    #[error("Restart with the original paired address")]
    AddressChanged,
    /// A paired or currently inviting profile cannot join another group.
    #[error("Use an unpaired device without a pending invitation")]
    AlreadyPaired,
    /// An invitation or the response could not be authenticated.
    #[error("Check the invitation, device identity and connection")]
    PairingFailed,
    /// A membership change or concurrent exchange invalidated this round.
    #[error("Refresh group membership")]
    StaleGroup,
    /// A bounded counter or the membership encoding could not be produced.
    #[error("Could not encode membership state")]
    InvalidState,
}

impl From<Error> for lil_code_protocol::error::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Forbidden => Self::forbidden(),
            Error::Missing => Self::missing(),
            Error::FounderRemoval => Self::invalid("The founder cannot remove itself"),
            Error::GroupFull => Self::invalid("Group is full"),
            Error::RosterTooLarge => Self::invalid("Membership record exceeds 2 MiB"),
            Error::AddressChanged => Self::conflict(
                "address_changed",
                "Restart with the original paired address",
            ),
            Error::AlreadyPaired => Self::conflict(
                "already_paired",
                "Use an unpaired device without a pending invitation",
            ),
            Error::PairingFailed => Self::conflict(
                "pairing_failed",
                "Check the invitation, device identity and connection",
            ),
            Error::StaleGroup => Self::conflict("stale_group", "Refresh group membership"),
            Error::InvalidState => Self::internal(),
        }
    }
}
