use std::process::Command;

#[test]
fn all_real_publish_phases_reject_the_fixture_key_before_opening_a_target() {
    for (provider, phases) in [
        ("github", &["stage", "activate"][..]),
        ("s3", &["stage", "activate", "abort-bootstrap"][..]),
    ] {
        for phase in phases {
            let output = Command::new(env!("CARGO_BIN_EXE_pack-cli"))
                .args([
                    "--test-public-key",
                    "unread-fixture.pub",
                    "publish",
                    "--bundle",
                    "unread-bundle",
                    "--target",
                    provider,
                    "--target-config",
                    "unread-target.toml",
                    "--phase",
                    phase,
                ])
                .output()
                .unwrap();
            assert!(!output.status.success());
            let detail = String::from_utf8(output.stderr).unwrap();
            assert!(detail.contains("cannot use --test-public-key"), "{detail}");
            assert!(!detail.contains("unread-"), "{detail}");
        }
    }
}
