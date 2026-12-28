use std::ops::Range;

use gpui::{HighlightStyle, StyledText};

use crate::ui::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    CFamily,
    Rust,
    PythonLike, // Python, GN, Starlark, Chromium DEPS
    JsTs,
    Json,
    Go,
    Shell,
    Plain,
}

fn detect_lang(file_path: &str) -> Lang {
    let fname = file_path.rsplit('/').next().unwrap_or(file_path);
    if matches!(fname, "DEPS" | "BUILD" | "BUILD.gn" | "WORKSPACE") {
        return Lang::PythonLike;
    }
    let ext = fname
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "mm" | "m" | "java" | "cs" => {
            Lang::CFamily
        }
        "rs" => Lang::Rust,
        "py" | "gn" | "gni" | "bzl" | "star" | "toml" | "yaml" | "yml" => Lang::PythonLike,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => Lang::JsTs,
        "json" | "jsonc" => Lang::Json,
        "go" => Lang::Go,
        "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" => Lang::Shell,
        _ => Lang::Plain,
    }
}

/// Fast single-pass UTF-8 safe syntax highlighter returning a GPUI `StyledText`.
/// Guarantees sorted, strictly non-overlapping byte ranges on valid char boundaries.
pub fn highlight_line(file_path: &str, text: &str) -> StyledText {
    let lang = detect_lang(file_path);
    if lang == Lang::Plain || text.is_empty() {
        return StyledText::new(text.to_string());
    }

    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut ranges: Vec<(Range<usize>, HighlightStyle)> = Vec::new();

    let push = |ranges: &mut Vec<(Range<usize>, HighlightStyle)>, start: usize, end: usize, color| {
        if start < end && end <= len {
            ranges.push((
                start..end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }
    };

    while i < len {
        let b = bytes[i];

        // 1. Line comments: `//` (C/Rust/JS/Go/JSONC) or `#` (Python/GN/DEPS/Shell)
        if matches!(lang, Lang::CFamily | Lang::Rust | Lang::JsTs | Lang::Go | Lang::Json)
            && b == b'/'
            && i + 1 < len
            && bytes[i + 1] == b'/'
        {
            push(&mut ranges, i, len, Theme::syn_comment().into());
            break;
        }
        if matches!(lang, Lang::PythonLike | Lang::Shell) && b == b'#' {
            push(&mut ranges, i, len, Theme::syn_comment().into());
            break;
        }

        // 2. Block comment start `/* ... */`
        if matches!(lang, Lang::CFamily | Lang::Rust | Lang::JsTs | Lang::Go)
            && b == b'/'
            && i + 1 < len
            && bytes[i + 1] == b'*'
        {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < len { i + 2 } else { len };
            push(&mut ranges, start, i, Theme::syn_comment().into());
            continue;
        }

        // 3. C/C++ preprocessor directives (`#include`, `#define`, `#if`, etc.)
        if lang == Lang::CFamily && b == b'#' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            push(&mut ranges, start, i, Theme::syn_macro().into());
            continue;
        }

        // 4. String literals (`"`, `'`, `` ` ``)
        if b == b'"' || b == b'\'' || (lang == Lang::JsTs && b == b'`') {
            // Avoid mistaking Rust lifetime `'a` for a string literal
            if lang == Lang::Rust && b == b'\'' {
                let mut is_char_lit = false;
                if i + 2 < len && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                    is_char_lit = true;
                } else if i + 3 < len && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'' {
                    is_char_lit = true;
                }
                if !is_char_lit {
                    let start = i;
                    i += 1;
                    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                        i += 1;
                    }
                    push(&mut ranges, start, i, Theme::syn_type().into());
                    continue;
                }
            }

            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            // JSON keys (`"key":`) get type/accent tint; values get string tint
            let color = if lang == Lang::Json {
                let mut k = i;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < len && bytes[k] == b':' {
                    Theme::syn_macro()
                } else {
                    Theme::syn_string()
                }
            } else {
                Theme::syn_string()
            };
            push(&mut ranges, start, i, color.into());
            continue;
        }

        // 5. Numbers (`0x...`, floats, ints)
        if b.is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            while i < len
                && (bytes[i].is_ascii_hexdigit()
                    || matches!(bytes[i], b'x' | b'X' | b'_' | b'.' | b'u' | b'f' | b'L'))
            {
                i += 1;
            }
            push(&mut ranges, start, i, Theme::syn_number().into());
            continue;
        }

        // 6. Identifiers, keywords, macros, PascalCase types
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            if lang == Lang::Rust && i < len && bytes[i] == b'!' {
                i += 1;
                push(&mut ranges, start, i, Theme::syn_macro().into());
            } else if is_keyword(lang, word) {
                push(&mut ranges, start, i, Theme::syn_keyword().into());
            } else if is_builtin_type(lang, word)
                || (word.len() >= 2
                    && bytes[start].is_ascii_uppercase()
                    && word.chars().any(|c| c.is_ascii_lowercase()))
            {
                push(&mut ranges, start, i, Theme::syn_type().into());
            }
            continue;
        }

        // Advance cleanly by full UTF-8 character width
        let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }

    if ranges.is_empty() {
        StyledText::new(text.to_string())
    } else {
        StyledText::new(text.to_string()).with_highlights(ranges)
    }
}

