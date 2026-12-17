//! Only source text, commit ID, author name and summary are exported. In
//! particular, never forward author emails or filesystem metadata to Wasm.
use super::*;
use open_deveco_core::plugin::vcs::BlameLine;

impl Repository<'_> {
    pub(super) fn blame(&self, path: &str) -> CoreResult<Vec<BlameLine>> {
        let data = self.git(&["blame", "--line-porcelain", "--no-textconv", "--", path])?;
        Self::parse_blame(&data)
    }

    pub(super) fn parse_blame(data: &str) -> CoreResult<Vec<BlameLine>> {
        if data.contains('\0') {
            return Err(invalid("Cannot annotate binary content"));
        }
        let mut records = data.lines();
        let mut result = Vec::new();
        while let Some(header) = records.next() {
            let mut fields = header.split_whitespace();
            let commit = fields
                .next()
                .filter(|id| {
                    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
                })
                .ok_or_else(|| invalid("Invalid blame object ID"))?;
            let line = fields
                .nth(1)
                .and_then(|n| n.parse::<u32>().ok())
                .ok_or_else(|| invalid("Invalid blame line"))?;
            if line as usize != result.len() + 1 || result.len() >= 4096 {
                return Err(invalid("Invalid or excessive blame output"));
            }
            let mut author = String::new();
            let mut summary = String::new();
            let text = loop {
                let next = records
                    .next()
                    .ok_or_else(|| invalid("Truncated blame record"))?;
                if let Some(text) = next.strip_prefix('\t') {
                    break text.to_owned();
                }
                if let Some(value) = next.strip_prefix("author ") {
                    author = value.to_owned();
                }
                if let Some(value) = next.strip_prefix("summary ") {
                    summary = value.to_owned();
                }
            };
            result.push(BlameLine {
                line,
                commit: commit.into(),
                author,
                summary,
                text,
            });
        }
        Ok(result)
    }
}
