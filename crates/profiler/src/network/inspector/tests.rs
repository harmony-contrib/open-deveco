use super::*;
use serde_json::json;

#[derive(Default)]
struct Mock(Vec<(String, u64, bool)>);
impl InspectorNetwork for Mock {
    fn poll(&mut self) -> CoreResult<Option<InspectorPacket>> {
        unreachable!()
    }
    fn fetch_body(&mut self, id: &str, request_id: u64, response: bool) -> CoreResult<()> {
        self.0.push((id.into(), request_id, response));
        Ok(())
    }
}

#[derive(Default)]
struct Recording {
    transport: Mock,
    session: Session,
    items: BTreeMap<u64, Entry>,
}

impl Recording {
    fn push(&mut self, packet: InspectorPacket) {
        self.session
            .apply(packet, &mut self.transport, &mut |id, entry| {
                self.items.insert(id, entry.clone());
            })
            .unwrap();
    }
    fn event(&mut self, name: &str, params: Value) {
        self.push(InspectorPacket::Event(json!({
            "method": format!("Network.{name}"),
            "params": params
        })));
    }
}

#[test]
fn streaming_headers_phases_and_body_replace_one_row_without_credentials() {
    let mut r = Recording::default();
    r.event(
        "requestWillBeSentExtraInfo",
        json!({
            "requestId":"n1", "headers":{"Authorization":"private","X-Trace":"trace"}
        }),
    );
    r.event(
        "requestWillBeSent",
        json!({
            "requestId":"n1","timestamp":5.0,
            "request":{"url":"https://me:private@example.test/a?item=1&access%5ftoken=private",
            "method":"POST","postData":"name=abc&password=private"}
        }),
    );
    let req = &r.items[&1];
    assert!(!req.complete && req.request_headers.contains("trace"));
    assert!(req.url.contains("item=1"));
    assert!(!format!("{req:?}").contains("private"));
    r.event("responseReceived", json!({
        "requestId":"n1","timestamp":5.10,
        "response":{"status":201,"headers":{"Set-Cookie":"private", "Content-Type":"text/plain"},
            "timing":{"requestTime":5.0,"dnsStart":2,"dnsEnd":5,"connectStart":5,
                "sslStart":10,"sslEnd":30,"connectEnd":30,"sendStart":32,
                "sendEnd":33,"receiveHeadersEnd":99}}
    }));
    assert_eq!(r.items[&1].status, 201);
    assert!(r.items[&1].response_headers.contains("text/plain"));
    r.event("dataReceived", json!({"requestId":"n1","timestamp":5.135}));
    assert_eq!(r.items[&1].duration_ms, 135);
    r.event("loadingFinished", json!({"requestId":"n1","timestamp":5.2}));
    assert_eq!(r.transport.0, [("n1".to_string(), 1, true)]);
    r.push(InspectorPacket::Body {
        request_id: 1,
        response: true,
        content: r#"{"ok":true,"nested":[{"api_key":"private"}]}"#.into(),
    });
    let item = &r.items[&1];
    assert!(item.complete && item.response_body.contains("true"));
    assert!(!format!("{item:?}").contains("private"));
    let phases = item
        .phases
        .iter()
        .map(|p| (p.kind, p.offset_ms, p.duration_ms))
        .collect::<Vec<_>>();
    assert_eq!(
        phases,
        [
            (Kind::Queue, 0, 2),
            (Kind::Dns, 2, 3),
            (Kind::Connect, 5, 5),
            (Kind::Tls, 10, 20),
            (Kind::Queue, 30, 2),
            (Kind::Send, 32, 1),
            (Kind::Wait, 33, 66),
            (Kind::Download, 99, 101)
        ]
    );
    assert_eq!((item.start_ms, item.duration_ms), (5000, 200));
    assert_eq!(r.items.len(), 1);
}

#[test]
fn redirects_interleaved_events_and_delayed_post_data_keep_separate_rows() {
    let mut r = Recording::default();
    r.event(
        "requestWillBeSent",
        json!({"requestId":"rx","timestamp":1,
        "request":{"method":"POST","url":"http://example.test","hasPostData":true}}),
    );
    r.event(
        "requestWillBeSent",
        json!({"requestId":"other","timestamp":1.01,
        "request":{"method":"GET","url":"https://other.test"}}),
    );
    r.event("requestWillBeSent",json!({"requestId":"rx","timestamp":1.03,
        "redirectResponse":{"status":302,"headers":{"Location":"https://example.test?token=private"}},
        "request":{"method":"GET","url":"https://example.test"}}));
    r.event(
        "loadingFailed",
        json!({"requestId":"other","timestamp":1.1,
        "errorText":"net::ERR_CONNECTION_REFUSED"}),
    );
    r.push(InspectorPacket::Body {
        request_id: 1,
        response: false,
        content: "form-data".into(),
    });
    r.event(
        "responseReceived",
        json!({"requestId":"rx","timestamp":1.14,
        "response":{"status":204,"timing":{"dnsStart":-1,"dnsEnd":-1}}}),
    );
    r.event(
        "loadingFinished",
        json!({"requestId":"rx","timestamp":1.15}),
    );
    assert_eq!(r.transport.0, [("rx".to_string(), 1, false)]);
    assert_eq!(r.items[&1].status, 302);
    assert_eq!(r.items[&1].request_body, "form-data");
    assert!(!r.items[&1].response_headers.contains("private"));
    assert!(r.items[&2].error.ends_with("REFUSED"));
    assert_eq!(r.items[&3].status, 204);
    assert!(r.items[&3].request_body.is_empty());
    assert!(r.items.values().all(|e| e.complete));
}

#[test]
fn malformed_non_http_and_evicted_events_do_not_leak_data() {
    let mut r = Recording::default();
    for path in ["file:///home/local", "data:text/plain,hello", ""] {
        r.event(
            "requestWillBeSent",
            json!({"requestId":"x","timestamp":0,
            "request":{"method":"GET","url":path}}),
        );
    }
    assert!(r.items.is_empty());
    for id in 0..=MAX_REQUESTS {
        r.event(
            "requestWillBeSent",
            json!({"requestId":id,"timestamp":1.0,
            "request":{"method":"GET","url":"https://example.test"}}),
        );
    }
    assert_eq!(r.session.rows.len(), MAX_REQUESTS);
    r.event("loadingFinished", json!({"requestId":0,"timestamp":2}));
    assert!(r.transport.0.is_empty());
    let huge = "中".repeat(64 * 1024);
    assert!(preview(&Value::String(huge), false).len() <= 16 * 1024 + 3);
}

#[test]
fn dropping_capture_cancels_the_worker_and_drops_its_transport() {
    use std::sync::mpsc;
    use std::time::Duration;
    struct Idle(mpsc::Sender<()>);
    impl Drop for Idle {
        fn drop(&mut self) {
            self.0.send(()).unwrap();
        }
    }
    impl InspectorNetwork for Idle {
        fn poll(&mut self) -> CoreResult<Option<InspectorPacket>> {
            thread::sleep(Duration::from_millis(1));
            Ok(None)
        }
        fn fetch_body(&mut self, _: &str, _: u64, _: bool) -> CoreResult<()> {
            unreachable!()
        }
    }
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let capture = capture(Box::new(Idle(tx)), cancel.clone()).unwrap();
    drop(capture);
    assert!(cancel.load(Ordering::Acquire));
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
}