fn is_keyword(lang: Lang, w: &str) -> bool {
    match lang {
        Lang::CFamily => matches!(
            w,
            "if" | "else" | "for" | "while" | "do" | "switch" | "case" | "default" | "break"
                | "continue" | "return" | "struct" | "class" | "enum" | "union" | "namespace"
                | "using" | "typedef" | "template" | "typename" | "public" | "private"
                | "protected" | "virtual" | "override" | "final" | "const" | "constexpr"
                | "static" | "extern" | "inline" | "auto" | "void" | "new" | "delete"
                | "nullptr" | "true" | "false" | "this" | "sizeof" | "noexcept" | "explicit"
        ),
        Lang::Rust => matches!(
            w,
            "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "trait" | "impl" | "for"
                | "while" | "loop" | "if" | "else" | "match" | "return" | "break" | "continue"
                | "use" | "mod" | "crate" | "super" | "self" | "Self" | "const" | "static"
                | "type" | "where" | "as" | "in" | "ref" | "move" | "async" | "await"
                | "unsafe" | "true" | "false" | "dyn"
        ),
        Lang::PythonLike => matches!(
            w,
            "def" | "class" | "if" | "elif" | "else" | "for" | "while" | "in" | "not" | "and"
                | "or" | "return" | "import" | "from" | "as" | "try" | "except" | "finally"
                | "with" | "pass" | "break" | "continue" | "lambda" | "yield" | "True"
                | "False" | "None" | "true" | "false" | "assert" | "raise" | "del" | "global"
        ),
        Lang::JsTs => matches!(
            w,
            "function" | "const" | "let" | "var" | "if" | "else" | "for" | "while" | "return"
                | "switch" | "case" | "break" | "continue" | "class" | "extends" | "new"
                | "import" | "export" | "default" | "from" | "async" | "await" | "try"
                | "catch" | "finally" | "throw" | "typeof" | "interface" | "type" | "enum"
                | "public" | "private" | "readonly" | "true" | "false" | "null" | "undefined"
        ),
        Lang::Go => matches!(
            w,
            "package" | "import" | "func" | "var" | "const" | "type" | "struct" | "interface"
                | "map" | "chan" | "if" | "else" | "for" | "range" | "switch" | "case"
                | "default" | "return" | "break" | "continue" | "defer" | "go" | "select"
                | "true" | "false" | "nil"
        ),
        Lang::Json => matches!(w, "true" | "false" | "null"),
        Lang::Shell => matches!(
            w,
            "if" | "then" | "else" | "elif" | "fi" | "for" | "in" | "do" | "done" | "while"
                | "case" | "esac" | "function" | "export" | "local" | "return" | "exit"
                | "foreach" | "param"
        ),
        Lang::Plain => false,
    }
}

fn is_builtin_type(lang: Lang, w: &str) -> bool {
    match lang {
        Lang::CFamily => matches!(
            w,
            "bool" | "char" | "short" | "int" | "long" | "float" | "double" | "size_t"
                | "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t" | "int8_t" | "int16_t"
                | "int32_t" | "int64_t" | "std" | "base"
        ),
        Lang::Rust => matches!(
            w,
            "bool" | "char" | "str" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8"
                | "i16" | "i32" | "i64" | "i128" | "isize" | "f32" | "f64" | "Option"
                | "Result" | "Vec" | "String" | "Some" | "None" | "Ok" | "Err"
        ),
        Lang::Go => matches!(
            w,
            "bool" | "string" | "int" | "int32" | "int64" | "uint" | "uint32" | "uint64"
                | "byte" | "rune" | "float32" | "float64" | "error"
        ),
        _ => false,
    }
}
