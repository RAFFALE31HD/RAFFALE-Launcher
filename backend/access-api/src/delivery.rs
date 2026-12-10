use std::time::Duration;

use access_contract::{DeliveryGrant, ProtectedFile};
use url::Url;

use crate::catalog::{ProtectedStore, ServiceFailure};

// Feature 007 delivery ceiling. Session expiry can shorten this window.
const MAX_GRANT_SECONDS: u64 = 15 * 60;

pub async fn grant(
    store: &impl ProtectedStore,
    private_origin: &Url,
    file: &ProtectedFile,
    now: u64,
    session_expiry: u64,
) -> Result<DeliveryGrant, ServiceFailure> {
    let lifetime = session_expiry.saturating_sub(now).min(MAX_GRANT_SECONDS);
    if lifetime == 0 {
        return Err(ServiceFailure::Unavailable);
    }
    let url = store
        .presign_file(&file.sha512, now, Duration::from_secs(lifetime))
        .await?;
    let parsed = Url::parse(&url).map_err(|_| ServiceFailure::Unavailable)?;
    if parsed.scheme() != "https"
        || parsed.origin() != private_origin.origin()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || parsed.query().is_none()
    {
        return Err(ServiceFailure::Unavailable);
    }
    Ok(DeliveryGrant {
        file_id: file.id.clone(),
        url,
        expires_at: now
            .checked_add(lifetime)
            .ok_or(ServiceFailure::Unavailable)?,
    })
}
