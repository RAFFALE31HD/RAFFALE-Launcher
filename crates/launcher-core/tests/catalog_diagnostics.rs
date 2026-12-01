use launcher_core::error::{CatalogIssue, ErrorCode, FormatDirection};

#[test]
fn catalog_diagnostics_only_include_safe_version_direction() {
    assert_eq!(
        CatalogIssue::unsupported(ErrorCode::ManifestSchemaUnsupported, FormatDirection::Newer)
            .to_ipc()
            .params["direction"],
        "newer"
    );
    assert_eq!(
        CatalogIssue::from(ErrorCode::CatalogSignatureInvalid)
            .to_ipc()
            .params,
        std::collections::BTreeMap::new()
    );
}
