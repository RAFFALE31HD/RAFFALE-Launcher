use std::collections::BTreeMap;

use launcher_core::{
    catalog::decode_manifest,
    install::model::{Digest, HashAlgorithm},
    modpacks::{
        diff::{
            Action, Baseline, FileIdentity, ManagedEntry, Observation, Plan, PlanError, PriorState,
            Target, plan,
        },
        snapshot::{
            Destination, JarDisablePolicy, PayloadSource, Placement, normalize,
            normalize_with_jar_policy,
        },
    },
};
use serde_json::{Value, json};

fn hash(byte: char, algorithm: HashAlgorithm) -> Digest {
    let length = match algorithm {
        HashAlgorithm::Sha1 => 40,
        HashAlgorithm::Sha256 => 64,
        HashAlgorithm::Sha512 => 128,
    };
    Digest::new(algorithm, &byte.to_string().repeat(length)).unwrap()
}

fn identity(byte: char) -> FileIdentity {
    FileIdentity {
        size: 7,
        digests: vec![hash(byte, HashAlgorithm::Sha512)],
    }
}

fn active(path: &str) -> Destination {
    Destination::new(path, Placement::Active).unwrap()
}

fn target() -> Target {
    Target {
        pack_id: "demo".into(),
        version: "2".into(),
        publication_revision: 4,
        manifest_digest: hash('a', HashAlgorithm::Sha512),
    }
}

fn file(path: &str, byte: char) -> Value {
    json!({
        "path": path,
        "downloads": ["https://cdn.modrinth.com/data/p/versions/v/file.jar"],
        "size": 7,
        "hashes": {"sha512": hash(byte, HashAlgorithm::Sha512).expected()},
        "side": "both",
        "optional": false
    })
}

fn manifest(files: &[Value], overrides: &Value) -> launcher_core::catalog::Manifest {
    decode_manifest(
        &serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "packId": "demo",
            "version": "2",
            "minecraftVersion": "1.21.1",
            "loader": {"id": "fabric", "version": "0.20.1"},
            "files": files,
            "overrides": overrides
        }))
        .unwrap(),
    )
    .unwrap()
}

fn baseline(entries: &[(&str, Placement, char)]) -> Baseline {
    Baseline {
        generation: Some(3),
        entries: entries
            .iter()
            .map(|(path, placement, byte)| ManagedEntry {
                destination: Destination::new(path, *placement).unwrap(),
                last_installed: identity(*byte),
            })
            .collect(),
    }
}

fn observations(
    baseline: &Baseline,
    paths: &[(Destination, PriorState)],
) -> BTreeMap<Destination, Observation> {
    paths
        .iter()
        .map(|(destination, state)| {
            let owner = baseline
                .entries
                .iter()
                .find(|entry| &entry.destination == destination)
                .map(|entry| entry.destination.canonical_path());
            (
                destination.clone(),
                Observation {
                    owner,
                    state: state.clone(),
                },
            )
        })
        .collect()
}

fn update(
    baseline: &Baseline,
    files: &[Value],
    states: &[(Destination, PriorState)],
) -> Result<Plan, PlanError> {
    let desired = normalize(&manifest(files, &json!({})), &BTreeMap::new()).unwrap();
    plan(
        target(),
        baseline.generation,
        baseline,
        &desired,
        &observations(baseline, states),
    )
}

#[test]
fn update_keeps_verified_files_and_only_acquires_changed_or_missing_content() {
    let baseline = baseline(&[
        ("mods/change.jar", Placement::Active, 'a'),
        ("mods/drop.jar", Placement::Active, 'a'),
        ("mods/keep.jar", Placement::Active, 'a'),
        ("mods/missing.jar", Placement::Active, 'a'),
    ]);
    let plan = update(
        &baseline,
        &[
            file("mods/missing.jar", 'a'),
            file("mods/keep.jar", 'a'),
            file("mods/change.jar", 'b'),
        ],
        &[
            (active("mods/change.jar"), PriorState::File(identity('a'))),
            (active("mods/drop.jar"), PriorState::File(identity('a'))),
            (active("mods/keep.jar"), PriorState::File(identity('a'))),
            (active("mods/missing.jar"), PriorState::Absent),
        ],
    )
    .unwrap();

    assert!(matches!(
        plan.actions(),
        [
            Action::Replace {
                prior: PriorState::File(_),
                ..
            },
            Action::Remove { .. },
            Action::Keep { .. },
            Action::Place { .. },
        ]
    ));
    assert_eq!(plan.acquisitions().len(), 2);
    assert_eq!(plan.next_entries().len(), 3);
}

#[test]
fn unmanaged_occupation_blocks_adopting_even_identical_contents() {
    assert!(matches!(
        update(
            &Baseline::default(),
            &[file("mods/target.jar", 'a')],
            &[(active("mods/target.jar"), PriorState::File(identity('a')))],
        ),
        Err(PlanError::Conflict { .. })
    ));
}

