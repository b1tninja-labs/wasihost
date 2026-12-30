//! The wire format: round trips and hostile input.

use wasihost_client::proto::{Code, MAX_DATA, MAX_MESSAGE, Malformed, Message, Offer};

fn all() -> Vec<Message> {
    vec![
        Message::Hello { version: 1 },
        Message::Welcome {
            version: 1,
            offers: vec![Offer {
                name: "tcp.connect".into(),
                version: 1,
                grants: vec!["127.0.0.1:1".into()],
            }],
        },
        Message::Open {
            channel: 1,
            capability: "tcp.connect".into(),
            version: 1,
            params: b"x".to_vec(),
        },
        Message::Opened {
            channel: 1,
            credit: 5,
        },
        Message::Data {
            channel: 1,
            data: vec![7; 3],
        },
        Message::Credit {
            channel: 1,
            credit: 9,
        },
        Message::Request {
            channel: 2,
            id: 3,
            method: 4,
            payload: vec![1],
        },
        Message::Response {
            channel: 2,
            id: 3,
            payload: vec![],
        },
        Message::Error {
            channel: 0,
            id: 0,
            code: Code::Version,
            text: "no".into(),
        },
        Message::Cancel { channel: 2, id: 3 },
        Message::Close { channel: 2 },
        Message::End { channel: 2 },
    ]
}

#[test]
fn cap_codec() {
    for m in all() {
        let bytes = m.encode().unwrap();
        assert_eq!(Message::decode(&bytes), Ok(m.clone()));
        // A cut message is an error or, inside a trailing payload, a shorter message: never the same one.
        for cut in 0..bytes.len() {
            assert_ne!(Message::decode(&bytes[..cut]), Ok(m.clone()), "{m:?} {cut}");
        }
        // Every one-octet change decodes or fails; neither panics.
        for at in 0..bytes.len() {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut changed = bytes.clone();
                changed[at] = value;
                let _ = Message::decode(&changed);
            }
        }
    }
    // The fixed part, cut short.
    let close = Message::Close { channel: 1 }.encode().unwrap();
    for cut in 0..close.len() {
        assert_eq!(Message::decode(&close[..cut]), Err(Malformed), "{cut}");
    }
    let mut long = close;
    long.push(0);
    assert_eq!(Message::decode(&long), Err(Malformed), "a trailing octet");

    for bytes in [
        &[0u8, 0, 0, 0, 0][..],
        &[13, 1, 0, 0, 0],
        &[1, 1, 0, 0, 0, 1, 0],
        &[5, 0, 0, 0, 0, 1],
        // A welcome that claims 255 capabilities and holds none.
        &[2, 0, 0, 0, 0, 1, 0, 255],
    ] {
        assert_eq!(Message::decode(bytes), Err(Malformed), "{bytes:?}");
    }
    // Over the bounds, both ways.
    let mut big = vec![5, 1, 0, 0, 0];
    big.resize(5 + MAX_DATA + 1, 0);
    assert_eq!(Message::decode(&big), Err(Malformed));
    assert_eq!(Message::decode(&vec![5; MAX_MESSAGE + 1]), Err(Malformed));
    let over = Message::Data {
        channel: 1,
        data: vec![0; MAX_DATA + 1],
    };
    assert_eq!(over.encode(), Err(Malformed));

    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for round in 0..4000 {
        let mut bytes = Vec::new();
        for _ in 0..40 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            bytes.extend_from_slice(&seed.to_le_bytes()[..2]);
        }
        // A known type, so that the bodies are reached.
        bytes[0] = u8::try_from(1 + round % 11).unwrap();
        let _ = Message::decode(&bytes);
        bytes[1..5].fill(0);
        let _ = Message::decode(&bytes);
    }
}

#[test]
fn debug_shows_no_payload() {
    let m = Message::Data {
        channel: 1,
        data: b"secret".to_vec(),
    };
    assert_eq!(format!("{m:?}"), "Data(1, 6 octets)");
    let reader = wasihost_client::proto::Reader::new(b"secret");
    assert_eq!(format!("{reader:?}"), "Reader(6 octets)");
}

/// 0 is what an `Error` about the channel or the connection carries, so no request may have it.
#[test]
fn a_request_has_an_identifier() {
    let request = Message::Request {
        channel: 1,
        id: 0,
        method: 1,
        payload: vec![],
    };
    assert_eq!(Message::decode(&request.encode().unwrap()), Err(Malformed));
}
