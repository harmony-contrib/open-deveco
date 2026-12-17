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
