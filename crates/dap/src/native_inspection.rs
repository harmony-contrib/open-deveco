//! LLDB adapters predating DAP memory and instruction requests accept LLDB
//! commands through the evaluate REPL. Only emit fixed verbs and integers.
use crate::dap_client::DapClient;
use open_deveco_core::{CoreError, CoreResult, DebugResponse as Reply};

#[derive(Default)]
pub(super) struct Capabilities {
    pub(super) memory: bool,
    pub(super) assembly: bool,
    pub(super) data_breakpoints: bool,
    pub(super) step_targets: bool,
}
impl Capabilities {
    pub(super) fn from_dap(caps: &serde_json::Value) -> Self {
        Self {
            memory: caps["supportsReadMemoryRequest"] == true,
            assembly: caps["supportsDisassembleRequest"] == true,
            data_breakpoints: caps["supportsDataBreakpoints"] == true,
            step_targets: caps["supportsStepInTargetsRequest"] == true,
        }
    }
}

fn invalid() -> CoreError {
    CoreError::InvalidInput("Expected a numeric address within the target address space".into())
}
pub(super) fn address(s: &str) -> CoreResult<u64> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|_| invalid())
    } else {
        s.parse().map_err(|_| invalid())
    }
}

fn no_data(output: &str) -> CoreError {
    CoreError::ProcessFailed(
        output
            .lines()
            .find(|line| line.trim_start().starts_with("error:"))
            .unwrap_or("LLDB returned no readable target data")
            .to_owned(),
    )
}

fn parse_memory(output: &str, start: u64, count: u32) -> CoreResult<Reply> {
    let mut bytes = Vec::with_capacity(count as usize);
    for line in output
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("0x"))
    {
        let (at, values) = line.split_once(':').ok_or_else(|| no_data(output))?;
        if address(at)? != start.checked_add(bytes.len() as u64).ok_or_else(invalid)? {
            return Err(no_data(output));
        }
        for byte in values.split_whitespace() {
            if bytes.len() >= count as usize {
                return Err(no_data(output));
            }
            bytes.push(
                u8::from_str_radix(byte.strip_prefix("0x").ok_or_else(|| no_data(output))?, 16)
                    .map_err(|_| no_data(output))?,
            );
        }
    }
    if bytes.is_empty() {
        return Err(no_data(output));
    }
    Ok(Reply::Memory {
        address: format!("0x{start:x}"),
        unreadable: count - bytes.len() as u32,
        bytes,
    })
}

pub(super) fn memory(
    c: &DapClient,
    frame: i64,
    at: &str,
    offset: i64,
    count: u32,
) -> CoreResult<Reply> {
    let start = address(at)?
        .checked_add_signed(offset)
        .ok_or_else(invalid)?;
    start
        .checked_add(u64::from(count) - 1)
        .ok_or_else(invalid)?;
    let output = c.evaluate(
        Some(frame),
        &format!("\x60memory read --format x --size 1 --count {count} 0x{start:x}"),
    )?;
    parse_memory(&output, start, count)
}

fn parse_assembly(output: &str, skip: usize, count: u32) -> CoreResult<Reply> {
    let rows = output
        .lines()
        .filter_map(|line| {
            let line = line.trim_start().trim_start_matches("->").trim();
            let (left, text) = line.split_once(':')?;
            let pc = left.split_whitespace().next()?;
            let n = address(pc).ok()?;
            Some((format!("0x{n:x}"), text.trim().to_owned()))
        })
        .skip(skip)
        .take(count as usize)
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return Err(no_data(output));
    }
    Ok(Reply::Instructions(rows))
}

pub(super) fn assembly(
    c: &DapClient,
    frame: i64,
    at: &str,
    offset: i64,
    count: u32,
) -> CoreResult<Reply> {
    let mut start = address(at)?;
    let mut skip = 0;
    if offset != 0 {
        let targets = c.evaluate(Some(frame), "\x60target list")?;
        let arm64 = targets.lines().any(|line| {
            line.trim_start().starts_with('*')
                && (line.contains("arch=aarch64") || line.contains("arch=arm64"))
        });
        if arm64 {
            start = start
                .checked_add_signed(offset.checked_mul(4).ok_or_else(invalid)?)
                .ok_or_else(invalid)?;
        } else if (1..=2048).contains(&offset) {
            // Variable-length ISAs need the preceding instructions decoded.
            skip = offset as u32;
        } else {
            return Err(CoreError::InvalidInput(
                "Enter a new start address for this instruction range".into(),
            ));
        }
    }
    let total = count + skip;
    let output = c.evaluate(
        Some(frame),
        &format!("\x60disassemble --start-address 0x{start:x} --count {total}"),
    )?;
    parse_assembly(&output, skip as usize, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_lldb_rejects_non_numeric_addresses_and_noncontiguous_memory() {
        for s in [
            "$pc",
            "0x1000\ncontinue",
            "0x1234;expr",
            "1+2",
            "0x",
            "-1",
            "0x10000000000000000",
        ] {
            assert!(address(s).is_err());
        }
        assert!(parse_memory("0x010: 0xaa\n0x012: 0xbb", 16, 2).is_err());
        assert!(parse_memory("0x10: 0xaa 0xbb", 16, 1).is_err());
        let output = "(lldb) memory read\n0x0010: 0xaa 0xbb\n0x0012: 0xcc\n";
        assert_eq!(
            parse_memory(output, 16, 4).unwrap(),
            Reply::Memory {
                address: "0x10".into(),
                bytes: vec![170, 187, 204],
                unreadable: 1
            }
        );
        let output = "(lldb) disassemble\n->  0x400000: nop\n    0x400004 <+4>: ret\n";
        assert_eq!(
            parse_assembly(output, 1, 1).unwrap(),
            Reply::Instructions(vec![("0x400004".into(), "ret".into())])
        );
    }
}
