//! A single forward and socket per selection. Older runtimes fall back to uitest once.
use super::frame::Frame;
use crate::hdc;
use open_deveco_core::{
    CoreError, CoreResult, InspectorOptions, ToolchainSettings, UiInspectorSnapshot,
};
use serde_json::{Value, json};
use std::{
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{
    Error, Message, WebSocket, client::client_with_config, protocol::WebSocketConfig,
};

fn failed(e: impl std::fmt::Display) -> CoreError {
    CoreError::ProcessFailed(format!("ArkUI Inspector: {e}"))
}

struct Forward<'a> {
    tc: &'a ToolchainSettings,
    device: &'a str,
    local: String,
    remote: String,
}

impl Drop for Forward<'_> {
    fn drop(&mut self) {
        let args = ["-t", self.device, "fport", "rm", &self.local, &self.remote].map(String::from);
        if let Err(e) = hdc::run_hdc(self.tc, &args) {
            log::warn!("Cannot remove inspector forward: {e}");
        }
    }
}

pub(crate) fn watch(
    tc: &ToolchainSettings,
    device: &str,
    pid: u32,
    options: &dyn Fn() -> Option<InspectorOptions>,
    present: &mut dyn FnMut(UiInspectorSnapshot, Option<String>),
) -> CoreResult<()> {
    crate::debug::device(device)?;
    if pid <= 1 {
        return Err(CoreError::InvalidInput("Invalid inspector PID".into()));
    }
    if options().is_none() {
        return Ok(());
    }
    let mut received = false;
    let mut try_channel = || {
        let address = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|s| s.local_addr())
            .map_err(failed)?;
        let local = format!("tcp:{}", address.port());
        let remote = format!("ark:{pid}@arkchannel");
        hdc::port_forward(tc, device, &local, &remote)?;
        let _guard = Forward {
            tc,
            device,
            local,
            remote,
        };
        stream(address, options, &mut |snapshot| {
            received = true;
            present(snapshot, None)
        })
    };
    match try_channel() {
        Err(err) if !received && options().is_some() => {
            let frame = super::capture_ui_inspector(tc, device)
                .map_err(|e| failed(format!("{err}; uitest: {e}")))?;
            if options().is_some() {
                present(frame, Some(err.to_string()));
            }
            Ok(())
        }
        result => result,
    }
}

type Socket = WebSocket<TcpStream>;

fn send(socket: &mut Socket, msg: &str) -> CoreResult<()> {
    socket.send(Message::Text(msg.into())).map_err(failed)
}

