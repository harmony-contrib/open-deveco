//! Real guest component used by host API and inter-plugin event tests.
use serde_json::Value;

pub(super) fn component(operation: Value) -> Vec<u8> {
    let payload = operation.to_string();
    let escaped: String = payload.bytes().map(|b| format!("\\{b:02x}")).collect();
    wat::parse_str(format!(r#"(component
        (import "host-call-v1" (func $host (param "request" string) (result (result string (error string)))))
        (core module $memory
            (memory (export "mem") 8)
            (data (i32.const 16) "{escaped}")
            (data (i32.const 4088) "{{\22data\22:")
            (func (export "alloc") (param i32 i32 i32 i32) (result i32) i32.const 4096))
        (core instance $m (instantiate $memory))
        (core func $call (canon lower (func $host)
            (memory (core memory $m "mem")) (realloc (core func $m "alloc"))))
        (core module $guest
            (import "env" "mem" (memory 8))
            (import "env" "call" (func $call (param i32 i32 i32)))
            (func (export "run") (param i32 i32) (result i32)
                i32.const 16 i32.const {} i32.const 0 call $call
                i32.const 0 i32.load8_u i32.eqz if
                    i32.const 4096 i32.const 8 i32.load i32.add i32.const 125 i32.store8
                    i32.const 4 i32.const 4088 i32.store
                    i32.const 8 i32.const 8 i32.load i32.const 9 i32.add i32.store
                end i32.const 0))
        (core instance $i (instantiate $guest (with "env" (instance
            (export "mem" (memory $m "mem")) (export "call" (func $call))))))
        (func (export "invoke-v1") (param "request" string) (result (result string (error string)))
            (canon lift (core func $i "run")
             (memory (core memory $m "mem")) (realloc (core func $m "alloc")))))"#, payload.len())).unwrap()
}

/// Real guest component that forwards a script of host calls in one invocation.
/// When `busy` is true, it reports the first call and then loops until the host
/// interrupts the invocation (for cancellation tests).
#[allow(dead_code)]
pub(super) fn script(operations: &[Value], busy: bool) -> Vec<u8> {
    let mut segments = Vec::new();
    let mut calls = Vec::new();
    let mut offset = 16usize;
    for operation in operations {
        let payload = operation.to_string();
        let escaped: String = payload.bytes().map(|b| format!("\\{b:02x}")).collect();
        segments.push(format!(r#"(data (i32.const {offset}) "{escaped}")"#));
        calls.push(format!(
            "i32.const {offset} i32.const {} i32.const 0 call $call",
            payload.len()
        ));
        offset += (payload.len() + 16 + 7) & !7;
        assert!(offset < 4080, "guest script payloads exceed memory layout");
    }
    let body = if busy {
        format!(
            "{} (loop $forever (br $forever)) i32.const 0",
            calls.join(" ")
        )
    } else {
        format!(
            r#"{}
            i32.const 0 i32.load8_u i32.eqz if
                i32.const 4096 i32.const 8 i32.load i32.add i32.const 125 i32.store8
                i32.const 4 i32.const 4088 i32.store
                i32.const 8 i32.const 8 i32.load i32.const 9 i32.add i32.store
            end i32.const 0"#,
            calls.join(" ")
        )
    };
    wat::parse_str(format!(r#"(component
        (import "host-call-v1" (func $host (param "request" string) (result (result string (error string)))))
        (core module $memory
            (memory (export "mem") 8)
            (data (i32.const 4088) "{{\22data\22:")
            {}
            (func (export "alloc") (param i32 i32 i32 i32) (result i32) i32.const 4096))
        (core instance $m (instantiate $memory))
        (core func $call (canon lower (func $host)
            (memory (core memory $m "mem")) (realloc (core func $m "alloc"))))
        (core module $guest
            (import "env" "mem" (memory 8))
            (import "env" "call" (func $call (param i32 i32 i32)))
            (func (export "run") (param i32 i32) (result i32) {body}))
        (core instance $i (instantiate $guest (with "env" (instance
            (export "mem" (memory $m "mem")) (export "call" (func $call))))))
        (func (export "invoke-v1") (param "request" string) (result (result string (error string)))
            (canon lift (core func $i "run")
             (memory (core memory $m "mem")) (realloc (core func $m "alloc")))))"#, segments.join("\n            "))).unwrap()
}
