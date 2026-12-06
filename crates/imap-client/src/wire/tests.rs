use super::Session;
use crate::connection::append_quoted;
use imap_proto::{Response, Status};
use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

#[tokio::test]
async fn reassembles_fragmented_literal_and_retains_next_response() {
    let (client, mut server) = duplex(16);
    let task = tokio::spawn(async move {
        for chunk in [
            b"* 1 FETCH (UID 9 ".as_slice(),
            b"BODY[HEADER]<0> {5}\r\nxx",
            b"xxx)\r\n* 1 EXISTS\r\n",
        ] {
            server.write_all(chunk).await.unwrap();
            tokio::task::yield_now().await;
        }
    });
    let mut session = Session::new(client);
    assert!(
        matches!(session.response().await.unwrap(), Response::Fetch(1, attrs) if attrs.len() == 2)
    );
    assert!(matches!(
        session.response().await.unwrap(),
        Response::MailboxData(_)
    ));
    task.await.unwrap();
}

#[tokio::test]
async fn command_processes_untagged_frames_until_matching_completion() {
    let (client, mut server) = duplex(256);
    let task = tokio::spawn(async move {
        let mut bytes = vec![0; b"Z00000001 EXAMINE \"INBOX\"\r\n".len()];
        server.read_exact(&mut bytes).await.unwrap();
        assert_eq!(bytes, b"Z00000001 EXAMINE \"INBOX\"\r\n");
        server
            .write_all(b"* 3 EXISTS\r\nZ00000001 OK [READ-ONLY] opened\r\n")
            .await
            .unwrap();
    });
    let mut session = Session::new(client);
    let mut count = 0;
    session
        .command("EXAMINE \"INBOX\"", |frame| {
            assert!(matches!(frame, Response::MailboxData(_)));
            count += 1;
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(count, 1);
    task.await.unwrap();
}

#[tokio::test]
async fn an_unrelated_completion_cannot_complete_the_command() {
    let (client, mut server) = duplex(256);
    server
        .write_all(b"Z00000002 OK unrelated\r\n")
        .await
        .unwrap();
    let mut session = Session::new(client);
    assert!(
        session
            .finish("Z00000001", false, |_| Ok(()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn greeting_and_quoted_values_match_normal_wire_syntax() {
    let (client, mut server) = duplex(64);
    server.write_all(b"* OK Synthetic IMAP\r\n").await.unwrap();
    assert!(matches!(
        Session::new(client).response().await.unwrap(),
        Response::Data {
            status: Status::Ok,
            ..
        }
    ));
    let mut value = String::new();
    append_quoted(&mut value, r#"folder"a\b"#);
    assert_eq!(value, r#""folder\"a\\b""#);
}
