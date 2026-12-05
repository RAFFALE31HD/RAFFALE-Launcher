//! Installed choices and stable option selectors.

use sha2::{Digest as _, Sha256};

use super::{
    error::ModpackError,
    model::Inventory,
    progress::{ModpackInstanceOptions, ModpackOption},
};
use crate::{error::ErrorCode, install::model::hex};

pub(super) fn option_id(path: &str) -> String {
    hex(&Sha256::digest(path.as_bytes()))
}

pub(super) fn option_path(inventory: &Inventory, id: &str) -> Result<String, ModpackError> {
    inventory
        .optional_choices
        .keys()
        .find(|path| option_id(path) == id)
        .cloned()
        .ok_or_else(|| ErrorCode::CatalogOptionInvalid.into())
}

pub(super) fn view(
    inventory: Inventory,
    pending: Option<&std::collections::BTreeMap<String, bool>>,
) -> ModpackInstanceOptions {
    ModpackInstanceOptions {
        pack_id: inventory.pack_id,
        generation: inventory.generation,
        items: inventory
            .optional_choices
            .into_iter()
            .map(|(path, enabled)| ModpackOption {
                option_id: option_id(&path),
                pending_enabled: pending
                    .and_then(|choices| choices.get(&path).copied())
                    .filter(|desired| *desired != enabled),
                display_path: path,
                enabled,
            })
            .collect(),
    }
}
