use std::{
    collections::BTreeSet,
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

use access_api::{
    dynamodb::DynamoMembershipWriter,
    membership::{
        AuditEvent, EditError, MembershipEdit, MembershipWriteError, MembershipWriter,
        apply_membership_edit,
    },
    proof::OsEntropy,
};
use serde::Deserialize;

const USAGE: &str = "Usage: manage-membership <membership-table> <new-private-audit-file>\n\
Read a JSON edit from stdin with actor, uuid, expectedRevision and groups.\n\
Expected revision 0 creates a membership. Use an empty groups array to revoke all groups.\n\
Use AWS credentials scoped to conditional membership writes.";
const INPUT_LIMIT: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    actor: String,
    uuid: String,
    expected_revision: u64,
    groups: BTreeSet<String>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let [table, audit_path] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let Some(table) = table.to_str().filter(|table| !table.trim().is_empty()) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(table, Path::new(audit_path)).await {
        Ok(revision) => {
            println!("Applied membership revision {revision}.");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn run(table: &str, audit_path: &Path) -> Result<u64, &'static str> {
    let input = read_input(io::stdin().lock()).map_err(message)?;
    let edit =
        MembershipEdit::new(&input.uuid, input.expected_revision, input.groups).map_err(message)?;
    let mut audit =
        open_private_audit(audit_path).map_err(|_| "Cannot create a new private audit file.")?;

    apply_membership_edit(
        &OperatorTarget(table),
        &edit,
        &input.actor,
        &OsEntropy,
        |event| append_event(&mut audit, event),
    )
    .await
    .map_err(message)
}

struct OperatorTarget<'a>(&'a str);

impl MembershipWriter for OperatorTarget<'_> {
    async fn replace(&self, edit: &MembershipEdit) -> Result<(), MembershipWriteError> {
        // A lost response may follow a successful write. Leave reconciliation to the operator.
        let config = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .retry_config(aws_config::retry::RetryConfig::standard().with_max_attempts(1))
            .load()
            .await;
        if config.region().is_none() {
            return Err(MembershipWriteError::Unavailable);
        }
        DynamoMembershipWriter::new(aws_sdk_dynamodb::Client::new(&config), self.0.to_owned())
            .replace(edit)
            .await
    }
}

fn read_input(input: impl Read) -> Result<Input, EditError> {
    let mut bytes = Vec::new();
    let size = input
        .take(INPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EditError::InvalidInput)?;
    if size as u64 > INPUT_LIMIT {
        return Err(EditError::InvalidInput);
    }
    serde_json::from_slice(&bytes).map_err(|_| EditError::InvalidInput)
}

#[cfg(unix)]
fn open_private_audit(path: &Path) -> io::Result<File> {
    use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt as _};

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_private_audit(_: &Path) -> io::Result<File> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "The membership operator requires Unix private file permissions.",
    ))
}

fn append_event(audit: &mut File, event: &AuditEvent<'_>) -> io::Result<()> {
    serde_json::to_writer(&mut *audit, event)?;
    audit.write_all(b"\n")?;
    audit.sync_all()
}

const fn message(error: EditError) -> &'static str {
    match error {
        EditError::InvalidInput => "Invalid membership edit.",
        EditError::StaleRevision => {
            "The expected revision is stale. Check the current membership before retrying."
        }
        EditError::Unavailable | EditError::AuditUnavailable => {
            "The edit could not be confirmed. Check the current membership and private audit before retrying."
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::{EditError, INPUT_LIMIT, read_input};

    #[test]
    fn operator_input_requires_an_explicit_expected_revision_and_group_set() {
        let valid = br#"{"actor":"fixture-operator","uuid":"00000000-0000-4000-8000-000000000001","expectedRevision":4,"groups":[]}"#;
        let input = read_input(&valid[..]).ok().unwrap();
        assert_eq!(input.expected_revision, 4);
        assert!(input.groups.is_empty());
        for invalid in [
            &br#"{"actor":"fixture-operator","uuid":"fixture-uuid","expectedRevision":4}"#[..],
            &br#"{"actor":"fixture-operator","uuid":"fixture-uuid","groups":[]}"#[..],
            &br#"{"actor":"fixture-operator","uuid":"fixture-uuid","expectedRevision":4,"groups":[],"bearer":"fixture-canary"}"#[..],
        ] {
            assert!(matches!(read_input(invalid), Err(EditError::InvalidInput)));
        }
        assert!(matches!(
            read_input(std::io::repeat(b' ').take(INPUT_LIMIT + 1)),
            Err(EditError::InvalidInput)
        ));
    }
}