#[test]
fn missing_observations_or_stale_generations_cannot_authorize_changes() {
    let baseline = baseline(&[("mods/old.jar", Placement::Active, 'a')]);
    let desired = normalize(&manifest(&[], &json!({})), &BTreeMap::new()).unwrap();
    assert!(matches!(
        plan(target(), Some(2), &baseline, &desired, &BTreeMap::new()),
        Err(PlanError::GenerationMismatch { .. })
    ));
    assert!(matches!(
        plan(target(), Some(3), &baseline, &desired, &BTreeMap::new()),
        Err(PlanError::MissingObservation { .. })
    ));
}

#[test]
fn retains_edited_config_baseline_and_releases_ownership_of_dropped_edit() {
    let baseline = baseline(&[
        ("config/drop.cfg", Placement::Active, 'a'),
        ("config/keep.cfg", Placement::Active, 'a'),
    ]);
    let plan = update(
        &baseline,
        &[file("config/keep.cfg", 'b')],
        &[
            (active("config/drop.cfg"), PriorState::File(identity('c'))),
            (active("config/keep.cfg"), PriorState::File(identity('c'))),
        ],
    )
    .unwrap();
    assert!(matches!(
        plan.actions(),
        [Action::Keep { .. }, Action::Keep { .. }]
    ));
    assert_eq!(plan.acquisitions(), []);
    assert!(plan.force_request().is_none());
    assert_eq!(plan.next_entries(), &baseline.entries[1..]);
}

#[test]
fn force_approval_is_bound_to_target_baseline_and_actual_edits() {
    let baseline = baseline(&[("config/force.cfg", Placement::Active, 'a')]);
    let mut forced = file("config/force.cfg", 'b');
    forced["forceOverwrite"] = json!(true);
    let desired = normalize(&manifest(&[forced], &json!({})), &BTreeMap::new()).unwrap();
    let build = |target, baseline: &Baseline, edited| {
        plan(
            target,
            baseline.generation,
            baseline,
            &desired,
            &observations(
                baseline,
                &[(
                    active("config/force.cfg"),
                    PriorState::File(identity(edited)),
                )],
            ),
        )
        .unwrap()
    };
    let first = build(target(), &baseline, 'c');
    let approval = first.force_request().unwrap();
    assert!(!first.approval_matches(None));
    assert!(first.approval_matches(Some(&approval)));
    let mut republished = target();
    republished.publication_revision += 1;
    assert!(!build(republished, &baseline, 'c').approval_matches(Some(&approval)));
    assert!(!build(target(), &baseline, 'd').approval_matches(Some(&approval)));
    let mut newer = baseline.clone();
    newer.generation = Some(4);
    assert!(!build(target(), &newer, 'c').approval_matches(Some(&approval)));
    let already_desired = build(target(), &baseline, 'b');
    assert!(already_desired.force_request().is_none());
    assert!(matches!(already_desired.actions(), [Action::Keep { .. }]));
    assert_eq!(
        already_desired.next_entries()[0].last_installed,
        identity('b')
    );
}

#[test]
fn requires_every_published_digest_and_the_size_for_reuse() {
    let baseline = baseline(&[("mods/legacy.jar", Placement::Active, 'a')]);
    let mut legacy = file("mods/legacy.jar", 'a');
    legacy["hashes"] = json!({
        "sha1": hash('b', HashAlgorithm::Sha1).expected(),
        "sha256": hash('c', HashAlgorithm::Sha256).expected(),
    });
    let build = |actual| {
        update(
            &baseline,
            std::slice::from_ref(&legacy),
            &[(active("mods/legacy.jar"), PriorState::File(actual))],
        )
        .unwrap()
    };
    let mut actual = identity('a');
    actual.digests.push(hash('b', HashAlgorithm::Sha1));
    actual.digests.push(hash('c', HashAlgorithm::Sha256));
    assert!(matches!(
        build(actual.clone()).actions(),
        [Action::Keep { .. }]
    ));
    actual.size += 1;
    assert!(matches!(
        build(actual.clone()).actions(),
        [Action::Replace { .. }]
    ));
    actual.size -= 1;
    actual.digests.pop();
    assert!(matches!(build(actual).actions(), [Action::Replace { .. }]));
}

#[test]
fn normalizes_direct_overrides_and_archive_members_with_distinct_sources() {
    let mut server = file("mods/server.jar", 'b');
    server["side"] = json!("server");
    let mut member = file("config/Client.cfg", 'a');
    member.as_object_mut().unwrap().remove("downloads");
    let mut server_member = file("config/server.cfg", 'b');
    server_member["side"] = json!("server");
    server_member.as_object_mut().unwrap().remove("downloads");
    let desired = normalize(
        &manifest(
            &[server],
            &json!({
                "files": [file("config/direct.cfg", 'a')],
                "archives": [{
                    "downloads": ["https://cdn.modrinth.com/data/p/versions/v/overrides.zip"],
                    "size": 10,
                    "hashes": {"sha512": hash('b', HashAlgorithm::Sha512).expected()},
                    "entries": [member, server_member]
                }]
            }),
        ),
        &BTreeMap::new(),
    )
    .unwrap();
    let baseline = Baseline::default();
    let plan = plan(
        target(),
        None,
        &baseline,
        &desired,
        &observations(
            &baseline,
            &[
                (active("config/client.cfg"), PriorState::Absent),
                (active("config/direct.cfg"), PriorState::Absent),
            ],
        ),
    )
    .unwrap();
    let acquisitions = plan.acquisitions();
    assert_eq!(acquisitions.len(), 2);
    assert!(
        matches!(&acquisitions[0].source, PayloadSource::Archive { member, .. } if member == "config/Client.cfg")
    );
    assert!(matches!(
        &acquisitions[1].source,
        PayloadSource::Direct { .. }
    ));
    assert_eq!(plan.archives()[&0].members.len(), 2);
}

