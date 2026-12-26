//! A delegated archive service. No real mailbox, daemon, token or Vault.
#![cfg(all(target_os = "linux", feature = "msgvault"))]

use mcbtodo_client::vault::{Ability, Page, Position, Selection, Vault, msgvault::MsgVault};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener},
    thread::{self, JoinHandle},
};

const SELF: &str = "/api/v1/agent-tokens/self";
const ACCOUNTS: &str = "/api/v1/cli/accounts";
const LIST: &str =
    "/api/v1/messages/filter?source_id=4&message_type=email&hide_deleted=true&offset=0&limit=1";
const OPEN: &str = "/api/v1/messages/17";

fn archive(script: Vec<(&'static str, Value)>) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = thread::spawn(move || {
        for (path, reply) in script {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines().map(Result::unwrap);
            assert_eq!(lines.next().unwrap(), format!("GET {path} HTTP/1.1"));
            let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
            assert!(
                headers
                    .iter()
                    .any(|h| h.eq_ignore_ascii_case("X-Msgvault-Agent-Token: fixture"))
            );
            let body = reply.to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (address, peer)
}

fn accounts() -> Value {
    json!({"accounts":[{"id":4,"type":"imap","identifier":"example.invalid","retired":false}]})
}

fn grant() -> Value {
    json!({"id":"grant-A","permissions":["search.read","message.read"],
        "sources":[{"id":94,"type":"imap","identifier":"example.invalid","sender_keys":null,"incoming_senders":[]}]})
}

fn message() -> Value {
    json!({"id":17, "source_id":4, "source_message_id":"mail-100", "subject":"Meet at 3",
        "message_type":"email", "sent_at":"2026-12-25T10:00:00Z"})
}

fn listing() -> Value {
    json!({"messages":[message()], "offset":0, "limit":1,"has_more":true,"count":1,
        "applied_source_ids":[4], "index_state":"ready"})
}

fn detail() -> Value {
    let mut detail = message();
    detail["body_text"] = json!("North gate");
    detail["body"] = json!("<html>never interpret this</html>");
    detail
}

fn mount(address: SocketAddr) -> MsgVault {
    MsgVault::connect(address, "fixture".into(), "imap", "example.invalid").unwrap()
}

#[test]
fn one_vault_interface_opens_live_text_but_never_offers_workspace_writes() {
    let (address, peer) = archive(vec![
        (SELF, grant()),
        (ACCOUNTS, accounts()),
        (SELF, grant()),
        (SELF, grant()),
        (LIST, listing()),
        (ACCOUNTS, accounts()),
        (SELF, grant()),
        (OPEN, detail()),
        (ACCOUNTS, accounts()),
        (SELF, grant()),
        (
            "/api/v1/messages/filter?source_id=4&message_type=email&hide_deleted=true&offset=1&limit=1",
            json!({"messages":[],"count":0,"offset":1,"limit":1,"has_more":false,"applied_source_ids":[4]}),
        ),
        (ACCOUNTS, accounts()),
    ]);
    let mail = mount(address);
    let source: &dyn Vault = &mail;
    let ops = source.operations().unwrap();
    assert!(matches!(ops.daily, Ability::Unsupported));
    assert!(matches!(ops.reconcile, Ability::Unsupported));
    assert!(matches!(ops.text, Ability::Available(())));
    let catalog = ops.catalog.require().unwrap();
    let page = catalog.resources(Page::new(0, 1).unwrap()).unwrap();
    let Position::Live {
        mount, index_state, ..
    } = page.position
    else {
        panic!("fabricated a native snapshot")
    };
    assert_eq!(index_state.as_deref(), Some("ready"));
    assert_eq!(page.next.unwrap().offset(), 1);
    let item = &page.resources[0];
    assert!(matches!(item.selection(), Selection::Live{mount: origin, ..} if *origin == mount));
    assert_eq!(item.label, "Meet at 3");
    assert!(!item.can_pin());
    assert!(item.pinned("North gate").is_err());
    assert!(item.follow().is_err());
    assert_eq!(
        source.identity().unwrap_err().downcast_ref(),
        Some(&mcbtodo_client::ClientError::Incompatible)
    );
    assert_eq!(item.read_text().unwrap(), "North gate");
    let next = catalog.resources(page.next.unwrap()).unwrap();
    assert!(next.next.is_none() && next.resources.is_empty());
    peer.join().unwrap();
}

#[test]
fn rechecks_otherwise_valid_selection_before_body_request() {
    let mut search_only = grant();
    search_only["permissions"] = json!(["search.read"]);
    let mut changed = grant();
    changed["sources"][0]["identifier"] = json!("other.invalid");
    let mut replaced = grant();
    replaced["id"] = json!("different grant");
    let mut narrower = grant();
    narrower["sources"][0]["incoming_senders"] = json!(["new-filter"]);
    for revoked in [search_only, changed, replaced, narrower] {
        let (address, peer) = archive(vec![
            (SELF, grant()),
            (ACCOUNTS, accounts()),
            (SELF, grant()),
            (SELF, grant()),
            (LIST, listing()),
            (ACCOUNTS, accounts()),
            (SELF, revoked),
        ]);
        let mail = mount(address);
        let catalog = mail.operations().unwrap().catalog.require().unwrap();
        let page = catalog.resources(Page::new(0, 1).unwrap()).unwrap();
        assert!(page.resources[0].read_text().is_err());
        peer.join().unwrap();
    }
}

#[test]
fn listing_and_body_permissions_are_independent() {
    for (perm, browse) in [("search.read", true), ("message.read", false)] {
        let mut g = grant();
        g["permissions"] = json!([perm]);
        let (address, peer) = archive(vec![(SELF, g.clone()), (ACCOUNTS, accounts()), (SELF, g)]);
        let ops = mount(address);
        let ops = ops.operations().unwrap();
        assert_eq!(matches!(ops.catalog, Ability::Available(_)), browse);
        assert_eq!(matches!(ops.text, Ability::Denied), browse);
        peer.join().unwrap();
    }
}

#[test]
fn refuses_source_mismatch_deletion_masking_and_html_fallback() {
    for (key, value) in [
        ("source_id", json!(5)),
        ("source_message_id", json!("other-mail")),
        ("id", json!(18)),
        ("subject", json!("Updated")),
        ("message_type", json!("chat")),
        ("deleted_at", json!("2026-12-26T10:00:00Z")),
        ("body_text", Value::Null),
        ("body_text", json!("")),
        ("body_text", json!("[verification content masked]")),
    ] {
        let mut body = detail();
        body[key] = value;
        let (address, peer) = archive(vec![
            (SELF, grant()),
            (ACCOUNTS, accounts()),
            (SELF, grant()),
            (SELF, grant()),
            (LIST, listing()),
            (ACCOUNTS, accounts()),
            (SELF, grant()),
            (OPEN, body),
            (ACCOUNTS, accounts()),
        ]);
        let mail = mount(address);
        let page = mail
            .operations()
            .unwrap()
            .catalog
            .require()
            .unwrap()
            .resources(Page::new(0, 1).unwrap())
            .unwrap();
        assert!(page.resources[0].read_text().is_err(), "accepted {key}");
        peer.join().unwrap();
    }
}

#[test]
fn inconsistent_pagination_or_grant_never_means_an_empty_inbox() {
    assert!(Page::new(0, 0).is_err());
    assert!(Page::new(usize::MAX, 1).is_err());
    for (key, value) in [
        ("count", json!(2)),
        ("offset", json!(1)),
        ("limit", json!(500)),
        ("applied_source_ids", json!([-1])),
        ("applied_source_ids", json!([4, 5])),
    ] {
        let mut page = listing();
        page[key] = value;
        let (address, peer) = archive(vec![
            (SELF, grant()),
            (ACCOUNTS, accounts()),
            (SELF, grant()),
            (SELF, grant()),
            (LIST, page),
            (ACCOUNTS, accounts()),
        ]);
        let mail = mount(address);
        let catalog = mail.operations().unwrap().catalog.require().unwrap();
        assert!(catalog.resources(Page::new(0, 1).unwrap()).is_err());
        peer.join().unwrap();
    }
}

#[test]
fn same_grant_cannot_silently_follow_a_reassigned_source_id() {
    for key in ["id", "retired", "identifier"] {
        let mut changed = accounts();
        changed["accounts"][0][key] = match key {
            "id" => json!(41),
            "retired" => json!(true),
            _ => json!("reused.invalid"),
        };
        let (address, peer) = archive(vec![
            (SELF, grant()),
            (ACCOUNTS, accounts()),
            (SELF, grant()),
            (SELF, grant()),
            (LIST, listing()),
            (ACCOUNTS, changed),
        ]);
        let mail = mount(address);
        let catalog = mail.operations().unwrap().catalog.require().unwrap();
        assert!(catalog.resources(Page::new(0, 1).unwrap()).is_err());
        peer.join().unwrap();
    }
}

#[test]
fn a_live_mbox_account_must_not_be_retired_or_merged() {
    // 0.29 had no "retired" field. It used a pair of lifecycle flags.
    for (account, ok) in [
        (
            json!({"history_only":false,"merged_into_source_id":0}),
            true,
        ),
        (
            json!({"history_only":true,"merged_into_source_id":0}),
            false,
        ),
        (
            json!({"history_only":false,"merged_into_source_id":20}),
            false,
        ),
        (json!({}), false),
    ] {
        let mut row = account;
        row["type"] = json!("imap");
        row["identifier"] = json!("example.invalid");
        row["id"] = json!(4);
        let (addr, peer) = archive(vec![(SELF, grant()), (ACCOUNTS, json!({"accounts":[row]}))]);
        let result = MsgVault::connect(addr, "fixture".into(), "imap", "example.invalid");
        peer.join().unwrap();
        assert_eq!(result.is_ok(), ok);
    }
}