fn window_id(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

fn window_list(data: &Value) -> Vec<(u64, String)> {
    let mut list = Vec::new();
    for item in data["content"].as_array().into_iter().flatten().take(1024) {
        if let Some(id) = window_id(&item["winId"])
            && !list.iter().any(|&(other, _)| other == id)
        {
            let name = item["windowName"].as_str().unwrap_or_default();
            list.push((id, name.to_owned()));
        }
    }
    list
}

fn stream(
    address: SocketAddr,
    options: &dyn Fn() -> Option<InspectorOptions>,
    present: &mut dyn FnMut(UiInspectorSnapshot),
) -> CoreResult<()> {
    let timeout = Duration::from_secs(2);
    let tcp = TcpStream::connect_timeout(&address, timeout).map_err(failed)?;
    tcp.set_read_timeout(Some(timeout)).map_err(failed)?;
    tcp.set_write_timeout(Some(timeout)).map_err(failed)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(48 * 1024 * 1024))
        .max_frame_size(Some(48 * 1024 * 1024));
    let (mut socket, _) =
        client_with_config(format!("ws://{address}/"), tcp, Some(config)).map_err(failed)?;
    socket
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(failed)?;
    send(&mut socket, "connected")?;
    send(&mut socket, "ArkUIStateProfilerOpen")?;
    let mut recording = false;
    let mut events = false;
    let result = (|| {
        let mut windows = Vec::new();
        let mut focused = None;
        while let Some(opts) = options() {
            if opts.events != events {
                events = opts.events;
                interaction(&mut socket, events)?;
            }
            // Dialogs may be opened or dismissed while the inspector stays attached.
            let query = json!({
                "method":"WMS.windowList","params":{"command":"getCurrentProcessWindowList"}
            });
            send(&mut socket, &query.to_string())?;
            let requested = opts
                .window_id
                .filter(|id| windows.is_empty() || windows.iter().any(|(w, _)| w == id));
            let mut window = requested.map(|id| id.to_string()).unwrap_or_default();
            send(&mut socket, "rsNodeStartRecord")?;
            recording = true;
            send(
                &mut socket,
                &json!({"method":"ArkUI.tree","params":{"windowId":window}}).to_string(),
            )?;
            let mut frame = Frame::default();
            let start = Instant::now();
            let mut layers_requested = false;
            let mut completed = None;
            let mut total = 0usize;
            while start.elapsed() < Duration::from_secs(4) {
                if options().is_none() {
                    return Ok(());
                }
                if recording
                    && (!frame.snapshot.nodes.is_empty()
                        || start.elapsed() > Duration::from_millis(250))
                {
                    send(&mut socket, "rsNodeStopRecord")?;
                    recording = false;
                }
                if opts.layers
                    && !layers_requested
                    && !window.is_empty()
                    && !frame.snapshot.nodes.is_empty()
                {
                    send(
                        &mut socket,
                        &json!({"method":"ArkUI.tree.3D","params":{"windowId":window}}).to_string(),
                    )?;
                    layers_requested = true;
                }
                if !frame.snapshot.nodes.is_empty() && frame.snapshot.screenshot_png.is_some() {
                    let time = completed.get_or_insert_with(Instant::now).elapsed();
                    let layers_ready = frame.total_parts > 0
                        && frame.layer_parts.len() as u32 >= frame.total_parts;
                    if (!opts.layers || layers_ready || time >= Duration::from_millis(1200))
                        && (!frame.snapshot.rs_nodes.is_empty()
                            || time >= Duration::from_millis(200))
                    {
                        break;
                    }
                }
                match socket.read() {
                    Ok(msg @ (Message::Text(_) | Message::Binary(_))) => {
                        total += msg.len();
                        if total > 96 * 1024 * 1024 {
                            return Err(failed("frame too large"));
                        }
                        let raw = msg.into_data();
                        if !matches!(raw.trim_ascii_start().first(), Some(b'{' | b'[')) {
                            continue;
                        }
                        let data = serde_json::from_slice::<Value>(&raw).map_err(failed)?;
                        if data["type"] == "window" {
                            windows = window_list(&data);
                            focused = window_id(&data["focusWinId"]);
                            if window.is_empty()
                                && let Some(id) = focused
                            {
                                window = id.to_string();
                            }
                        }
                        if data["type"] == "root"
                            && let Some(id) = window_id(&data["WindowID"])
                        {
                            window = id.to_string();
                            frame.snapshot.window_id = Some(id);
                        }
                        frame.ingest(&data)?;
                    }
                    Ok(Message::Close(_)) => return Err(failed("application disconnected")),
                    Ok(_) => {}
                    Err(Error::Io(e))
                        if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
                    Err(e) => return Err(failed(e)),
                }
            }
            if recording {
                send(&mut socket, "rsNodeStopRecord")?;
                recording = false;
            }
            if options().is_none() {
                return Ok(());
            }
            if let Some(id) = requested
                && !windows.is_empty()
                && !windows.iter().any(|(w, _)| *w == id)
                && opts.live
            {
                // The requested dialog closed while the tree request was in flight.
                continue;
            }
            frame.snapshot.windows.clone_from(&windows);
            frame.snapshot.window_id = frame.snapshot.window_id.or(requested).or(focused);
            if let Some(id) = requested
                && frame.snapshot.window_id != Some(id)
            {
                return Err(failed("runtime returned a different window"));
            }
            present(frame.finish()?);
            if !opts.live {
                break;
            }
            while start.elapsed() < Duration::from_millis(550) && options().is_some() {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Ok(())
    })();
    if recording {
        let _ = send(&mut socket, "rsNodeStopRecord");
    }
    if events {
        let _ = interaction(&mut socket, false);
    }
    let _ = send(&mut socket, "ArkUIStateProfilerClose");
    let _ = send(&mut socket, "disconnect");
    let _ = socket.close(None);
    result
}

fn interaction(socket: &mut Socket, enabled: bool) -> CoreResult<()> {
    let command = if enabled {
        "InteractionEventOpen"
    } else {
        "InteractionEventClose"
    };
    send(
        socket,
        &json!({"method":"ArkUI.InteractionEvent","params":{"command":command}}).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::cell::Cell;

    #[test]
    fn live_socket_reuses_session_and_releases_profilers_on_cancel() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
            let mut ws = tokio_tungstenite::tungstenite::accept(conn).unwrap();
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(32, 64)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let data = STANDARD.encode(png.into_inner());
            let mut count = 0;
            let mut sent = Vec::new();
            loop {
                let msg = ws.read().unwrap().into_text().unwrap();
                let request = serde_json::from_str::<Value>(&msg).unwrap_or_default();
                let method = request["method"].as_str().unwrap_or(&msg);
                sent.push(method.to_owned());
                let mut reply = |payload: Value| send(&mut ws, &payload.to_string()).unwrap();
                match method {
                    "WMS.windowList" => reply(json!({"type":"window","focusWinId":"27",
                        "content":[{"winId":"27","windowName":"Main"},{"winId":42,"windowName":"Dialog"}]})),
                    "ArkUI.tree" => {
                        count += 1;
                        if count == 2 {
                            assert_eq!(request["params"]["windowId"], "42");
                        }
                        let tree = json!({
                            "$type":"root", "$ID":1,
                            "state":{"variables":[
                                {"name":"n", "decorator":"@State", "value":count, "dependentElmtIds":[7]}
                            ]},
                            "$children":[{
                                "$type":"Image", "$rect":"1,2,5,5", "$ID":7,
                                "$debugLine":r#"{"$line":"Index.ets(8:14)"}"#,
                                "$attrs":{"memoryBytes":4096,"pixelMap":{"width":32,"height":32}}
                            }]
                        });
                        reply(
                            json!({"type":"root","content":tree,"WindowID":if count==1 {27} else {42}}),
                        );
                        reply(json!({"type":"snapShot","pixelMapBase64":data}));
                        reply(json!({"eventType":"Touch","windowId":27,"time":"09:59"}));
                    }
                    "rsNodeStopRecord" => reply(json!({"RSNode":[
                        {"selfId":7,"parentID":1,"nodeID":"4002","value":"Canvas"},
                        {"selfId":1,"parentID":0,"nodeID":"4001"}
                    ]})),
                    "ArkUI.tree.3D" => {
                        assert_eq!(
                            request["params"]["windowId"],
                            if count == 1 { "27" } else { "42" }
                        );
                        reply(json!({
                            "type":"3DLayers","partNum":1,"totalParts":1,
                            "content":[{"$ID":7,"pixelMapBase64":data}]
                        }));
                    }
                    "disconnect" => break,
                    _ => {}
                }
            }
            assert_eq!(count, 2);
            assert_eq!(sent.first().unwrap(), "connected");
            assert!(sent.contains(&"ArkUIStateProfilerOpen".to_owned()));
            assert!(sent.contains(&"ArkUIStateProfilerClose".to_owned()));
            assert_eq!(
                sent.iter()
                    .filter(|s| s.as_str() == "ArkUI.InteractionEvent")
                    .count(),
                2
            );
        });
        let seen = Cell::new(0);
        stream(
            address,
            &|| {
                (seen.get() < 2).then_some(InspectorOptions {
                    live: true,
                    window_id: (seen.get() == 1).then_some(42),
                    layers: true,
                    events: true,
                })
            },
            &mut |frame| {
                seen.set(seen.get() + 1);
                assert_eq!(frame.windows[1], (42, "Dialog".to_owned()));
                assert_eq!(frame.window_id, Some(if seen.get() == 1 { 27 } else { 42 }));
                assert_eq!(frame.bindings[0].value, seen.get().to_string());
                assert_eq!(frame.bindings[0].component_ids, ["7"]);
                assert_eq!(frame.events[0].event_type, "Touch");
                let node = &frame.nodes[1];
                assert_eq!(node.memory_bytes, Some(4096));
                assert_eq!(node.rect.unwrap().right, 6);
                assert!(node.oversized_image());
                let rs = &frame.rs_nodes[1];
                assert_eq!(rs.depth, 1);
                assert_eq!(rs.id, "4002");
                assert_eq!(rs.component_id.as_deref(), Some("7"));
                assert_eq!(rs.rect, node.rect);
                let source = rs.debug_line.as_ref().unwrap();
                assert_eq!(
                    (&*source.file, source.line, source.column),
                    ("Index.ets", 8, 14)
                );
                assert_eq!(frame.layers["7"], *frame.screenshot_png.as_ref().unwrap());
            },
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(seen.get(), 2);
    }
}
