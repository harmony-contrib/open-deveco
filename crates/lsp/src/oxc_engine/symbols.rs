use std::path::PathBuf;

use open_deveco_core::{CompletionKind, TextPosition, TextRange};

use super::text::take_ident;

pub(super) struct DocSymbol {
    pub(super) name: String,
    pub(super) kind: CompletionKind,
    pub(super) signature: String,
    pub(super) file: PathBuf,
    pub(super) range: TextRange,
}

pub(super) fn collect_workspace_symbols(docs: &[(PathBuf, String)]) -> Vec<DocSymbol> {
    let mut out = Vec::new();
    for (path, content) in docs {
        for (idx, raw) in content.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.starts_with("//") || trimmed.starts_with("/*") {
                continue;
            }
            let decl_prefixes = [
                ("export declare struct ", CompletionKind::Struct),
                ("export declare class ", CompletionKind::Class),
                ("export declare interface ", CompletionKind::Interface),
                ("export declare function ", CompletionKind::Function),
                ("export declare enum ", CompletionKind::Class),
                ("export declare const ", CompletionKind::Variable),
                ("export declare type ", CompletionKind::Interface),
                ("declare struct ", CompletionKind::Struct),
                ("declare class ", CompletionKind::Class),
                ("declare interface ", CompletionKind::Interface),
                ("declare function ", CompletionKind::Function),
                ("declare enum ", CompletionKind::Class),
                ("declare const ", CompletionKind::Variable),
                ("declare type ", CompletionKind::Interface),
                ("export struct ", CompletionKind::Struct),
                ("struct ", CompletionKind::Struct),
                ("export class ", CompletionKind::Class),
                ("class ", CompletionKind::Class),
                ("export interface ", CompletionKind::Interface),
                ("interface ", CompletionKind::Interface),
                ("export function ", CompletionKind::Function),
                ("function ", CompletionKind::Function),
                ("export enum ", CompletionKind::Class),
                ("enum ", CompletionKind::Class),
                ("export type ", CompletionKind::Interface),
                ("type ", CompletionKind::Interface),
                ("export const ", CompletionKind::Variable),
                ("const ", CompletionKind::Variable),
                ("let ", CompletionKind::Variable),
            ];
            for (prefix, kind) in decl_prefixes {
                if let Some(rest) = trimmed.strip_prefix(prefix) {
                    if let Some(ident) = take_ident(rest) {
                        let col = raw.find(ident).unwrap_or(0) as u32;
                        out.push(DocSymbol {
                            name: ident.to_owned(),
                            kind,
                            signature: trimmed.to_owned(),
                            file: path.clone(),
                            range: TextRange {
                                start: TextPosition {
                                    line: idx as u32,
                                    column: col,
                                },
                                end: TextPosition {
                                    line: idx as u32,
                                    column: col + ident.len() as u32,
                                },
                            },
                        });
                    }
                    break;
                }
            }
            let mut rest = trimmed;
            let mut property = false;
            while let Some(after) = rest.strip_prefix('@') {
                let Some(decorator) = take_ident(after) else {
                    break;
                };
                property |= matches!(
                    decorator,
                    "State"
                        | "Prop"
                        | "Link"
                        | "Provide"
                        | "Consume"
                        | "Local"
                        | "Param"
                        | "Provider"
                        | "Consumer"
                        | "Event"
                        | "Trace"
                        | "BuilderParam"
                        | "StorageLink"
                        | "StorageProp"
                        | "LocalStorageLink"
                        | "LocalStorageProp"
                        | "Computed"
                );
                rest = after[decorator.len()..].trim_start();
                if let Some(args) = rest.strip_prefix('(') {
                    let Some((_, tail)) = args.split_once(')') else {
                        break;
                    };
                    rest = tail.trim_start();
                }
            }
            if property {
                for qualifier in ["public ", "private ", "protected ", "readonly ", "get "] {
                    rest = rest.strip_prefix(qualifier).unwrap_or(rest).trim_start();
                }
            }
            if property && let Some(ident) = take_ident(rest) {
                let col = raw[..raw.len() - raw.trim_start().len() + trimmed.len() - rest.len()]
                    .encode_utf16()
                    .count() as u32;
                out.push(DocSymbol {
                    name: ident.to_owned(),
                    kind: CompletionKind::Property,
                    signature: trimmed.to_owned(),
                    file: path.clone(),
                    range: TextRange {
                        start: TextPosition {
                            line: idx as u32,
                            column: col,
                        },
                        end: TextPosition {
                            line: idx as u32,
                            column: col + ident.len() as u32,
                        },
                    },
                });
            }
        }
    }
    out
}

/// 本地工作区符号检索：匹配已打开文档中的声明符号。
pub fn workspace_symbols_local(
    query: &str,
    open_docs: &[(PathBuf, String)],
) -> Vec<open_deveco_core::WorkspaceSymbol> {
    let q = query.trim().to_ascii_lowercase();
    collect_workspace_symbols(open_docs)
        .into_iter()
        .filter(|sym| q.is_empty() || sym.name.to_ascii_lowercase().contains(&q))
        .map(|sym| open_deveco_core::WorkspaceSymbol {
            container: sym
                .file
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned),
            name: sym.name,
            kind: sym.kind,
            file: sym.file,
            range: sym.range,
        })
        .collect()
}