#[test]
fn optional_jar_relocation_checks_occupied_suffix_and_reuses_live_content() {
    let mut optional = file("mods/option.jar", 'a');
    optional["optional"] = json!(true);
    optional["defaultEnabled"] = json!(true);
    let manifest = manifest(&[optional], &json!({}));
    let choices = BTreeMap::from([("mods/option.jar".into(), false)]);
    let desired =
        normalize_with_jar_policy(&manifest, &choices, JarDisablePolicy::Adjacent).unwrap();
    let baseline = baseline(&[("mods/option.jar", Placement::Active, 'a')]);
    let disabled = Destination::new("mods/option.jar", Placement::AdjacentDisabled).unwrap();
    let build = |disabled_state| {
        plan(
            target(),
            Some(3),
            &baseline,
            &desired,
            &observations(
                &baseline,
                &[
                    (active("mods/option.jar"), PriorState::File(identity('a'))),
                    (disabled.clone(), disabled_state),
                ],
            ),
        )
    };
    assert!(matches!(
        build(PriorState::File(identity('a'))),
        Err(PlanError::Conflict { .. })
    ));
    let plan = build(PriorState::Absent).unwrap();
    assert!(matches!(plan.actions(), [Action::Relocate { to, .. }] if to == &disabled));
    assert_eq!(plan.acquisitions(), []);
    assert_eq!(plan.next_entries()[0].destination, disabled);

    let absent = Baseline::default();
    let never_enabled = self::plan(target(), None, &absent, &desired, &BTreeMap::new()).unwrap();
    assert_eq!(never_enabled.actions(), []);
    assert_eq!(never_enabled.acquisitions(), []);
    assert_eq!(never_enabled.options(), &choices);
}

#[test]
fn disabled_edited_config_moves_off_tree_and_reenables_without_acquisition() {
    let mut optional = file("config/option.cfg", 'b');
    optional["optional"] = json!(true);
    optional["defaultEnabled"] = json!(true);
    let manifest = manifest(&[optional], &json!({}));
    let active = active("config/option.cfg");
    let inactive = Destination::new("config/option.cfg", Placement::Inactive).unwrap();
    let disable = normalize(
        &manifest,
        &BTreeMap::from([("config/option.cfg".into(), false)]),
    )
    .unwrap();
    let enable = normalize(&manifest, &BTreeMap::new()).unwrap();
    let before = baseline(&[("config/option.cfg", Placement::Active, 'a')]);
    let disabled = plan(
        target(),
        Some(3),
        &before,
        &disable,
        &observations(
            &before,
            &[
                (active.clone(), PriorState::File(identity('c'))),
                (inactive.clone(), PriorState::Absent),
            ],
        ),
    )
    .unwrap();
    assert!(matches!(disabled.actions(), [Action::Relocate { to, .. }] if to == &inactive));
    let after = Baseline {
        generation: Some(4),
        entries: disabled.next_entries().to_vec(),
    };
    let restored = plan(
        target(),
        Some(4),
        &after,
        &enable,
        &observations(
            &after,
            &[
                (inactive, PriorState::File(identity('c'))),
                (active.clone(), PriorState::Absent),
            ],
        ),
    )
    .unwrap();
    assert!(matches!(restored.actions(), [Action::Relocate { to, .. }] if to == &active));
    assert_eq!(restored.acquisitions(), []);
    assert_eq!(restored.next_entries()[0].last_installed, identity('a'));
}

#[test]
fn rejects_reserved_destinations_and_portable_placement_conflicts() {
    for name in [
        "GAME-INSTALL.JSON",
        "game-install-pending.json/child",
        "Game-Natives",
        "Resources/x",
    ] {
        assert!(normalize(&manifest(&[file(name, 'a')], &json!({})), &BTreeMap::new()).is_err());
    }
    let mut optional = file("mods/option.jar", 'a');
    optional["optional"] = json!(true);
    optional["defaultEnabled"] = json!(false);
    let ordinary = file("mods/OPTION.jar.disabled/child", 'b');
    let desired = normalize_with_jar_policy(
        &manifest(&[optional, ordinary], &json!({})),
        &BTreeMap::new(),
        JarDisablePolicy::Adjacent,
    );
    assert!(desired.is_err());

    let baseline = baseline(&[("Config/old.cfg", Placement::Active, 'a')]);
    assert!(matches!(
        update(&baseline, &[file("config/OLD.CFG/child", 'a')], &[]),
        Err(PlanError::Conflict { .. })
    ));
}
